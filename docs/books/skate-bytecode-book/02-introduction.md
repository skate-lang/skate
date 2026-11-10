## Introduction

Skate is a strictly typed programming language for websites and JSON APIs. In its web mode, a Skate program isn't run directly from its source text, and it isn't turned into machine code. It is compiled into **bytecode**, a compact list of simple instructions, and that bytecode is run by Skate's own **virtual machine** (VM), a program written in Rust that reads the instructions one by one and carries them out.

This book is about that bytecode and that machine: what a compiled Skate program contains, what each instruction means, and exactly what the VM does when it runs one.

### Who this book is for

You are a programmer. You can read code in a language or two, and you can follow a short snippet of Rust, though you needn't be fluent in it.

You don't need to know Skate. The book shows short pieces of Skate where they help explain an instruction, and says what each piece means, but it never teaches the language. For that, read the Skate language book.

You don't need to know how interpreters or virtual machines work, either. The book starts from the beginning: what a VM is, why languages use them, and how a machine that only understands numbered instructions can run a program written in words. Every term is explained where it first appears, and Appendix B collects them all.

### What you'll be able to do

By the end you should be able to:

- read any disassembled Skate program and say what each instruction does, what is in each register, and why the compiler chose that instruction;
- follow a run through the VM step by step: calls and returns, jumps, how values are shared and copied, how failures travel and how a run stops;
- explain the reasons behind the design: why a register machine, why instructions are typed, why the bytecode is checked once when it loads, why values are reference-counted trees;
- find your way around the code that produces, checks and runs the bytecode (`skate-compile`, `skate-bytecode` and `skate-vm`), and change it, up to adding a new instruction from start to finish.

In short, the goal is that you could have built this part of Skate yourself, and could now maintain it.

### What this book is not

It isn't a Skate tutorial, as above, and it isn't a general textbook on virtual machines. Where a general idea is needed (a stack machine, a dispatch loop, reference counting), it is explained enough to understand Skate's choice, and Appendix C points to fuller treatments.

It also isn't about Skate's compiled mode, which is planned to build native programs from the same typed IR the bytecode comes from, without the bytecode. Chapter 5 explains how the two relate.

### A format that is still moving

Skate is young, and its bytecode isn't a stable public format. Nothing is written to disk: a program is compiled from source each time it is loaded, so the bytecode only ever has to agree with the VM built alongside it. Instructions are added, renamed and removed as the language grows.

This book describes the bytecode as it is in the code. Where something is planned but not built, it says so and marks it **(later)**. Listings in the book are real compiler output, produced with `skate check --emit=bytecode`; if your output differs, the compiler has moved on, and the code is the authority.

### How the book is organised

**Part I, Foundations**, builds the background. Chapter 3 explains interpreters, compilers and virtual machines. Chapter 4 compares the two classic shapes of VM, stack machines and register machines, and says why Skate's is a register machine. Chapter 5 follows a program through Skate's whole pipeline, from source text to a running VM. Chapter 6 runs a small program by hand, one instruction at a time.

**Part II, The format**, describes a compiled program as data: the tables it is made of, its functions, how an instruction and its operands are encoded, the constant pool, and how to read the disassembler's output.

**Part III, The machine**, describes the VM: how a program is loaded and checked, the loop that runs instructions, registers and frames, how values are represented in memory, how they are shared and copied, and how memory is counted.

**Part IV, The instruction set**, takes the instructions family by family: loads and moves, numbers, comparison, strings, control flow, records, collections, calls, dispatch, results and failures, panics, templates, SQL, globals and source locations.

**Part V, Working on the bytecode**, is for people who will change it: how the emitter turns the IR into instructions, the verifier, how the bytecode is tested, a walkthrough of adding an instruction, and what is planned.

The appendices are an instruction reference, a glossary and further reading.

### How to read it

If you are new to VMs, read Parts I to III in order; each chapter builds on the ones before it. Part IV can then be read in order or dipped into, since each chapter there stands mostly on its own. Part V assumes all of the above.

If you already know how VMs work, skim Part I (chapter 6 is still worth reading, since it introduces the notation used throughout), then read Parts II and III.

If you need to know what one instruction does, go to Appendix A, which points to the chapter that explains it.

### Following along

Every listing can be reproduced. Put a program in `src/index.sk8` next to a `skate.toml` containing the line `[project]`, then run:

```sh
skate build --emit listing
```

That writes the program's listing, the bytecode as text, to a `.sk8listing` file beside `skate.toml`, named after the project's directory. It holds what the program can reach: your functions and the standard library's that they call. `--only index.main` narrows it to one function, named by file and name as the listing names it, and `-o -` prints it instead. `--emit intermediate` writes the typed IR the bytecode is made from instead, which is useful for seeing what the compiler started with. Disassembling small programs of your own and predicting the output before you look is the quickest way to learn the instruction set.
