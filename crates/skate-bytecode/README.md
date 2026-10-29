# skate-bytecode

The bytecode shared by the compiler (`skate-compile`) and the VM
(`skate-vm`): the instruction set, the compiled program's containers,
constants, a disassembler and a verifier.

Every instruction is an 8-byte `Op`. The instruction list is written once
(`ops!` in `op.rs`); the enum, the disassembler and the verifier are
generated from it, so adding an instruction in one place updates all
three.
