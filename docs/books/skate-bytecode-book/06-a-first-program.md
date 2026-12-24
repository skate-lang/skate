## A first program

This chapter runs a real program on Skate's VM by hand, one instruction at a time. It doesn't explain everything, because most of what you'll see has its own chapter later. The aim is to give you a concrete example before the details start: what the instructions look like, what the registers hold, how a call works, and how a result comes back. Later chapters refer back to this one.

### The program

It is the program from chapter 5:

```skate
constant clamp = (n: integer, limit: integer): integer => {
    if (n > limit) {
        return limit;
    }
    return n;
};

export constant main = (): integer => clamp(7, 5) + clamp(3, 5);
```

`clamp(7, 5)` is `5`, `clamp(3, 5)` is `3`, so `main` returns `8`.

If you want to follow along, put the program in `src/index.sk8` next to a `skate.toml` holding the line `[project]`, then run:

```sh
skate build --emit listing --only index.main -o -
skate build --emit listing --only index.clamp -o -
```

### The bytecode

```text
fn index.clamp (src/index.sk8) params=2 captures=0 frame=4
    ; r0=n r1=limit
    0  CmpS64 r2, r0, r1, >                 ; 2:9
    1  JumpIfFalse r2, -> 4
    2  Move r3, r1                          ; 3:16
    3  Return r3
    4  Move r2, r0                          ; 5:12
    5  Return r2

fn index.main (src/index.sk8) params=0 captures=0 frame=7
    0  LoadInt r2, 7                        ; 8:45
    1  LoadInt r3, 5                        ; 8:48
    2  Call r2, index.clamp                 ; 8:39
    3  Move r1, r2
    4  LoadInt r5, 3                        ; 8:59
    5  LoadInt r6, 5                        ; 8:62
    6  Call r5, index.clamp                 ; 8:53
    7  Move r4, r5
    8  AddS64 r0, r1, r4                    ; 8:39
    9  Return r0
```

### Reading a listing

Each function starts with a header line:

- `fn index.clamp` is the function's name, qualified by its file (`index`, from `src/index.sk8`).
- `params=2` says it takes two arguments. They arrive in its first two registers, `r0` and `r1`.
- `captures=0` says it captures no variables from an enclosing function. (Only a closure does; chapter 25.)
- `frame=4` says it uses four registers, `r0` to `r3`. Every register an instruction in this function names is below 4, and the verifier checks that before the program runs.

The comment line under the header (`; r0=n r1=limit`) names the registers that hold the function's local variables. It is there for you, not for the VM. `main` has no locals, so it has no such line.

Then come the instructions, one per line:

- The number on the left is the instruction's index in its function, counting from 0. This is the value the **program counter** holds when the instruction is next to run.
- Next comes the instruction's name, its **opcode**: `CmpS64`, `JumpIfFalse`, `Move`.
- Then its **operands**, the values it works on. `r2` is a register. `7` is a number written into the instruction itself. `index.clamp` is a function. `-> 4` is a jump target, the index of the instruction the jump goes to.
- Last, after a `;`, the line and column in the source that the instruction came from. The disassembler only prints one when it changes, so an instruction without one belongs to the same place as the one above it.

Almost every instruction that produces a value writes it to its first operand, the destination. `AddS64 r0, r1, r4` means "r0 = r1 + r4". Chapter 11 describes the full format.

### Registers and frames, briefly

The VM keeps every register of every running function in a single array. A running function uses a section of that array called its **frame**, starting at a position called its **base**. Its `r0` is the array element at `base`, its `r1` the one at `base + 1`, and so on, up to its frame size.

In this chapter we'll write registers two ways. `r2` means register 2 of whichever function is running. `[4]` means element 4 of the VM's array, counting from the start. When `main` is running with base 0, `r2` and `[2]` are the same register; when `clamp` is running with base 2, its `r2` is `[4]`.

Every register starts out holding `null`, Skate's value for "nothing".

### Running `main`

Suppose the VM has been asked to call `main`. `main` takes no arguments and needs seven registers, so the VM pushes a frame for it with base 0 and makes the array seven elements long:

```text
         [0]   [1]   [2]   [3]   [4]   [5]   [6]
main:    r0    r1    r2    r3    r4    r5    r6
         null  null  null  null  null  null  null
```

The program counter is 0. The VM's loop now repeats the same three steps: fetch the instruction the program counter points at, add one to the program counter, and carry the instruction out.

**`0  LoadInt r2, 7`.** Put the whole number 7 in `r2`. The 7 is part of the instruction itself, so nothing has to be looked up. (Larger numbers, and strings, are in a table of constants and are loaded with `LoadConst`; chapter 10.)

**`1  LoadInt r3, 5`.** Put 5 in `r3`.

```text
         [0]   [1]   [2]   [3]   [4]   [5]   [6]
main:    null  null  7     5     null  null  null
```

Notice where the arguments went. The emitter didn't compute them somewhere and then copy them into place: it computed them straight into `r2` and `r3`, the two registers next to each other where the call expects them.

### The first call

**`2  Call r2, index.clamp`.** Call `clamp`, whose arguments start at `r2`.

`clamp` takes two arguments, so they are `r2` and `r3`. The VM doesn't copy them anywhere. Instead it pushes a new frame for `clamp` whose base is the position of `main`'s `r2`, which is `[2]`. `main`'s `r2` and `r3` *become* `clamp`'s `r0` and `r1`. This shared block of registers is called the **call window**.

`clamp`'s frame is four registers long, so it covers `[2]` to `[5]`. The registers after the arguments are set to `null`, so no old values are left in the callee's registers. The array is already long enough. `main`'s frame is still on the stack below `clamp`'s, paused at program counter 3.

