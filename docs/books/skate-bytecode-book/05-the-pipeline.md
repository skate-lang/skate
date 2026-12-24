## The pipeline

Chapter 3 described, in general terms, the steps that take a program from text to execution. This chapter describes Skate's version of them: which steps there are, which part of the code base does each one, and what each step passes to the next. By the end you should be able to look at any piece of the bytecode and say which step made it and which steps rely on it.

The chapter follows one small program through every step. Chapter 6 then runs the same program, one instruction at a time.

```skate
constant clamp = (n: integer, limit: integer): integer => {
    if (n > limit) {
        return limit;
    }
    return n;
};

export constant main = (): integer => clamp(7, 5) + clamp(3, 5);
```

`clamp` returns `n`, or `limit` if `n` is larger. `main` adds two clamped values, `5` and `3`, and returns `8`.

### The steps at a glance

```text
 .sk8 source files
       │  parse                     skate-syntax
       ▼
 syntax trees
       │  check and lower           skate-semantics
       ▼
 typed IR
       │  emit                      skate-compile
       ▼
 bytecode (a `Code` value)
       │  verify                    skate-bytecode
       ▼
 verified bytecode
       │  load: compute top-level constants, freeze them      skate-vm
       ▼
 a loaded program
       │  run: one session per request or test               skate-vm
       ▼
 results, responses, traps
```

Each step is in its own crate (a Rust library), and each crate only knows about the one before it. The parser knows nothing about types, the checker never sees bytecode, and the VM never reads source text or syntax trees. Because of that separation, each step can be tested without the others. It is also why we can describe the bytecode as a format: it is complete, and it is the only thing the VM is given.

A crate called `skate-program` ties the steps together. Its `load` function parses and checks a project, compiles it, verifies the bytecode, and computes the top-level constants. Both `skate serve` and `skate test` use it. To see the whole pipeline in one screen of code, read `load_with_options` in `crates/skate-program/src/lib.rs`.

### Parsing: from text to syntax trees

The parser (`skate-syntax`) reads each `.sk8` file and builds a syntax tree: a tree of nodes, one per construct in the source, with every character of the file kept, comments and whitespace included. A tree that keeps everything is called *lossless*. The formatter and the language server need that. The bytecode does not, and nothing after the next step reads these trees.

The parser reports syntax errors, in the same form as every other diagnostic. A file with a syntax error never reaches the bytecode.

### Checking and lowering: the typed IR

The checker (`skate-semantics`) resolves every name to what it refers to, works out the type of every expression, and reports every error it finds. When the program is free of errors it also *lowers* it: it rewrites the trees into a simpler form called the **typed IR** (intermediate representation).

The IR is still a tree, but a plainer one:

- **Names are gone.** A local variable is a numbered entry in its function's list of locals; a function is a numbered entry in the program's list of functions.
- **Every expression has a type.** The emitter never has to work out a type;
  it reads it from the IR.
- **Short forms are written in full.** `x += 1` becomes `x = x + 1`; named and default arguments become ordinary positional ones; implicit conversions between types become an explicit node.
- **Control flow is structured.** There are `if`s, loops, and `return`s, but no jumps. Turning structure into jumps is the emitter's job.

`skate build --emit intermediate` writes the IR to a file (`-o -` prints it). For our program it shows, among the standard library's entries:

```text
fn index.clamp(n%0: integer, limit%1: integer): integer {
    if greater(n%0, limit%1) {
        return limit%1
    }
    return n%0
}

fn index.main(): integer {
    return add(call index.clamp(7: integer, 5: integer), call index.clamp(3: integer, 5: integer))
}
```

`n%0` is local number 0, named `n` so that people can read it. `greater` and `add` are the IR's names for the operators, and each knows its operands are `integer`s.

Two promises are made at this point, and the rest of the pipeline relies on both. The first is that the program type-checks: every value an operation receives has the type the operation expects. The second is a rule of the project, not something the code guarantees: if the checker accepts something that the later steps cannot handle, this step must report it as a diagnostic, and never leave it for the VM to find at run time. A program that `skate check` accepts should never stop with an internal error while running.

### Emitting: from IR to bytecode

The emitter (`skate-compile`) walks the IR and produces bytecode. Its output is a single Rust value of type `Code`, defined in `skate-bytecode`: a list of functions, each with its list of instructions, plus the tables those instructions refer to (constants, record layouts, field names, and more). Chapter 7 goes through `Code` table by table.

The emitter's main jobs are:

