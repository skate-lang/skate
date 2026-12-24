# skate-vm

Bytecode interpreter: values, execution, and per-request limits.

## What it's for

`skate-vm` runs the functions of a compiled `skate_bytecode::Code`. It
holds:

- **the runtime value**, `Value` (16 bytes, asserted): scalars and
  decimals inline, heap values behind a non-atomic `Rc` with
  copy-on-write. So Skate's value semantics need no copy until a shared
  value changes;
- **the interpreter**, `Vm`: registers in one `Vec`, an explicit frame
  stack (so deep recursion is a trap, an error that stops the run, and never
  crashes the thread), and
  natives called through a `NativeTable`;
- **the limits of a run**, `Limits`: frames, native nesting depth, wall
  time, and the memory that Skate values take. It also has a `checked`
  mode, which tests every call's arguments and result against the
  callee's signature;
- **traps**, `Trap`/`TrapKind`: why a run stopped, with a stack trace.
  `skate test`, the development error page, and the loader report it;
- **top-level constants shared between threads**: computed once at load,
  frozen into `FrozenValue`s, and thawed (copied back to ordinary
  values) once per worker thread;
- **rendering values as Skate would write them** (`render`), for tests,
  messages, and the corpus's `// expect:` lines.

It is not responsible for:

- the standard library's natives (HTTP, SQL, JSON, files, …): they are
  in `skate-std`, which registers them in a `NativeTable`. This crate
  registers only the language's own (`src/builtins.rs`: iteration over
  maps, sets, and iterators, and building maps, and sets);
- loading a program (checking, compiling, verifying, computing
  constants under a profile): `skate-program`;
- the instruction set and verifier: `skate-bytecode`. The VM trusts
  that `verify` has passed.

## Place in the system

```
skate-program ──load──► Vm::loading ─compute_globals─► FrozenGlobals
              ──run───► Vm::session (per request / test file / script run) ──call──► Value or Trap
                               │
                               └── NativeFn from skate-std's NativeTable
```

- **Depends on:**
  - `skate-bytecode` — `Code`, `Op`, `TypeDesc`;
  - `skate-html` — filling HTML templates (`skate_html::Fill`);
  - `skate-mf2` — locale-aware number formatting and plural categories
    for message values (`src/value.rs`);
  - `skate-log` — where a run's log entries go (`Logging`).
  External: `indexmap` (maps and sets keep insertion order) and
  `rust_decimal`.
- **Called by:**
  - `skate-std`, whose natives are `NativeFn`s over `&mut Vm` and
    `Args`;
  - `skate-program`, which loads and runs programs;
  - the programs `skate-serve`, `skate-test`, and `skate-run` directly
    (limits, traps, `interrupt`);
  - `skate-conformance`, the `json_parse`, `toml_build`, `html_render`,
    and `xml_render` fuzz targets, and `skate-explain`'s tests.

## Important pieces

1. **`src/lib.rs`** — the public API, and a summary of the life of a
   constant: computed on load (`Vm::loading`), frozen, thawed per thread
   (`Vm::session`).
2. **`src/value.rs`** — `Value` and its payloads (`Record`, `Closure`,
   `Failure`, `Iter`, `Dec`, `Template`, `Query`, `Resource`,
   `Handle`, `Json`, the secret wrapper), `Key` (a hashable map/set
   key), `equal`, and `unshare`. A successful `Result` is its value
   itself; `Value::Ok` exists only for a success holding a `Result`.
3. **`src/heap.rs`** — memory accounting. Every heap payload is a
   `Counted`. Its size is added to a per-thread count when it's made or
   copied, and subtracted when it's dropped. All changes use
   `heap::edit`, so growth is counted. Dropping is iterative. `resident`
   counts a thread's copies of the program's constants separately from
   any run.
4. **`src/vm.rs`** — the interpreter. Read in this order:
   - `NativeFn`, `Args`, `NativeTable` (`register`, `resolve`);
   - `Limits` and `Limits::enable_checks`;
   - `interrupt` and `CLOCK_EVERY`;
   - `Vm` and its constructors `loading` and `session`;
   - the entry points `call`, `call_value`, `compute_globals`,
     `global_value`;
   - the API natives use: `arg`/`take_arg`/`arg_mut`, `std_record`,
     `field`/`with_field`, `room_for` (memory), `check_limits`,
     `log`, `set_host`/`host_mut` (per-run state a host attaches);
   - `run` and `run_loop` ("the loop"), the `match op` over every
     instruction.
5. **`src/frozen.rs`** — `FrozenValue`, `FrozenGlobals`, `SharedSizes`:
   a deep copy with no reference counts, which one loaded program shares
   across threads. If two values hold the same part, it's copied once.
   `FrozenGlobals::enter` makes a program's constants the ones that a
   thread keeps (thread-local `THAWED`).
6. **`src/trap.rs`** — `TrapKind` (from `Panic` and `IntegerOverflow` to
   `Timeout`, `MemoryLimit`, `Internal`, `Unreachable`, `LoadCycle`,
   `Interrupted`), `Trap`, `Location`, and `TrapDiagnostic`, which holds
   the diagnostics when a check written in Skate refuses a program.
7. **`src/conform.rs`** — `holds`: whether a value's contents match a
   type. `value is { x: integer }` uses it for values that only the
   running program sees, and checked runs use it too.
8. **`src/fields.rs`** — which of a record's fields may appear when it's
   written out (as JSON, a form, a `Map`); `substitute` for type
   arguments.
9. **`src/render.rs`** — `render` (`MAX_RENDERED` caps it), `text`,
   `redact_url`.
10. **`src/depth.rs`** — `MAX_DEPTH` and the rule for every walk over a
    value: it doesn't recurse, or it stops at the limit (with the output
    cut off, or with a trap).
