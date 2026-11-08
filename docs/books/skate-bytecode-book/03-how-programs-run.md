## How programs run

A program, as you write it, is text. A processor cannot run text. It runs *machine code*: sequences of numbers, each of which tells the processor to do one small thing, such as add two numbers held in its registers or fetch a value from memory. Everything between the text in your editor and the processor doing work is a matter of translation, and there are only a few basic ways to arrange it.

This chapter describes those ways from first principles: what an interpreter does, what a compiler does, and what a virtual machine is. Along the way it introduces bytecode, the subject of this book, and the vocabulary the rest of the book uses to talk about it. It ends with where Skate sits among the choices and why.

### Source code, and what has to happen to it

Take the expression `1 + 2 * 3`. To a person it means "multiply 2 by 3, then add 1". To a computer it starts as nine characters, spaces included. Before anything can be computed, a program has to work out the structure those characters describe.

This first step is the same whatever happens afterwards. A *lexer* groups the characters into *tokens*, the words of the language: `1`, `+`, `2`, `*`, `3`. A *parser* then arranges the tokens into a tree that records which operations apply to which operands. Because `*` binds more tightly than `+`, the tree for our expression has the addition at the top:

```
    +
   / \
  1   *
     / \
    2   3
```

This is a *syntax tree*. Each *node* is either a value (the *leaves* `1`, `2` and `3`) or an operation whose children are its inputs. The tree is the program's meaning made explicit: nothing about precedence or grouping is left for later steps to rediscover.

In a strictly typed language such as Skate, a *checker* then walks the tree to confirm the program makes sense (that `+` is applied to numbers, that every name refers to something) and records the type of every expression. A program that fails this step never runs.

What happens next is where the approaches differ.

### Interpreters

An *interpreter* is a program that runs another program. It reads a representation of the program and carries out what it says, step by step, as it goes. The program being run never becomes machine code of its own; the only machine code running is the interpreter's.

The most direct kind is a *tree-walking interpreter*. It runs the syntax tree itself. To evaluate a node, it looks at what kind of node it is: a number evaluates to itself; an addition evaluates its two children and adds the results. In outline, written as illustrative pseudocode:

```
evaluate(node):
  if node is a number: return its value
  if node is "+": return evaluate(left) + evaluate(right)
  if node is "*": return evaluate(left) * evaluate(right)
```

Evaluating our tree calls `evaluate` on the `+`, which calls it on `1` and on the `*`, which calls it on `2` and `3`. The answer, 7, comes back up the chain.

Tree-walking is simple to write and simple to understand, which is why many languages begin this way. Its cost is speed. Every step of the program means following pointers from node to child in memory that may be scattered, making a function call to evaluate the child, and checking what kind of node has been reached. None of that work is the program's own work; it is the overhead of finding out what the program wants. A loop that runs a million times repeats that overhead a million times, on a tree that never changes.

### Compilers

A *compiler* takes the opposite approach. Instead of running the program, it translates it once, ahead of time, into another form, and something else runs the result. The classic case is a compiler that produces *native code*: machine code for a particular processor, packaged as an executable file. For our expression it might produce a handful of processor instructions that load the numbers, multiply and add.

Native code is as fast as the processor allows. Nothing stands between the program and the hardware, and the compiler has had time to study the whole program and improve the code before it runs (an *optimising* compiler might notice that `1 + 2 * 3` is always 7 and emit just the 7).

The costs are elsewhere. Machine code is specific to one family of processor and one operating system, so a program has to be compiled separately for each place it runs. Producing good machine code is a large and intricate job: a compiler that does it well, with register allocation, instruction selection and optimisation, is a substantial piece of engineering. Compiling takes time, which matters when you want to change a line and see the result. And native code runs with the full power of the machine: a fault in the generated code, or a program that runs forever, is the operating system's problem, not the language's.

The word "compiler" is broader than "makes native code". Any program that translates a program from one form into another, ahead of running it, is a compiler. That broader sense is the one the rest of this chapter needs.

### Virtual machines and bytecode

Between running the tree and producing machine code there is a middle path, and most widely used interpreted languages take it. The program is compiled, but not to the instructions of a real processor. It is compiled to the instructions of an imaginary one, designed by the language's authors, and an interpreter for that imaginary processor runs it.

