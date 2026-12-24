## Introduction

Skate is a strictly typed programming language for websites and JSON APIs. In its web mode, a Skate program isn't run directly from its source text, and it isn't turned into machine code. It is compiled into **bytecode**, a compact list of simple instructions. Skate's own **virtual machine** (VM) runs that bytecode. The VM is a program written in Rust that reads the instructions one by one and carries them out.

This book is about that bytecode and that machine: what a compiled Skate program contains, what each instruction means, and exactly what the VM does when it runs one.

### Who this book is for

You are a programmer. You can read code in one or two languages, and you can follow a short piece of Rust, but you don't need to know Rust well.

You don't need to know Skate. The book shows short pieces of Skate where they help explain an instruction, and says what each piece means, but it never teaches the language. For that, read the Skate language book.

You don't need to know how interpreters or virtual machines work, either. The book starts from the beginning: what a VM is, why languages use them, and how a machine that only understands numbered instructions can run a program written in words. Every term is explained where it first appears, and Appendix B collects them all.

### What you'll be able to do

By the end you should be able to:

- read any disassembled Skate program and say what each instruction does, what is in each register, and why the compiler chose that instruction;
- follow a run through the VM step by step: calls and returns, jumps, how values are shared and copied, how a failure passes from function to function, and how a run stops;
- explain the reasons behind the design: why a register machine, why instructions are typed, why the bytecode is checked once when it loads, why values are reference-counted trees;
- find your way around the code that produces, checks, and runs the bytecode (`skate-compile`, `skate-bytecode`, and `skate-vm`), and change it, up to adding a new instruction from start to finish.

In short, the goal is that you could have built this part of Skate yourself, and could now maintain it.

### What this book is not

As we said above, it isn't a Skate tutorial. It isn't a general textbook on virtual machines either. Where you need a general idea (a stack machine, a dispatch loop, reference counting), the book explains enough for you to understand Skate's choice, and Appendix C names books and papers that say more.

It also isn't about Skate's compiled mode, which is planned to build native programs from the same typed IR the bytecode comes from, without the bytecode. Chapter 5 explains how the two relate.

### A format that is still moving

Skate is young, and its bytecode isn't a stable public format. `skate build` can write a program's bytecode to a `.sk8r` file, but only the same build of Skate reads that file. So the bytecode only has to agree with the VM that was built with it. Instructions are added, renamed, and removed as the language grows.

This book describes the bytecode as it is in the code. Where something is planned but not built, it says so and marks it **(later)**. Listings in the book are real compiler output, produced with `skate build --emit listing`; if your output differs, the compiler has changed since the book was written, and the code is correct, not the book.

### How the book is organised

**Part I, Foundations**, builds the background. Chapter 3 explains interpreters, compilers, and virtual machines. Chapter 4 compares the two classic kinds of VM, stack machines and register machines, and says why Skate's is a register machine. Chapter 5 follows a program through Skate's whole pipeline, from source text to a running VM. Chapter 6 runs a small program by hand, one instruction at a time.

**Part II, The format**, describes a compiled program as data: the tables it is made of, its functions, how an instruction and its operands are encoded, the constant pool, and how to read the disassembler's output.

**Part III, The machine**, describes the VM: how a program is loaded and checked, the loop that runs instructions, registers and frames, how values are represented in memory, how they are shared and copied, and how memory is counted.

**Part IV, The instruction set**, takes the instructions family by family: loads and moves, numbers, comparison, strings, control flow, records, collections, calls, dispatch, results and failures, panics, templates, SQL, globals, and source locations.

**Part V, Working on the bytecode**, is for people who will change it: how the emitter turns the IR into instructions, the verifier, how the bytecode is tested, a walkthrough of adding an instruction, and what is planned.

The appendices are an instruction reference, a glossary, and further
reading.

### How to read it

If you are new to VMs, read Parts I to III in order; each chapter builds on the ones before it. You can then read Part IV in order, or read only the chapters you need, because each one mostly makes sense without the others. Part V assumes that you have read all the earlier parts.

If you already know how VMs work, read Part I quickly, then read Parts II and III. Read all of chapter 6, because it introduces the notation that the rest of the book uses.

If you need to know what one instruction does, go to Appendix A, which points to the chapter that explains it.

### Following along

You can reproduce every listing. Put a program in `src/index.sk8` next to a `skate.toml` containing the line `[project]`, then run:

```sh
skate build --emit listing
```

That writes the program's listing, the bytecode as text, to a `.sk8listing` file beside `skate.toml`, named after the project's directory. It holds every function that the program can call: your own, and the standard library's that they use. `--only index.main` limits the listing to one function, which you name as the listing does, by file and name. `-o -` prints the listing instead of writing a file. `--emit intermediate` writes the typed IR the bytecode is made from instead, which is useful for seeing what the compiler started with. The quickest way to learn the instruction set is to disassemble small programs of your own, and to predict the output before you look at it.
