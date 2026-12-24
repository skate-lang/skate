## Stack machines and register machines

A virtual machine has to keep the values it is working on somewhere. When it adds two numbers, the numbers come from somewhere and the sum goes somewhere. What that "somewhere" is, and how an instruction names it, is the most basic choice in the design of a VM. It decides what the instructions look like, how many of them a program needs, how complex the compiler has to be, and how a function passes arguments to another.

There are two classic answers. A *stack machine* keeps working values on a stack, and its instructions take their inputs from the top of it and leave their results there. A *register machine* keeps working values in numbered places called registers, and its instructions say which ones to read and which to write. Skate's VM is a register machine. This chapter explains both kinds, compiles the same small piece of code for each, compares them, and then says why Skate chose registers.

### The running example

Here is a small Skate function that works out the area of a rectangle with a border added to each side:

```skate
constant area = (w: integer, h: integer, border: integer): integer =>
    (w + border) * (h + border);
```

You don't need to know Skate to read it: it takes three whole numbers and returns `(w + border) * (h + border)`. As a tree, the expression is a multiplication whose two inputs are additions:

```
        *
      /   \
     +     +
    / \   / \
   w  bdr h  bdr
```

Any VM has to evaluate this tree from the leaves up: the two additions first, then the multiplication. The two kinds of VM differ in where they put the partial results until they are needed.

### Stack machines

A stack machine has an *operand stack*: a pile of values where you can only add to the top (a push) or take from the top (a pop). Most instructions have no operands at all, or one, because they find their inputs in a known place: the top of the stack. An `add` pops two values, adds them, and pushes the sum. A `mul` does the same with a product. Instructions that bring values in from elsewhere, such as a parameter or a local variable, push them.

Compiled for an imaginary stack machine, `area` looks like this. The instruction names are illustrative, not Skate's:

```
load   0        ; push w
load   2        ; push border
add             ; pop two, push w + border
load   1        ; push h
load   2        ; push border
add             ; pop two, push h + border
mul             ; pop two, push the product
return          ; pop the result and return it
```

Follow the stack as it runs. After the first two loads it holds `w, border`. The `add` replaces them with one value. The next two loads put `h, border` on top of that, and the second `add` replaces them with one, which leaves two values: the two sums. The `mul` replaces those with the area, and `return` returns it. The numbers after `load` are positions in the function's *locals*, a separate small array that holds the parameters and local variables. The stack holds only the temporary values of the calculation.

Notice how directly this follows the tree. The compiler visits it from the leaves up and writes one instruction per node: leaves become loads, and operators become `add` and `mul`. It never has to decide where to keep a partial result, because the answer is always "on top of the stack". That simplicity is the main advantage of a stack machine.

### Register machines

A register machine gives each function a fixed set of numbered registers. Instructions name their operands explicitly: "add register 0 and register 2, and put the result in register 4". There is no stack of temporary values; partial results go in registers the compiler picks.

Here is the real bytecode Skate's compiler produces for `area`, as its disassembler shows it:

```
fn index.area (src/index.sk8) params=3 captures=0 frame=6
    ; r0=w r1=h r2=border
    0  AddS64 r4, r0, r2
    1  AddS64 r5, r1, r2
    2  MulS64 r3, r4, r5
    3  Return r3
```

(The line and column comments the disassembler prints have been left out; chapter 11 explains the whole format.) The header says the function takes three parameters and needs six registers. The parameters arrive in the first three: `w` in `r0`, `h` in `r1`, and `border` in `r2`. Each instruction then reads two registers and writes a third. `AddS64 r4, r0, r2` adds `w` and `border` into `r4`, the next line puts `h + border` in `r5`, and `MulS64` multiplies them into `r3`, which `Return` returns. The `S64` in the names means the instructions work on signed 64-bit whole numbers, Skate's `integer`.

In `op.rs`, where the instruction set is defined, the addition is declared as:

```rust
AddS64 { d: Reg, a: Reg, b: Reg }
```

`d` is the destination, `a` and `b` are the two inputs, and each is a register number. That one line shows the main idea of a register machine: the instruction carries the addresses of its data.

The register version has four instructions, and the stack version has eight. The loads have disappeared, because the parameters are already in registers that the arithmetic can name directly. In a stack machine, every use of a variable costs a `load` to copy it onto the stack; in a register machine, an instruction uses the variable where it already is.

### A local and a call

The difference grows once there are local variables and calls. Here is a second pair of functions:

```skate
constant square = (x: integer): integer => x * x;

constant total = (a: integer, b: integer): integer => {
    constant sum = a + b;
    return square(sum) + 1;
};
```

On the imaginary stack machine, with `a` and `b` in locals 0 and 1 and `sum` in local 2, `total` might compile to:

```
load   0        ; push a
load   1        ; push b
add             ; push a + b
store  2        ; pop it into sum
load   2        ; push sum, as square's argument
call   square   ; pop one argument, push the result
push   1        ; push the constant 1
add             ; push square(sum) + 1
return
```

The call works in the same way as every other stack instruction. The caller pushes the arguments, the call instruction knows from the function how many there are and takes them off the stack, and the result is then on top, exactly where the next `add` reads it.

Skate's compiler produces this for `total`:

```
fn index.total (src/index.sk8) params=2 captures=0 frame=7
    ; r0=a r1=b r2=sum
    0  AddS64 r2, r0, r1
    1  Move r5, r2
    2  Call r5, index.square
    3  Move r4, r5
    4  LoadInt r6, 1
    5  AddS64 r3, r4, r6
    6  Return r3
```

The local `sum` has a register of its own, `r2`, and the first instruction computes `a + b` straight into it: there is no separate store. The call is where the register machine needs a convention. Skate's is declared as:

```rust
Call { base: Reg, f: FunctionId }
```

The arguments go in consecutive registers starting at `base`, and when the call returns, the result is in `base`. This block of registers is a *call window*. Here `square` takes one argument, so the window is just `r5`. `Move r5, r2` puts `sum` into it; it is a move rather than a copy because this is the last use of `sum`, which matters for how Skate shares values and is the subject of chapter 16. `Call r5, index.square` runs the function, and puts its result in `r5`. The code then moves the result to `r4`, loads the constant `1` into `r6` (`LoadInt` puts a small whole number in a register), adds, and returns.

The window is cheap because of how the VM uses it. All of a run's registers are in one long array, and a function's frame is a section of that array: register `r0` of a frame is the first element of its section. When `total` calls `square`, the VM starts `square`'s frame at `total`'s `r5`. The argument the caller left in its `r5` is therefore already in the callee's `r0`, which is where `square` expects its parameter. So the VM copies nothing to pass it. When `square` returns, the VM puts the result at the start of the window and drops the callee's registers. This scheme comes from Lua. Chapter 14 covers frames, the call stack, and the details of the windows.

This time the register version has seven instructions, and the stack version has nine. The difference is smaller than in `area`, because this version uses two instructions to move values into and out of the window. A more complex compiler could have saved one of them by computing the sum directly into `r5`. Skate's compiler is deliberately simple about where it puts values, as a later section explains, and the instruction counts show the cost of that.

### The trade-offs

Neither kind is better in every way. Each is better on some measures and worse on others, and an improvement on one measure often makes another worse.

#### Instruction count

A register machine runs fewer instructions, because it skips the loads and stores that move values between variables and the stack. Our `area` went from eight to four. A well-known study compared the two kinds on the same Java programs. The study, by Yunhe Shi, David Gregg, Andrew Beatty, and Anton Ertl ("Virtual Machine Showdown: Stack Versus Registers"), found that translating stack bytecode to register bytecode removed nearly half the instructions executed.

#### Instruction size

The same study found the register bytecode was about a quarter larger overall. Each register instruction does more, but it also has to say more: `add` on a stack machine needs no operands, while `AddS64 r4, r0, r2` carries three. A stack machine's code is compact, which mattered when programs were sent over slow networks or had to fit into small memories, and still matters for download size.

#### Dispatch cost

Every instruction an interpreter runs has a fixed overhead before any useful work happens: read the next instruction at the *program counter* (the position of the instruction being run), work out which operation it is, and jump to the code that carries it out. This step is called *dispatch*, and for simple operations such as adding two integers it can cost more than the addition. Dispatch usually involves a branch the processor finds hard to predict, so it is often the largest single cost in a plain interpreter. Fewer instructions means fewer dispatches, and this is usually why register machines are faster: each instruction does a little more work, but the VM runs far fewer of them.

#### Operand decoding

Before the VM can carry out an instruction, it has to extract the operands from the instruction's encoding. A stack instruction has almost nothing to decode. But it still reads and writes memory, because the operand stack is in memory just as registers are, and it has to change the stack pointer each time. A register instruction decodes its fields and then indexes the register array with them. How expensive the decoding is depends on the encoding: packed bit fields need shifts and masks, while operands at fixed byte positions are simple loads.

Remember that the registers of a VM like Skate's are not the processor's hardware registers. They are elements of an ordinary array in memory. "Register" means a numbered place that an instruction addresses directly. It doesn't say where that place physically is.

#### Compiler complexity

The stack machine is easier to compile for. As we saw, code generation visits the expression tree and writes one instruction per node. A register machine's compiler has to choose a register for every variable and every partial result, and make sure that two values that are needed at the same time never share one. This is *register allocation*, and it can be very complex. If a VM allows thousands of registers per function (Skate's register numbers are 16 bits), its compiler can use a much simpler scheme than a compiler for a real processor with sixteen. But it still needs a scheme.