11. **`src/builtins.rs`** — the language's own natives.

## Change recipes

### Execute a new instruction

1. The instruction is added in `skate-bytecode` (`define_ops!` in
   `src/op.rs`) and emitted by `skate-compile`.
2. Add its arm to the `match op` in `Vm::run_loop`. Arithmetic traps
   on overflow (`TrapKind::IntegerOverflow`) and division by zero;
   follow the neighbouring arms.
3. If it allocates, use `heap`, so that the memory limit counts it. If
   it can loop or recurse on a value's depth, follow `src/depth.rs`.
4. A feature case in `corpus/features/` must emit and run it (the
   coverage test in `skate-conformance`). If it can raise a trap, add a
   case to `corpus/vm/err/`, which records the message in a snapshot.

### Add a runtime value kind

Add the variant to `Value` (keep it 16 bytes: the `size_of` assertion in
`src/value.rs` fails otherwise), and handle it in `equal`, `Key`'s
hashing, `render`, `holds` (`src/conform.rs`), freezing and thawing
(`src/frozen.rs`), and the `Footprint` count (`src/heap.rs`). Decide
whether a top-level constant may hold one. An iterator can't
(`TrapKind::CantFreeze`).

### Add a language-level native

Natives the *language* needs (not a std file's `native` declaration)
go in `src/builtins.rs` and are registered by `NativeTable::new`.
Everything else is a `skate-std` native: see that crate.

### Add a limit

Add the field to `Limits`, its check where the resource is used, and a
`TrapKind` if it needs its own. Cover it with a project in
`corpus/vm/limits/` (see below), and wire the setting through
`skate-config` and `skate-program` if a profile sets it.

## Testing it

```sh
cargo nextest run -p skate-vm                                  # unit tests
cargo nextest run -p skate-program --test programs             # corpus/vm
```

This crate has **no test targets of its own**. Its unit tests are in
`src/vm.rs` (arithmetic at every width, traps, checked calls),
`src/value.rs`, `src/frozen.rs`, `src/heap.rs`, and `src/render.rs`.
Other crates test how it runs whole programs, because a program needs
the checker and the compiler before it can run on the VM:

- **`corpus/vm/`**, read by `skate-program`'s `tests/programs.rs`:
  - `ok/<case>/` — `main`'s result must equal the text in the case's
    `expect.txt`, written by hand, run both from source and from a
    round-tripped `.sk8r`;
  - `err/<case>/` — the error that stops the load or the run is
    snapshotted (traps, stack traces, a cycle between constants);
  - `limits/<case>/` — the same under a 50 ms time limit and a 1 MiB
    memory limit (a case named `memory_*` gets a long time limit so it
    stops at memory).
- **`corpus/features/`** — every case is run to its `// expect:` value
  with `Limits::checked` on, by `skate-conformance`.
- **`skate-program`'s other targets** cover sharing between threads
  (`shared_constants.rs`, `shared_memory.rs`, `shared_bytes.rs`) and
  stack traces (`traces.rs`).
- **Fuzzing:** `json_parse`, `toml_build`, `html_render`, and
  `xml_render` in `fuzz/fuzz_targets/` reach the VM's values and
  rendering.
- **Benchmarks:** `make bench-vm` runs `skate-program`'s `benches/vm.rs`
  over the small programs in `crates/skate-program/benches/programs/`.

## Invariants and gotchas

- **A `Vm` and its `Value`s are single-threaded** (non-atomic `Rc`).
  Only `FrozenValue`s cross threads. A session thaws the constants that
  it reads, and the thread keeps them for every later session of the
  same program (`src/frozen.rs`).
- **Memory accounting is per thread** (`src/heap.rs`): a run's usage is
  the thread's count minus the count when the run started. So only one
  run at a time may use a thread. The count covers Skate values, not
  process memory. A native that builds a large Rust structure must count
  it itself (`Vm::room_for`), and `skate-program`'s
  `tests/native_memory.rs` checks this.
- **The clock is read every `CLOCK_EVERY` calls and backward jumps**,
  not every step (`src/vm.rs`), so a time limit stops a run soon after
  its deadline, not exactly at it.
- **`interrupt` is process-wide**: it stops every run in the process
  (`skate run` on SIGINT/SIGTERM).
- **No recursion on a value's depth.** A loop can make a value nest to
  any depth. So a walk is iterative, or it stops at `MAX_DEPTH` with the
  output cut off or with a trap (`src/depth.rs`). A recursive walk over
  a `Value` can overflow a worker's stack, which ends the whole server.
- **Natives nest the interpreter loop** (a native like `map` calls back
  into Skate), whose frame is large in debug builds. The corpus
  harnesses run on a thread with a 16 MiB stack for that reason
  (`skate-program`'s `tests/programs.rs`,
  `skate_conformance::run`).
- **A Rust panic in a native or the VM** is caught by
  `skate_program::Run` and becomes an `Internal` trap. After that, the
  run can't continue, and every later call returns the same trap.
- **Checked mode is slower**, because it walks values at every call. So
  servers leave it off, and tests turn it on (`Limits::enable_checks`).
  A checked-mode trap means the checker and the VM disagree, which is a
  compiler bug.

## See also

- [`../README.md`](../README.md) — the crates overview.
- [`../skate-bytecode/README.md`](../skate-bytecode/README.md) — the
  instructions it runs.
- [`../skate-program/README.md`](../skate-program/README.md) — loading,
  sessions, and the `corpus/vm` harness.
- [`../skate-conformance/README.md`](../skate-conformance/README.md).
- User-facing docs: values (`docs/<minor>/language/values.md`),
  `[limits]` (`docs/<minor>/tools/skate-toml/limits.md`),
  the request lifecycle (`docs/<minor>/tools/request-lifecycle.md`).
