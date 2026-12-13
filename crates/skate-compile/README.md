# skate-compile

Compiles the checked IR (from `skate-semantics`) to bytecode
(`skate-bytecode`). It never reads a syntax tree.

## What it's for

Given a program that `skate-semantics` analysed without errors,
`compile` turns every function's IR body into a list of `Op`s and fills
in the tables those instructions index: record layouts and field names,
constants, trace sites, natives, hooks, dispatch tables for
requirements, top-level constants, embedded files. The result is a
`skate_bytecode::Code`.

Three design points, carried over from the code's own comments:

- **Generic bodies stay polymorphic**: they run on tagged values. Only
  functions with explicit type parameters (`$Row: type`) are
  instantiated, once per list of types they're called with, so a type
  built from a parameter (`$Row[]`) is a constant in each instance. The
  instances are found from the roots (every function without type
  parameters) through a worklist.
- **Emission is a destination-driven tree walk** with fixed registers
  for locals (parameters, then captures, then the rest) and stacked
  temporaries above them, released after each statement.
- **A liveness pass moves a local at its last use** instead of copying
  it, so a value changed in a loop stays unique and is changed in
  place. `Options { moves: false }` turns this off, for measurements
  and bisecting.

It is not responsible for:

- deciding whether a program is valid, or reporting anything: the
  checker does that, and `compile` assumes it found no errors;
- the instruction set, the `Code` containers, the verifier and the
  disassembler: `skate-bytecode`;
- running the result: `skate-vm`, driven by `skate-program`;
- writing a `.sk8r` file: `skate-program`'s `compiled.rs`.

## Place in the system

```
skate-semantics ──(Analysis.module: ir::Module, Types)──► skate-compile ──(Code)──► skate-bytecode::verify ──► skate-vm
```

- **In:** `&Program`, `&Analysis` (its `module` and `types`), `&Options`.
- **Out:** `skate_bytecode::Code`. Nothing else: no diagnostics.
- **Depends on:**
  - `skate-semantics` — the IR (`ir::Module`, `ExprKind`, `Stmt`,
    `PrimOp`), the types table, symbols and `Program`;
  - `skate-bytecode` — `Op`, `Code` and everything in it;
  - `skate-diagnostics` — `FileId` only.
- **Called by:** `skate-program` (every `load*` and `compile*`
  function), `skate-conformance`, and the `check` fuzz target. Every
  program that runs or builds Skate reaches it through `skate-program`:
  `skate serve`, `skate test`, `skate run` and `skate build` (which also
  writes the disassembly with `skate build --emit listing`). `skate
  check` doesn't compile; it only verifies a `.sk8r` it's given.

## Important pieces

1. **`src/lib.rs`** — `compile`, `Options`, and the `Compiler` that
   owns the tables. `Compiler::run` is the whole order of work:
   layouts and known error tags, embedded files, a placeholder id for
   every function that doesn't take types (so calls can refer to
   functions compiled later), field types, globals, then the worklist
   of `(function, substitution, id)` that `emit::function` drains, then
   test files, gates, field defaults and dispatch tables.
   - `Compiler::callee` is where a call to a function taking types
     creates (or reuses) an instance and queues it.
   - `Compiler::type_desc` turns a checker `TypeId` into the bytecode's
     `TypeDesc` under a substitution; `shape` and `layouts` build record
     tags; `native`, `hook` and `field` intern their tables.
   - `int_width` and `float_width` map number kinds to `Width`.
2. **`src/emit.rs`** — one function's instructions. `emit::function`
   assigns registers, runs the liveness pass, and walks the body:
   `stmt`, `expr_into(expr, d)` (leave the value in register `d`),
   `operand` (a local read in place), `prim_op`, `template_into`,
   `constant_into`, and the jump helpers `jump`/`patch`/`jump_to`.
   `defer` blocks run on every exit (`run_defers`). The free functions
   `arithmetic` and `compare` pick the instruction for a number kind.
3. **`src/liveness.rs`** — last uses. A backwards pass over the
   structured body; a loop is analysed to a fixed point first, then
   once more to mark. Reads are identified by their node's address.

## Change recipes

### Emit a new instruction

1. Add it to `define_ops!` in `skate-bytecode`'s `src/op.rs` (see that
   crate's README for the verifier and disassembler).
2. Emit it from `src/emit.rs`.
3. Execute it in `skate-vm`'s interpreter loop (`Vm::run` in
   `src/vm.rs`); the match is exhaustive, so the build tells you.
