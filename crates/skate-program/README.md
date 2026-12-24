# skate-program

This crate loads a Skate program and runs its functions. It's the
library behind `skate serve`, `skate test`, `skate run`, and `skate
build`, and it holds the harness for the VM's own corpus.

## What it's for

`skate-program` joins the stages of the pipeline. From a project on disk
(or a built `.sk8r`), it makes a program that is ready to run:

1. **check** it with `skate-semantics` (only the files the entrypoint,
   the declared scripts and, when asked, the tests reach); syntax and
   checker errors stop the load;
2. **compile** it with `skate-compile` into a `Compiled` (bytecode plus
   the files, packages, scripts, and `skate.toml` it was built with);
3. **validate** it: the bytecode verifies and this runtime has every
   native it calls;
4. **compute the top-level constants** in dependency order under a
   profile's parameters, then **freeze** them, so that every worker
   thread can share one `Loaded`. If the constants form a cycle that the
   checker couldn't see, the load stops and names every constant in it.

`Loaded::run` then gives a `Run` — a VM session for one request, test
file, or script run — with the entry points a server calls
(`on_request`, `on_start`, `on_timer`, `on_event`, `on_stream_event`,
`on_channel`).

It also owns the `.sk8r` file format (`src/compiled.rs`), what
`skate check app.sk8r` reports about one (`src/inspect.rs`), a
script's command line (`src/script.rs`), running a project's test files
(`src/testing.rs`), the `[limits] shared` check (`src/shared.rs`) and a
trap as JSON (`src/json.rs`).

It is not responsible for:

- the language rules, compilation, or execution themselves:
  `skate-semantics`, `skate-compile`, `skate-vm`;
- the standard library's natives and their process-wide settings:
  `skate-std` (this crate calls `skate_std::natives()` and its
  `set_*` functions);
- HTTP serving, reloading, and workers: `skate-serve`;
- command-line parsing and output for each command: the
  `skate-<command>` programs.

## Place in the system

```
                 ┌── skate-syntax / skate-semantics (check)
Project ──► skate-program ── skate-compile (compile) ──► Compiled ──► .sk8r (to_bytes / from_bytes)
                 │                                          │
                 └── skate-bytecode::verify, skate-std natives, skate-vm (compute constants) ──► Loaded ──► Run
```

- **In:** a `skate_semantics::Project`, or a `Compiled` read from a
  `.sk8r`, plus a `NativeTable`, `Limits`, profile `Parameters`.
- **Out:** `Loaded` (shared, `Send + Sync`, asserted), or `Compiled`,
  or a `LoadError` (`Diagnostics`, `Compiler`, `Trap`, `Refused`,
  `MissingNatives`, `Io`, …).
- **Depends on:** `skate-syntax` (re-parses to report syntax errors),
  `skate-semantics` (checking), `skate-compile` (bytecode),
  `skate-bytecode` (verify, `FORMAT`), `skate-vm` (running), `skate-std`
  (natives and their settings), `skate-config` (profiles, parameters,
  build size), `skate-diagnostics`. External: `postcard` and `zstd` for
  the `.sk8r` (this crate uses zstd directly, not through
  `skate-compression`, so that a build of Skate can still leave that std
  file out).
- **Called by:**
  - `skate-serve` (`compile_to_run`, `load_compiled`, `Loaded`,
    `validate`) — `skate serve`;
  - `skate-test` (`load_in`, `testing::run_tests`) — `skate test`;
  - `skate-run` (`compile_script`, `compile_file`,
    `load_compiled_logging`, `script`) — `skate run`;
  - `skate-build` (`analyze`, `compile`) — `skate build`;
  - `skate-check` (`Compiled`, `validate`, `inspect`) — `skate check
    app.sk8r`;
  - `skate-conformance`, the `html_render` and `xml_render` fuzz
    targets, and `skate-explain`'s tests.

## Important pieces

