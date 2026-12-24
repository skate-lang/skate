# skate-compile

Compiles the checked IR (from `skate-semantics`) to bytecode
(`skate-bytecode`). It never reads a syntax tree.

## What it's for

Given a program that `skate-semantics` analysed without errors,
`compile` turns every function's IR body into a list of `Op`s and fills
in the tables those instructions index: record layouts and field names,
constants, trace sites, natives, hooks, dispatch tables for
requirements, top-level constants, and embedded files. The result is a
`skate_bytecode::Code`.

The code's own comments explain three design points:

- **Generic bodies stay polymorphic**: they run on tagged values. Only
  functions with explicit type parameters (`$Row: type`) are
  instantiated, once for each list of types they're called with. So a
  type built from a parameter (`$Row[]`) is a constant in each instance.
  The compiler finds the instances with a worklist that starts from the
  roots (every function without type parameters).
- **Emission is a destination-driven tree walk** with fixed registers
  for locals (parameters, then captures, then the rest) and stacked
  temporaries above them, released after each statement.
- **A liveness pass moves a local at its last use** instead of copying
  it. So a value that a loop changes keeps a single owner, and is
  changed in place. `Options { moves: false }` turns this off, for
  measurements and to find a fault by elimination.

It is not responsible for:

- deciding whether a program is valid, or reporting anything: the
  checker does that, and `compile` assumes it found no errors;
- the instruction set, the `Code` containers, the verifier, and the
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
    `PrimOp`), the types table, symbols, and `Program`;
  - `skate-bytecode` — `Op`, `Code`, and everything in it;
  - `skate-diagnostics` — `FileId` only.
- **Called by:** `skate-program` (every `load*` and `compile*`
  function), `skate-conformance`, and the `check` fuzz target. Every
  program that runs or builds Skate uses it through `skate-program`:
  `skate serve`, `skate test`, `skate run`, and `skate build`, which
  also writes the disassembly with `--emit listing`. `skate check`
  doesn't compile. It only verifies a `.sk8r` that you give it.

## Important pieces

1. **`src/lib.rs`** — `compile`, `Options`, and the `Compiler` that owns
   the tables. `Compiler::run` does all the work, in this order: layouts
   and known error tags; embedded files; a placeholder id for every
   function that doesn't take types, so that calls can refer to
   functions compiled later; field types; globals; the worklist of
   `(function, substitution, id)`, which `emit::function` empties; then
   test files, setters, field defaults, and dispatch tables.
   - `Compiler::callee` is where a call to a function taking types
     creates (or reuses) an instance and queues it.
   - `Compiler::type_desc` turns a checker `TypeId` into the bytecode's
     `TypeDesc` under a substitution; `shape` and `layouts` build record
     tags; `native`, `hook`, and `field` intern the entries of their
     tables.
   - `int_width` and `float_width` map number kinds to `Width`.
2. **`src/emit.rs`** — one function's instructions. `emit::function`
   assigns registers, runs the liveness pass, and walks the body:
   `stmt`, `expr_into(expr, d)` (leave the value in register `d`),
   `operand` (a local read in place), `prim_op`, `template_into`,
   `constant_into`, and the jump helpers `jump`/`patch`/`jump_to`.
   `defer` blocks run on every exit (`run_defers`). The free functions
   `arithmetic` and `compare` pick the instruction for a number kind.
3. **`src/liveness.rs`** — last uses. A backwards pass over the
   structured body. It analyses a loop until the result stops changing
   (a fixed point), then once more to mark the last uses. It identifies
   a read by its node's address.

## Change recipes

### Emit a new instruction

1. Add it to `define_ops!` in `skate-bytecode`'s `src/op.rs` (see that
   crate's README for the verifier and disassembler).
2. Emit it from `src/emit.rs`.
3. Execute it in `skate-vm`'s interpreter loop (`Vm::run` in
   `src/vm.rs`). The match is exhaustive, so the build fails until you
   do.
4. Add a feature case in `corpus/features/` that compiles to it and
   runs: `skate-conformance`'s coverage test fails for any `Op::NAMES`
   entry that no feature case emits. Because every feature case runs, an
   instruction that one emits is also executed.

### Compile a new IR node

1. The node comes from `skate-semantics` (`src/ir.rs`); see that
   crate's README for lowering to it.