```text
         [0]   [1]   [2]   [3]   [4]   [5]   [6]
main:    r0    r1    r2    r3    r4    r5    r6
clamp:               r0    r1    r2    r3
                     n     limit
         null  null  7     5     null  null  null
```

Now `clamp` runs, from its own instruction 0.

**`0  CmpS64 r2, r0, r1, >`.** Compare `r0` and `r1` as integers (`S64`: signed, 64 bits) using `>`, and put the answer, a boolean, in `r2`. `7 > 5`, so `clamp`'s `r2` (`[4]`) becomes `true`.

**`1  JumpIfFalse r2, -> 4`.** If `r2` is false, jump to instruction 4. It is true, so the VM continues with instruction 2. Together these two instructions are the `if (n > limit)` of the source: test, then skip the body if the test fails.

**`2  Move r3, r1`.** Move the value in `r1` (`limit`, 5) to `r3`. A *move* leaves `null` behind in the register it came from. The emitter knows this is the last time `limit` is used, so there's no reason to leave it there. Chapter 16 explains why moving rather than copying matters.

```text
         [0]   [1]   [2]   [3]   [4]   [5]   [6]
clamp:               r0    r1    r2    r3
         null  null  7     null  true  5     null
```

**`3  Return r3`.** Return the value in `r3`. Three things happen:

1. The VM takes the value 5 out of `r3`.
2. It pops `clamp`'s frame. `main` is running again, at program counter 3.
3. It writes the result to the start of the call window, which is `main`'s `r2`, `[2]`. If there were registers after the end of the caller's own frame, the VM would drop them here. This time there are none.

The result replaced the `7` in `[2]`. The `true` in `[4]` is still there, but `[4]` is now one of `main`'s own temporary registers, which `main` will overwrite or ignore.

```text
         [0]   [1]   [2]   [3]   [4]   [5]   [6]
main:    r0    r1    r2    r3    r4    r5    r6
         null  null  5     null  true  null  null
```

So a call puts its arguments in a call window, and the result comes back in the first register of that same window. Nothing is copied on the way in, and one value is written on the way out.

**`3  Move r1, r2`.** `main` moves the result into `r1`, where it will stay while the second call happens. The call window has to be free for the next call.

### The second call

**`4  LoadInt r5, 3`** and **`5  LoadInt r6, 5`.** The second call's arguments, in a call window starting at `r5`.

**`6  Call r5, index.clamp`.** A new frame for `clamp` with base `[5]`. It needs four registers, `[5]` to `[8]`, but the array only has seven, so the VM grows it to nine.

```text
         [0]   [1]   [2]   [3]   [4]   [5]   [6]   [7]   [8]
main:    r0    r1    r2    r3    r4    r5    r6
clamp:                                 r0    r1    r2    r3
         null  5     null  null  true  3     5     null  null
```

Even though it is the same function, this run of `clamp` uses a different place in the array. A function's instructions always name registers relative to its base, so they work wherever the frame starts.

**`0  CmpS64 r2, r0, r1, >`.** `3 > 5` is false: `clamp`'s `r2` (`[7]`) becomes `false`.

**`1  JumpIfFalse r2, -> 4`.** It is false, so the VM jumps. The instruction actually stores the distance to jump, not the target: +2, counted from the instruction after the jump. The program counter already became 2 when the VM fetched the instruction, so 2 + 2 = 4. The disassembler shows the target, `-> 4`, because that is easier to read.

**`4  Move r2, r0`.** Move `n` (3) into `r2`. This is `return n;`.

**`5  Return r2`.** Take the 3 out of `r2`, pop the frame, and write the 3 to `main`'s `r5`, the start of the call window. This time the frame did extend past the end of `main`'s, so the VM shortens the array to `main`'s seven registers, and the values in `[7]` and `[8]` are dropped.

```text
         [0]   [1]   [2]   [3]   [4]   [5]   [6]
main:    r0    r1    r2    r3    r4    r5    r6
         null  5     null  null  true  3     5
```

### Adding up

**`7  Move r4, r5`.** Move the second result out of the call window into `r4`.

**`8  AddS64 r0, r1, r4`.** Add `r1` and `r4` as signed 64-bit integers and put the sum in `r0`: 5 + 3 = 8. If the sum had overflowed, the run would stop here with an integer-overflow trap (chapter 19).

**`9  Return r0`.** `main` returns 8. Its frame was the one the VM was asked to run, so instead of writing the result into a caller's call window, the VM returns it to the program that asked: `skate test`, for example, or the web server.

```text
main returned 8
```

### What to take away

These eighteen steps have already shown a large part of the machine:

- **Instructions name registers by number, relative to a base.** That is why the same compiled `clamp` could run at base 2 and then at base 5.
- **Each instruction is specific to its types.** `CmpS64` and `AddS64` compare and add 64-bit integers. The VM never checks what kind of value is in a register before it works on it, because the checker and the emitter already decided that.
- **Control flow is jumps.** `if` became a comparison and a conditional jump, and the jump is stored as a distance.
- **Calls use call windows.** The caller puts the arguments in consecutive registers, the callee's frame starts on the first of them, and the result comes back there.
- **Last uses move.** `Move` transfers a value to another register and leaves `null` in the old one. The emitter decides where that is safe.
- **Small whole numbers are in the instruction.** `LoadInt` carries its value; most other values come from tables.

You may also have noticed some unnecessary instructions. `clamp` moves `limit` into `r3` and then returns `r3`, but `Return r1` would have been enough. `main` moves each call's result out of its call window before using it. The emitter's output today is simple, not optimal. It is correct, which matters more. Chapter 33 shows how the emitter makes these choices.

Next, Part II looks at the bytecode as a data format: everything a compiled program contains, starting with the tables that instructions like `LoadConst` and `Call` refer to.