That imaginary processor is a *virtual machine*, or *VM*. It is not hardware: it is an ordinary program (Skate's is written in Rust) that behaves like a simple processor. The instructions it understands make up its *instruction set*, and a program written in those instructions is *bytecode*. The name comes from early designs in which each instruction's kind fitted in one byte; today it means any compact, low-level instruction format meant for a VM rather than a real processor.

A few terms describe bytecode, and the book uses them throughout:

- An *instruction* is one step: "multiply these two values", "jump to that point", "return from this function".
- Its *opcode* (operation code) says which step it is: multiply, jump, return. The opcode is usually stored as a small number, and written in a readable name in listings.
- Its *operands* say what the step works on: which values to multiply, where to jump to, which value to return.
- The *program counter* is the VM's record of which instruction it is on. Running a program means reading the instruction at the program counter, carrying it out, and moving the program counter on, usually to the next instruction, or somewhere else if the instruction is a jump.

Here is our expression as bytecode for a made-up VM. The notation is illustrative only; it is not Skate's real format, which later chapters describe exactly:

```
0  load   a, 2      ; put the number 2 in place a
1  load   b, 3      ; put the number 3 in place b
2  mul    c, a, b   ; c = a * b
3  load   d, 1      ; put 1 in place d
4  add    e, d, c   ; e = d + c
5  return e
```

Each line is one instruction. The number on the left is its position, which is what the program counter holds. The word after it (`load`, `mul`, `add`, `return`) is the opcode, and the rest are operands. The letters name places where the VM keeps values while it works; how a VM provides such places is a real design choice, and chapter 4 is about it.

Notice what has gone. The tree is flattened into a straight list, in the order the work must happen. The question "what kind of node is this, and which of its children comes first?" was answered once, by the compiler, and the answer is written into the order of the instructions.

The VM itself is, at heart, a loop:

```
loop:
  instruction = code[program_counter]
  program_counter = program_counter + 1
  match the instruction's opcode:
    load:   store the constant in the destination place
    mul:    multiply two places, store in the destination
    add:    add two places, store in the destination
    return: stop, and hand back the value in the place
```

This is called the *dispatch loop* or *run loop*: fetch an instruction, decode its opcode, carry it out, repeat. Chapter 13 shows Skate's.

#### Why a VM is faster than walking the tree

Both a tree-walker and a VM are interpreters: in both, the only machine code running is the interpreter's. The VM wins on speed because each step does less work that is not the program's own.

The bytecode sits in one contiguous block of memory, read in order, which processors handle far better than pointers scattered across a tree. Each instruction is one turn of the loop, with no recursive call to evaluate a child. And work that a tree-walker repeats every time through the program can be done once by the compiler: deciding evaluation order, resolving which variable a name refers to, choosing the right kind of addition. In a strictly typed language that last point goes further: the compiler knows whether `+` is adding two integers or two decimals, so it can emit an instruction for exactly that operation, and the VM never has to inspect a value to find out what it is.

A VM is still slower than good native code, typically by a sizeable factor, because the loop's fetch-and-decode overhead remains on every instruction. Techniques exist to narrow that gap, including *just-in-time* (JIT) compilation, where a VM turns frequently run bytecode into machine code while the program runs. They are complex, and Skate's VM does not use them.

### Why a language would run on its own VM

If native code is fastest, why would a language choose a VM? Speed is one concern among several, and for many programs not the most important one. A VM offers things the other two approaches find hard.

**Portability.** Bytecode describes an imaginary processor, so it means the same on every real one. The VM is compiled once for each platform, like any other program, and after that every program in the language runs wherever the VM does.

**Simplicity of the compiler.** Compiling to an instruction set you designed yourself, for your own language, is far easier than compiling to a real processor's. The instructions can match the language's ideas directly: an instruction that builds a record, or escapes text for HTML, rather than dozens of machine instructions that do the same.

**Fast start.** Compiling to bytecode is quick, because the compiler is not trying to produce the best possible machine code. A change to the source can be running moments later.

**Control.** Because every step of the program passes through the VM's loop, the VM sees everything the program does and can set rules around it. It can count instructions and stop a program that runs too long, track memory and refuse a program that takes too much, and, when something goes wrong, report exactly which instruction failed and which line of source it came from. A program in a VM cannot corrupt memory it was never given. For a server running many people's requests side by side, this matters: one bad request should fail on its own, with a clear error, not take the server down.

**Checking before running.** Bytecode is a simple, regular format, so the VM can examine a whole program before running any of it and reject one that breaks the rules of the format. Chapter 34 describes Skate's *verifier*, which does this.

**Why not stop at the tree?** The tree-walker shares most of these advantages, and is simpler still. What it lacks is speed, and the lack is not small: walking a tree is commonly several times slower than running equivalent bytecode. A language that expects to run real workloads, as a web server must, usually outgrows its tree-walker. A separate bytecode format also gives the compiler and the VM a precise contract between them: the compiler promises to produce valid bytecode, the VM promises to run any valid bytecode correctly, and each can be tested against that contract on its own.

The trade-off, then: a VM gives up some speed relative to native code, and in return gains portability, a simpler compiler, fast turnaround, and a runtime that can watch over and limit everything the program does. Which is right depends on what the language is for.

### Where Skate fits

Skate is meant first for websites and JSON APIs: a request comes in, code runs, a response goes out. Its model for deployment is PHP's, where putting a site live means putting its source files on a server, with no separate build step and no executable to ship.

Skate's *web mode* follows the middle path described above. When you run `skate serve`, it reads the project's `.sk8` files, checks them, compiles them to bytecode in memory and runs that bytecode on Skate's own VM, one request at a time on each worker. The VM's control over execution is what lets the server give each request its own limits on time and memory, and turn a failing request into an error response rather than a crash.

Skate also plans a *compiled mode*, not built yet, which will produce native binaries for general-purpose programs. It will not translate the bytecode into machine code. Both modes start from the same checked and typed form of the program, Skate's *intermediate representation* (IR), and each translates it in its own way: web mode to bytecode, compiled mode to native code. The bytecode is designed for the VM and nothing else, which leaves it free to serve the VM well.

Chapter 4 looks at the two classic shapes a VM can take, stack machines and register machines, and why Skate's VM uses registers. Chapter 5 follows a program through Skate's whole pipeline, from source to running bytecode.
