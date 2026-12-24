# skate-bytecode

The bytecode that the compiler (`skate-compile`) and the VM (`skate-vm`)
share: the instruction set, the compiled program's containers,
constants, a disassembler, and a verifier.

## What it's for

This crate is the contract between the compiler and the interpreter.
It defines:

- **the instruction set**, `Op`: every instruction is 8 bytes, with
  registers, constant indexes, jump offsets, and table ids as typed
  operands (`Reg`, `Konst`, `Off`, `FunctionId`, `Tag`, `FieldId`,
  `NativeId`, `Site`, …);
- **a compiled program**, `Code`: the functions and every table their
  operands index (constants, record layouts, field names, natives, trace
  sites, requirement dispatch, hook tables, globals, files, embedded
  files);
- **the verifier**, `verify`, which runs once when a program is loaded,
  so that the VM can trust every operand;
- **the disassembler**, `disassemble` and friends: a program as text,
  for `skate build --emit listing` and snapshot tests;
- **reachability over bytecode**, `reachable`, for a `.sk8r` that has no
  IR to read it from;
- **the format fingerprint**, `FORMAT`, which a `.sk8r` header carries.

The instruction list is written once, in the `define_ops!` invocation in
`src/op.rs`. The macro generates the `Op` enum, `Op::NAMES`, `Op::name`,
and `Op::operands` from it. The disassembler and the verifier read
operands through `Op::operands`, so you describe a new instruction in
one place.

It is not responsible for:

- choosing instructions: `skate-compile`;
- executing them or the runtime value representation: `skate-vm`;
- the `.sk8r` file around `Code` (header, packing, settings):
  `skate-program`'s `src/compiled.rs`.

## Place in the system

```
skate-compile ──writes──► Code ──verify──► skate-vm runs it
                           │
                           └─ serialised with postcard into a .sk8r by skate-program
```

- **Depends on** `skate-html`, for `skate_html::Slot`, which describes
  where each HTML template value goes. `Code::slots` holds them.
  External: `serde` and `postcard`.
- **Called by:**
  - `skate-compile` (builds a `Code`);
  - `skate-vm` (runs one) and `skate-std` (natives read `Code`,
    `TypeDesc`, and `type_text`);
  - `skate-program` (`verify` at load, `FORMAT` in the `.sk8r`
    header);
  - `skate-build` (`disassemble_where` for `--emit listing`,
    `reachable`, `type_text`);
  - `skate-conformance`, and the `check` fuzz target;
  - `skate-check`, `skate-run`, and `skate-serve`, as a dev-dependency.

## Important pieces

1. **`src/op.rs`** — read the module comment first: registers are
   numbered within a frame (parameters, captures, other locals,
   temporaries); constants, sites, and similar operands index
   per-function sections, so they fit in 16 bits; jump offsets are
   relative to the next instruction. Then:
   - the operand newtypes and `Width`, `CmpOp`, `Kind`;
   - `Operand` and `ToOperand`, the uniform view of an operand;
   - `define_ops!` and the instruction list, grouped by job (loads and
     moves; arithmetic per number kind; comparison; control flow;
     records and type tests; arrays and maps; functions and calls;
     templates with unfilled placeholders; SQL queries; results and
     panics);
   - `Op::jump`, `jump_target`, `set_jump`, and `ends_block`.
   - `const _: () = assert!(std::mem::size_of::<Op>() == 8);`.
2. **`src/code.rs`** — `Code` and its parts: `Function` (its `ops`,
   `source_map`, constant and trace site sections, `frame_size`, `signature`,
   `native`, `symbol`), `Constant`, `Layout`, `Native`, `Signature`,
   `TypeDesc`, `Dispatch`, `HookTable`, `Global`, `KnownErrors`,
   `EmbeddedFile`, `Origin`, `DecimalBits`.
3. **`src/verify.rs`** — `verify(&Code)` checks that:
   - every signature agrees with its parameter and capture counts,
     and a native's signature agrees with the native table;
   - the frame holds the parameters and captures;
   - execution can't continue past the last instruction;
   - every operand is in range;
   - every call window fits the frame and passes as many arguments as
     the callee takes;
   - every global's initialiser exists and takes no parameters.

   It does *not* check the types of values. The VM's
   `Limits::checked` mode does that.
4. **`src/disasm.rs`** — one block per function: a header with its
   symbol, file, parameter count, and frame size, its signature, the
   register names, then one instruction per line with constants inline,
   jumps as `-> pc`, and `; line:column` where the location changes.
   `disassemble_files` and `disassemble_where` filter functions;
   natives and `skate build` also use `type_text` and `signature_text`.