#### How calls pass arguments

On a stack machine, arguments are naturally passed on the stack: the caller pushes them and the callee finds them there, and many stack VMs arrange for the callee's locals to begin where the arguments are. On a register machine, the caller and callee have to agree on which registers hold the arguments. The call-window convention described above is one answer: arguments in consecutive registers, a frame that begins at the first of them, and the result returned to the same place. The compiler has to do some extra work, because it must put the arguments in a contiguous block at the top of the registers in use. But the call itself copies nothing.

### Real VMs of each shape

Many of the VMs in wide use are stack machines. The Java Virtual Machine is the best-known: its bytecode uses one-byte opcodes, an operand stack, and an array of locals per method, much like the imaginary machine above. Its just-in-time compilers translate the stack code into machine code that uses hardware registers, so the stack design mostly affects the interpreter and the size of class files. CPython, the standard Python interpreter, is also a stack machine, with instructions of two bytes each, an opcode and a one-byte argument. WebAssembly is a stack machine too, chosen because stack code is compact to send over the web and quick to validate. Browsers and other engines rarely interpret it directly: they compile it into register-based machine code before running it.

There are fewer register machines, but they have been influential. Lua switched from a stack machine to a register machine in version 5.0, and its designers reported faster programs as a result. Its instructions are 32 bits, with a few bits for the opcode and the rest split into register fields, which limits a function to a couple of hundred registers. Lua also lets some operands name either a register or a constant, which saves a separate load of the constant but adds a check to every read of such an operand. Dalvik, the VM of early Android, was register-based as well: Android's build tools translated Java's stack bytecode into Dalvik's register bytecode, aiming for fewer instructions to interpret on slow phone processors. Android's later runtime compiles ahead of time, but its file format is still Dalvik's register bytecode.

### Why Skate uses registers

Skate's VM is an interpreter, and in an interpreter every instruction has the cost of dispatch. A register machine runs fewer instructions for the same work, so it has that cost less often. For a web server that runs the same handlers thousands of times, that is the most important measure. Code size, the stack machine's main advantage, matters little: Skate's bytecode is compiled on the server that runs it and is never sent over a network.

The rest of Skate's design makes the usual costs of registers small.

Every Skate instruction is a value of the Rust enum `Op`, and `op.rs` checks at compile time that it is exactly eight bytes:

```rust
const _: () = assert!(std::mem::size_of::<Op>() == 8);
```

One byte says which instruction it is, and registers are 16-bit numbers, so `AddS64 { d, a, b }` fits with a byte to spare, and so does `Call { base, f }`, with its 16-bit register and 32-bit function id. Because every instruction has the same size and each operand is at a fixed position, decoding is a Rust `match` that destructures the enum, with no bit fields to extract. The fixed size does give up some compactness, since an instruction such as `Return r3` uses three of its eight bytes, but that is the trade-off just described, and Skate accepts it. Chapter 9 describes how instructions are laid out, and the kinds of operand, in detail.

Registers suit a language that is strictly typed. The type checker knows the type of every value, so the compiler can pick an instruction for exactly that type: `AddS64` for `integer`, `AddF64` for `float`, `AddDec` for `decimal`, and `AddW` with a width operand for the other sizes of number. An instruction that names its operands and their types is similar to a line of a typed program, and it is easy to check. Before a program runs, a verifier checks every instruction once (chapter 34), for example that every register it names is inside its function's frame.

Register allocation is kept simple on purpose. Parameters come first, then any values a closure captures, then the other locals, then temporaries for partial results, as the comment at the top of `op.rs` describes. That is why `total` has `a` and `b` in `r0` and `r1`, `sum` in `r2`, and its partial results in the registers after those. The compiler doesn't try to reuse registers or remove every move. The disassembly header's `frame=` tells you how many registers the function needs. Simple allocation means some extra moves, as in `total`, but it keeps the compiler easy to understand and its output easy to read.

Unlike Lua, Skate has no operands that can name either a register or a constant. Every arithmetic operand is a register, and a constant is put in a register first, by `LoadInt` for a small whole number or `LoadConst` for anything from the function's constants (chapter 10). That costs an instruction, as `LoadInt r6, 1` does in `total`, but every read of an operand is then the same simple array access.

Finally, call windows make calls cheap, and they suit the way the VM keeps its frames. All registers are in one array. Each call pushes a frame (the function, its program counter, and where its registers start) on a stack that the VM manages itself, and the VM doesn't call a Rust function recursively. So if a Skate program recurses too deeply, it stops with a clear error instead of crashing the thread it runs on. Chapter 14 explains this in full.