1. **`src/lib.rs`** — read top to bottom:
   - `Loaded`, `LoadError`, `Tests` (`Include` for `skate test`,
     `LeaveOut` for a server and a `.sk8r`);
   - `load` — the convenience used by tools and tests: the
     `development` profile, `Limits::checked`, and every `skate_std`
     setting the profile implies;
   - `load_with`, `load_in`, `load_with_options` — the same with
     explicit natives, limits, parameters, and directory;
   - the `development_*` helpers that read the development profile;
   - `compile`, `compile_to_run`, `compile_analysed`,
     `compile_script`, `compile_file` — the ways to get a `Compiled`;
   - `analyze` — check only what the roots reach (`Program::roots`,
     `Program::reachable_from`);
   - `validate`, `load_compiled`, `load_compiled_logging` — from a
     `Compiled` to a `Loaded`;
   - `diagnose` — renders a trap that carries diagnostics (from a check
     written in Skate that refused the program) as the checker's are
     rendered;
   - `Loaded::run`, `Loaded::function`, `Loaded::entry_function`, and
     `Run` with its `call` and `on_*` entry points. `Run::call` catches
     a Rust panic as an `Internal` trap; dropping a `Run` ends it
     (`skate_std::end_run`), releasing its locks and connections.
2. **`src/compiled.rs`** — `Compiled` and the `.sk8r` format: `SK8R`,
   the bytecode `FORMAT` fingerprint, the Skate version, the maximum
   unpacked size, then the program in postcard, packed with zstd.
   `to_bytes` and `from_bytes` write and read it. When `from_bytes`
   refuses a file, `ReadError` says which version wrote it.
3. **`src/script.rs`** — reads a command line as `main`'s parameters:
   `describe`, `read`, `decode`, `usage`, `help`, `complete`.
4. **`src/testing.rs`** — `run_tests`: each `*.test.sk8` file's top
   level in a run of its own, each `test` call in its own run.
5. **`src/inspect.rs`** — `inspect`: describes a built program and what
   it may do, as text and JSON.
6. **`src/shared.rs`** — `SharedMemory`: the frozen constants' size per
   worker, checked against `[limits] shared` before serving.
7. **`src/json.rs`** — a trap as the JSON `skate test --format=json`
   and development error responses share.

`examples/run.rs` loads a project and prints `main`'s result:
`cargo run -p skate-program --example run -- path/to/project`.

## Change recipes

### Add something a `.sk8r` must carry