5. **`src/reach.rs`** — `reachable`: the same walk as
   `skate_semantics::reach`, over bytecode.
6. **`build.rs`** — computes `FORMAT`, an FNV-1a hash of the source of
   `src/op.rs`, `src/code.rs`, `../skate-html/src/lib.rs`, and
   `../skate-program/src/compiled.rs`.

## Change recipes

### Add an instruction

1. Add it to the `define_ops!` list in `src/op.rs`, in the right group,
   with a `///` line if its meaning isn't obvious from the name. Use the
   operand newtypes, so that the verifier and disassembler understand
   it. A new operand kind needs an `Operand` variant, a `to_operand!`
   entry, and a range check in `verify_function`.
2. If it jumps or ends a block, add it to `jump`/`jump_target`/
   `set_jump`/`ends_block`. If it uses a window of registers (a call, a
   constructor), add it to `window` in `src/verify.rs`, so that the
   verifier checks the window against the frame. If it's a call, add it
   to the arity check beside `window` too.
3. Keep it within 8 bytes, or the `size_of` assertion fails the build.
4. Emit it in `skate-compile` (`src/emit.rs`) and execute it in
   `skate-vm` (`Vm::run` in `src/vm.rs`; the match is exhaustive).
5. Make a feature case in `corpus/features/` compile to it:
   `skate-conformance`'s coverage test checks that every `Op::NAMES`
   entry is emitted, and so run, by a feature case.
6. `make bless` and read the bytecode snapshots that changed.

Skate now refuses every `.sk8r` built before the change (see below).
This is intended.

### Add a table to `Code`

Add the field to `Code` in `src/code.rs`, fill it in `skate-compile`'s
`Compiler::run`, read it in `skate-vm`, and, if instructions index it,
check those indexes in `src/verify.rs`. Add it to the disassembler if a
reader of a listing needs it.

## Testing it

```sh
cargo nextest run -p skate-bytecode
```

This crate has only unit tests: in `src/verify.rs` (hand-built programs
that the verifier must accept or refuse) and in `src/code.rs`. The
crates before and after it in the pipeline test the rest:

- `skate-compile`'s `tests/compile.rs` verifies and disassembles every
  project in `corpus/semantic/ok/`, and
  `the_verifier_refuses_bytecode_that_is_wrong` damages a program by
  hand;
- `skate-conformance` verifies every feature case and snapshots its
  disassembly as `corpus/features/<case>/bytecode.snap`; its coverage
  test reads `Op::NAMES`;
- `skate-program`'s `tests/programs.rs` round-trips every
  `corpus/vm/ok/` program through a `.sk8r`. It checks that the bytecode
  reaches the same functions as the IR (`reachable` against
  `skate_semantics::reach`), and that a file with another `FORMAT` is
  refused;
- the `check` fuzz target verifies whatever the checker accepts.

## Invariants and gotchas

- **The fingerprint is strict.** `FORMAT` hashes the *source text* of
  `op.rs`, `code.rs`, `skate-html/src/lib.rs`, and
  `skate-program/src/compiled.rs` (`build.rs`). If you edit even a
  comment in one of them, `FORMAT` changes, and Skate refuses every
  `.sk8r` built before with "run `skate build` again". Two of those
  files are in other crates.
- **The verifier is structural, not typed.** It guarantees that the VM
  won't index out of range. It does not guarantee that a register holds
  the type an instruction expects. A checked run
  (`skate_vm::Limits::checked`, on for `skate test` and the corpus
  harnesses) tests values against signatures at every call.
- **Name functions by symbol, never by `FunctionId`,** in anything a
  person reads or a snapshot records. Ids are indexes into
  `Code::functions`, where the standard library comes first. So one new
  std function changes the id of every function after it
  (`src/disasm.rs`).
- **Sections are per function.** A `Konst` or `Site` is relative to the
  function's `consts`/`sites` range, not an index into the whole table.
- **`Code` is serialised with postcard,** which is not
  self-describing: field order is the format. That is another reason
  the fingerprint covers `code.rs`.

## See also

- [`../README.md`](../README.md) — the crates overview.
- [`../skate-compile/README.md`](../skate-compile/README.md) — writes
  `Code`.
- [`../skate-vm/README.md`](../skate-vm/README.md) — runs it.
- [`../skate-program/README.md`](../skate-program/README.md) — the
  `.sk8r` file and loading.
- User-facing docs: `skate build` (`docs/<minor>/tools/build.md`), for
  listings and how a `.sk8r` from another build is refused.