4. Add a feature case in `corpus/features/` that compiles to it and
   runs: `skate-conformance`'s coverage test fails for any `Op::NAMES`
   entry no feature case emits, since an instruction a feature case
   emits is one a test executes.

### Compile a new IR node

1. The node comes from `skate-semantics` (`src/ir.rs`); see that
   crate's README for lowering to it.
2. Handle it in `Emitter::expr` or `Emitter::stmt` in `src/emit.rs`.
   If it reads or writes locals, handle it in `src/liveness.rs` too, or
   a value may be moved out from under a later read.
3. Name it in `skate-conformance`'s `src/lib.rs` (`name_forms!`, whose
   matches are exhaustive, so the build tells you), and walk its
   children there: a named form is one the coverage test requires.
4. Add a feature case that lowers to it and runs, which the coverage
   test asks of every form.

### Change how something is emitted

Change `src/emit.rs`, then `make bless` and read the disassembly diffs:
`tests/snapshots/compile__ok_projects_compile_and_verify@*.snap` here,
and every `corpus/features/*/bytecode.snap`. A change that should not
alter behaviour must leave every feature case's `// expect:` passing.

## Testing it

```sh
cargo nextest run -p skate-compile
```

- **`tests/compile.rs`** reads `corpus/semantic/ok/` (the projects the
  checker's own `tests/semantic.rs` snapshots as IR):
  - `ok_projects_compile_and_verify` — each compiles, passes
    `skate_bytecode::verify`, and its disassembly (the project's own
    files only) is snapshotted;
  - `the_corpus_covers_every_ir_node` — every `ExprKind`, `Stmt`,
    `Place` and listed `PrimOp` appears in some unpoisoned function of
    that corpus;
  - `values_move_at_their_last_use`,
    `a_local_read_in_place_later_is_not_moved_before` and
    `moves_can_be_turned_off` — the liveness pass, on the
    `corpus/semantic/ok/moves` project;
  - `a_handle_is_described_as_other_not_as_a_record`,
    `the_verifier_refuses_bytecode_that_is_wrong`, and
    `a_standard_library_addition_leaves_the_disassembly_alone` (renderings
    name functions by symbol, so a new std function moves nothing).
- **The feature corpus** compiles every case in `corpus/features/`,
  verifies it and snapshots `bytecode.snap` beside it, then runs it
  (`skate-conformance`'s `cases_check_compile_and_run`).
- **`corpus/vm/`** compiles and runs again through `skate-program`'s
  `tests/programs.rs`, from source and from a round-tripped `.sk8r`.
- **Fuzzing:** the `check` target (`make fuzz FUZZ=check`) compiles
  every program the checker accepts and requires the verifier to
  accept the result.
- `make bless` rewrites snapshots; `git diff` is the review.

## Invariants and gotchas

- **`compile` assumes a clean analysis.** It doesn't check for errors.
  A function the checker poisoned compiles to a single `Unreachable`,
  which traps if run; the checker guarantees a poisoned function has a
  diagnostic (E0800 at worst), so this only happens if a caller
  compiles a program with errors.
- **The verifier is the backstop.** Whatever this crate emits is
  verified at load (`skate_program::validate`), and a failure there is
  a compiler bug, reported as `LoadError::Compiler`. Run the verifier in
  any new test that compiles.
- **Function ids differ between the IR and the bytecode.** A function
  taking types gets no slot of its own, only one per instance, so
  never map one id to the other; use symbols.
- **Liveness depends on node addresses** (`src/liveness.rs`). Don't
  clone or rebuild IR nodes between the liveness pass and emission, or
  the last-use marks won't match.
- **Moves leave `null` behind** (`Op::Move`). A wrong last-use mark
  shows up as a `null` where a value was expected, usually in a loop:
  rule moves out with `Options { moves: false }` when chasing one.
- **Registers are `u16` and constants, sites and similar operands are
  per-function windows of 16 bits** (`skate-bytecode`'s `op.rs`); an
  instruction must stay 8 bytes, which a `const` assertion there
  enforces.

## See also

- [`../README.md`](../README.md) — the crates map.
- [`../skate-semantics/README.md`](../skate-semantics/README.md) — where
  the IR comes from.
- [`../skate-bytecode/README.md`](../skate-bytecode/README.md) — the
  instruction set, verifier and disassembler.
- [`../skate-vm/README.md`](../skate-vm/README.md) — what runs it.
- [`../skate-conformance/README.md`](../skate-conformance/README.md) —
  the coverage gates.
- User-facing docs: `skate build` (`docs/<minor>/tools/build.md`)
  (`--emit listing`).