- **Choosing registers.** Every local and every intermediate value gets a register in its function's frame. (Chapter 4 introduced registers; chapter 14 covers frames.)
- **Choosing instructions.** The IR says `greater` on two `integer`s; the emitter picks `CmpS64` with the comparison `>`. Because the types are known, the instruction can be specific to them, and the VM never has to inspect a value to decide what kind of comparison to make.
- **Turning structure into jumps.** An `if` becomes a test and a conditional jump over the code for its body.
- **Deciding when a value moves.** When a variable is used for the last time, the emitter can transfer its value to the new register rather than share it (a `Move` rather than a `Copy`). Working out which uses are last is called *liveness analysis*, and the emitter runs it on every function first. Chapter 16 explains why this matters.
- **Filling the tables.** Every string literal, record type, field name, and source location that the instructions mention is added to the right table, and the instruction refers to it by number.

`skate build --emit listing` writes the result in a readable text form, a listing, produced by the disassembler. For our program:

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

Comparing it with the IR above shows most of the emitter's work: `if` has become `CmpS64` and `JumpIfFalse`; the locals `n` and `limit` have become registers `r0` and `r1`; the literals `7` and `5` are loaded straight into the registers that `clamp` will receive as its parameters. Chapter 6 reads this listing line by line, and chapter 11 explains the disassembler's format in full.

The emitter also has two smaller jobs. First, it compiles a generic function (one that takes type arguments, `$Row: type`) once for each list of types it is called with. Second, if a function uses something the emitter can't compile yet, the function becomes a single `Unreachable` instruction, so that the missing part is easy to see.

### Verifying: the bytecode checked once

Before anything runs, the verifier (`verify`, in `skate-bytecode`) reads the whole program once. It checks that every register an instruction names is inside its function's frame, that every number referring to a table is in range, and that every jump lands inside its function.

This makes the VM both fast and safe. The VM executes instructions millions of times, but the verifier checks each one only once, when the program is loaded. After that the VM can trust every operand without checking it again. A verification failure is always a bug in the compiler, never in the Skate program. The report says so, and names the function, the instruction, and what was wrong. Chapter 34 covers the verifier in depth.

### Loading: top-level constants, computed once

A Skate file can declare values at the top level:

```skate
constant greeting = 'Total: ';
```

Each such value has an initialiser, a small compiled function that computes it. Loading a program means running every initialiser once, then *freezing* the results: turning them into a read-only form that every worker thread that serves requests can share. So a request doesn't compute the constant again.

This step runs on the VM, but under a separate mode set aside for loading (`Vm::loading`). An initialiser that fails stops the load, and the error is reported before the server accepts any request. Chapter 12 covers loading, and chapter 31 covers globals.

### Running: sessions

Once a program is loaded, it is run in *sessions*. `skate serve` makes one session per HTTP request and calls the application's `onRequest` with the request (and one, when a version starts, for its `onStart`); `skate test` makes one per test file. Each session is an instance of the VM (`Vm::session`) with its own registers and values, plus limits on how deep calls may go, how long the run may take, and how much memory its values may use.

A session ends in one of two ways. Either the function it was asked to call returns a value, or the run stops with a **trap**: a record of why it stopped (a panic, a time limit, a memory limit, calls nested too deeply) together with a stack trace. Chapter 13 describes the loop that executes instructions, and chapter 28 covers panics and traps.

### What the bytecode is, and isn't

Four facts about the format follow from this pipeline.

**The bytecode is only in memory.** There is no bytecode file. `skate serve` compiles the project from source each time it starts, and the `Code` value exists only for as long as the process does. That matches how Skate is meant to be deployed (copy the source files, start the server). It also means that the format doesn't have to stay compatible between releases. Serialising bytecode to disk is planned, not built; chapter 37 discusses what it would involve.

**The bytecode is typed, but doesn't carry its types.** The instructions were chosen with full knowledge of the types (`AddS64` adds two `integer`s), and the verifier and the VM rely on that. But the bytecode doesn't record most of the types themselves, and the verifier doesn't check them today. A type-aware verifier is planned (chapter 37).

**The bytecode is for web mode only.** Skate's compiled mode, which will build native binaries, is planned to start from the typed IR, not from the bytecode. Both backends read the IR, and neither reads the other's output. So a decision about the bytecode never limits compiled mode, and the bytecode can be designed only for a fast, safe interpreter.

**The bytecode is designed for the VM, not for people.** The disassembler makes it readable, but the format itself is a Rust data structure that is easy for the interpreter to use: instructions that are fixed in size, operands that are plain numbers, and tables indexed by those numbers. Chapter 7 describes that structure.

### Where each step lives

| Step | Crate | Entry point |
|---|---|---|
| Parse | `skate-syntax` | `parse` |
| Check and lower | `skate-semantics` | `analyze` |
| Emit | `skate-compile` | `compile` |
| Verify | `skate-bytecode` | `verify` |
| Disassemble | `skate-bytecode` | `disassemble` |
| Load | `skate-vm` | `Vm::loading`, `compute_globals` |
| Run | `skate-vm` | `Vm::session`, `call` |
| All of the above | `skate-program` | `load`, `Loaded::session` |

The rest of the book is about the bottom half of that table. Part II describes the bytecode as a data format, Part III the machine that runs it, and Part IV each instruction in turn.
