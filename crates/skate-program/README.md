# skate-program

Loads a Skate program and runs its functions: the library behind
`skate serve`, `skate test` and the VM's own tests.

`load` checks the project (errors stop it), compiles it to bytecode,
verifies the bytecode, computes the top-level constants in dependency
order (a cycle the checker couldn't see stops the load, naming every
constant in it) and freezes them so one loaded program can be shared.
`Loaded::session` gives a VM over it that runs functions.