2. Handle it in `Emitter::expr` or `Emitter::stmt` in `src/emit.rs`. If
   it reads or writes locals, handle it in `src/liveness.rs` too.
   Otherwise the compiler may move a value that a later read still
   needs.
3. Name it in `skate-conformance`'s `src/lib.rs` (`name_forms!`, whose
   matches are exhaustive, so the build fails until you do), and walk
   its children there. The coverage test requires a case for every named
   form.
4. Add a feature case that lowers to it and runs, as the coverage test
   requires.

### Change how something is emitted

Change `src/emit.rs`, then `make bless` and read the disassembly diffs:
`tests/snapshots/compile__ok_projects_compile_and_verify@*.snap` here,
and every `corpus/features/*/bytecode.snap`. If a change should not
alter behaviour, every feature case's `// expect:` must still pass.

## Testing it

```sh
cargo nextest run -p skate-compile
```

- **`tests/compile.rs`** reads `corpus/semantic/ok/` (the projects the
  checker's own `tests/semantic.rs` snapshots as IR):
  - `ok_projects_compile_and_verify` — each project compiles and passes
    `skate_bytecode::verify`, and the test takes a snapshot of its
    disassembly (the project's own files only);
  - `the_corpus_covers_every_ir_node` — every `ExprKind`, `Stmt`,
    `Place`, and listed `PrimOp` appears in some unpoisoned function of
    that corpus;
  - `values_move_at_their_last_use`,
    `a_local_read_in_place_later_is_not_moved_before`, and
    `moves_can_be_turned_off` — the liveness pass, on the
    `corpus/semantic/ok/moves` project;
  - `a_handle_is_described_as_other_not_as_a_record`,
    `the_verifier_refuses_bytecode_that_is_wrong`, and
    `a_standard_library_addition_leaves_the_disassembly_alone` (the
    disassembly names functions by symbol, so a new std function changes
    nothing in it).
- **The feature corpus** compiles every case in `corpus/features/`,
  verifies it, writes the snapshot `bytecode.snap` beside it, then runs
  it (`skate-conformance`'s `cases_check_compile_and_run`).
- **`corpus/vm/`** compiles and runs again through `skate-program`'s
  `tests/programs.rs`, from source and from a round-tripped `.sk8r`.
- **Fuzzing:** the `check` target (`make fuzz FUZZ=check`) compiles
  every program the checker accepts and requires the verifier to
  accept the result.
- `make bless` rewrites snapshots; `git diff` is the review.

## Invariants and gotchas

- **`compile` assumes a clean analysis.** It doesn't check for errors. A
  function the checker poisoned compiles to a single `Unreachable`,
  which traps if it runs. The checker guarantees that a poisoned
  function has a diagnostic (E0800 if nothing more exact applies). So
  this happens only if a caller compiles a program with errors.
- **The verifier catches this crate's bugs.** `skate_program::validate`
  verifies everything this crate emits when the program loads. A failure
  there is a compiler bug, reported as `LoadError::Compiler`. Run the
  verifier in any new test that compiles.
- **Function ids differ between the IR and the bytecode.** A function
  that takes types has no slot of its own, only one for each instance.
  So never map one id to the other: use symbols.
- **Liveness depends on node addresses** (`src/liveness.rs`). Don't
  clone or rebuild IR nodes between the liveness pass and emission, or
  the last-use marks won't match.
- **Moves leave `null` behind** (`Op::Move`). A wrong last-use mark
  appears as a `null` where a value was expected, usually in a loop. To
  check whether a move is the cause, compile with `Options { moves:
  false }`.
- **Registers are `u16`, and constants, sites, and similar operands
  index per-function windows with 16 bits** (`skate-bytecode`'s
  `op.rs`). An instruction must stay 8 bytes, and a `const` assertion
  there enforces this.

## See also

- [`../README.md`](../README.md) — the crates overview.
- [`../skate-semantics/README.md`](../skate-semantics/README.md) — where
  the IR comes from.
- [`../skate-bytecode/README.md`](../skate-bytecode/README.md) — the
  instruction set, verifier, and disassembler.
- [`../skate-vm/README.md`](../skate-vm/README.md) — what runs it.
- [`../skate-conformance/README.md`](../skate-conformance/README.md) —
  the coverage checks.
- User-facing docs: `skate build` (`docs/<minor>/tools/build.md`)
  (`--emit listing`).