Add the field to `Compiled` (or `CompiledConfig`, `CompiledScript`, …)
in `src/compiled.rs` and fill it in `compiled_from`. Editing
`compiled.rs` changes `skate_bytecode::FORMAT` (it's one of the files
that `skate-bytecode`'s `build.rs` hashes), so Skate refuses older files
automatically. Extend `a_compiled_program_carries_its_settings` in
`tests/programs.rs`, and report it in `src/inspect.rs` if the person who
deploys the program should see it.

### Add a server entry point

Add an `on_*` method to `Run` beside `on_timer`/`on_event`, and use
`guarded`, so that a panic becomes a trap. Call it from `skate-serve`
(`src/main.rs` calls the existing ones). For behaviour that the corpus can't
show, test it here with `@skate.test`'s client, as `tests/timers.rs` and
`tests/websocket.rs` do.

### Add a profile setting the runtime obeys

Read it from `skate-config`'s profile in `load` (for tools and tests)
and in the server's own loading path, and pass it to `skate-std` as
`set_destinations` and `set_files` do. Make the same change in
`skate_conformance`'s `run_on_a_worker`, which sets up the same state
for the corpus. Document the key under `docs/<minor>/tools/skate-toml/`.

### Add a load-time refusal

If a check can run only while the program loads (a route table's
conflicts), it refuses with diagnostics through `@skate.diagnostics`'s
`refuse`; `load_stopped` and `diagnose` render them with the source.
Cover it with a feature case whose header is `// expect: refused E0xxx`
(its `refusal.snap` is written beside it), and see `tests/refusals.rs`.

## Testing it

```sh
cargo nextest run -p skate-program
cargo nextest run -p skate-program --test programs
```

- **`tests/programs.rs`** is the harness for **`corpus/vm/`**:
  - `programs_produce_their_results` — each `ok/<case>/` runs `main`,
    and the result must render exactly as the hand-written `expect.txt`,
    both from source and from a `.sk8r` round trip. The test also checks
    that the bytecode and the IR reach the same functions;
  - `errors_stop_loads_and_runs` — each `err/<case>/`'s error is
    snapshotted (`tests/snapshots/programs__errors_stop_loads_and_runs@…`);
  - `limits_stop_loads_and_runs` — each `limits/<case>/` under small
    limits, snapshotted;
  - the `.sk8r` format: wrong fingerprint, unpacked, damaged, over its
    recorded size, missing natives, embedded files, carried settings.
- **One target per runtime concern**, each with a header that says why
  it can't be a corpus case: `application.rs`, `channels.rs`,
  `client.rs` (an HTTP client against a local server, including TLS),
  `command.rs`, `connection_groups.rs`, `event_stream.rs`,
  `file_races.rs`, `files.rs`, `handles.rs`, `native_memory.rs` (counts
  allocations with `peak_alloc`), `natives.rs` (every std `native` has a
  Rust body and a capability classification), `redis.rs`, `refusals.rs`,
  `route_readings.rs`, `shared_bytes.rs`, `shared_constants.rs`,
  `shared_memory.rs`, `timers.rs`, `traces.rs`, `websocket.rs`. Several
  load cases from `corpus/features/` directly.
- **Unit tests** in `src/compiled.rs` and `src/shared.rs`.
- **Benchmarks:** `benches/vm.rs` (divan) runs the small programs in
  `benches/programs/`; `make bench-vm`. `make test` doesn't run them,
  because as tests they would only load their programs. But
  `tests/programs.rs`'s `the_routing_benchmark_answers_hits_and_misses`
  checks the routing one gives the right answers.
- `make bless` rewrites snapshots; `git diff` is the review.

## Invariants and gotchas

- **`load` changes `skate-std`'s state.** It calls
  `skate_std::set_destinations`, `set_files`, `set_commands`,
  `set_profile`, and others with `thread: true`, so the settings apply
  to the calling thread. A runner that loads several projects must load
  each on its own thread, as the corpus harnesses do.
- **Only what the roots reach is checked and compiled** (`analyze`). If
  nothing imports a file, the file can have errors and the program still
  loads. `skate check` reports those errors.
- **`Loaded` must stay `Send + Sync`** (a `const` assertion near its
  definition). Everything it holds is frozen; never put a `Value` in
  it.
- **The load is a run.** When the load ends, the locks and connections
  that the top level took are released (`skate_std::end_run`). The
  handles that constants hold are kept (`skate_std::keep`).
- **`compiled.rs` is part of the bytecode fingerprint**, so any edit to
  it, even a comment, makes every existing `.sk8r` unreadable.
- **A `.sk8r` has a size limit** (`from_bytes`' `allowed`, from
  `[project] buildSize`), checked before unpacking. A file that claims a
  larger size is refused as damaged.
- **Deep native callbacks need a big stack.** The corpus harnesses run
  each program on a thread with a 16 MiB stack, because a native that
  calls back into Skate nests the interpreter loop.

## See also

- [`../README.md`](../README.md) — the crates overview.
- [`../skate-semantics/README.md`](../skate-semantics/README.md),
  [`../skate-compile/README.md`](../skate-compile/README.md),
  [`../skate-bytecode/README.md`](../skate-bytecode/README.md),
  [`../skate-vm/README.md`](../skate-vm/README.md),
  [`../skate-conformance/README.md`](../skate-conformance/README.md).
- User-facing docs: `skate build` (`docs/<minor>/tools/build.md`),
  `skate serve` (`docs/<minor>/tools/serve.md`),
  `skate test` (`docs/<minor>/tools/test.md`),
  `skate run` (`docs/<minor>/tools/run.md`),
  profiles (`docs/<minor>/tools/profiles.md`),
  [`[limits]`](../../docs/<minor>/tools/skate-toml/limits.md).
