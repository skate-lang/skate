# skate-build

The `skate build` program: compiles a project to a bytecode file
(`.sk8r`), or writes its bytecode listing or intermediate form as text.

## What it's for

`skate build` turns a project into one of three forms:

| `--emit`       | Extension          | What it is                                                   |
|----------------|--------------------|--------------------------------------------------------------|
| `bytecode`     | `.sk8r`            | The whole program plus the `skate.toml` it was built with, which `skate serve app.sk8r` and `skate run app.sk8r <name>` run without the source. The default. |
| `listing`      | `.sk8listing`      | The bytecode as text, one instruction per line.              |
| `intermediate` | `.sk8intermediate` | The typed IR the checker hands the compiler.                 |

Each is written beside `skate.toml`, named after the project's folder,
unless `-o` names another path; `-o -` writes to standard output (refused
for bytecode on a terminal). `--only index.respond` narrows a text form
to one function and the functions written inside it.

Building goes **forward** through the pipeline (source → intermediate →
bytecode) or **sideways** between bytecode's two forms (a `.sk8r` to its
listing), **never back**: what a later stage drops can't be recovered.
A `.sk8`, a listing or an intermediate file as input is refused with the
command to run instead.

It is **not** responsible for compiling: every stage is
[`skate-program`](../skate-program/README.md)'s (`compile`, `analyze`,
`Compiled::to_bytes`/`from_bytes`), over
[`skate-semantics`](../skate-semantics/README.md) and
[`skate-compile`](../skate-compile/README.md). The listing format is
[`skate-bytecode`](../skate-bytecode/README.md)'s and the intermediate
form's pretty-printer is `skate-semantics`' `ir::pretty_where`.

## Place in the system

- **In:** a project (its folder or `skate.toml`, default `.`) or a
  `.sk8r`; `--emit`, `-o`, `--only`.
- **Out:** one file, or bytes on standard output; diagnostics on error.
- **Depends on:**
  - `skate-bytecode`: `disassemble_where` and `reachable` for the listing.
  - `skate-cli`: common flags, `Output`, exit codes, reporting
    diagnostics, refusing a bare word.
  - `skate-config`: reading `skate.toml` first, `build_size`,
    `LARGEST_BUILD_SIZE`.
  - `skate-diagnostics`: reporting.
  - `skate-program`: compiling, analysing, reading and writing `.sk8r`.
  - `skate-semantics`: `Project::from_config`, `reach::reachable`, the
    IR printer.
- **Called by:** the `skate` dispatcher, as `skate build …`. No crate
  depends on it; `skate-init`'s `tests/every_starter.rs` runs the binary.
  `skate serve` and `skate run` read what it writes.

### `skate.toml` and the `.sk8r`

`from_source` reads `skate.toml` *before* compiling: a built program
carries its settings and runs under them, so a broken setting stops the
build rather than the server. A project for another Skate version is
left to compile, which refuses it with a line saying which to install. A
library (a project with `[package]`) has no `app` to serve and isn't
built to bytecode, though its text forms are. The `.sk8r` is capped at
`[project] buildSize` (`DEFAULT_BUILD_SIZE`, 256MB, by default); reading
one accepts up to `LARGEST_BUILD_SIZE`.

## Important pieces

Everything is in `src/main.rs`:

1. `Args` and `Emit`: the command line. `emit` reads `--emit`,
   correcting the names people reach for (`ir`, `asm`, `native`).
2. `run`: dispatches on the input's extension, then calls `write`.
3. `from_source`: reads the settings, refuses a library's bytecode,
   loads the `Project`, and builds the form asked for. For bytecode it
   refuses a program with no `app` (one would be refused where it's
   deployed). Text forms show only what the program can reach, unless
   `--only` names a function.
4. `from_bytecode`: a `.sk8r` to its listing, and nothing else.
5. `listing`, `is_named`, `found`: the header and body of a listing, and
   `--only` matching (`index.main#1` for a lambda, `index.decode<User>`
   for an instance), with suggestions when nothing matches.
6. `beside_project` and `write`: the default path and the `wrote …` line
   with the next commands.

## Change recipes

**Add an `--emit` form.** Add an `Emit` variant with its `extension`,
accept its name in `emit`, build it in `from_source` (and decide in
`from_bytecode` whether it can be made sideways from bytecode). Add a
case to `tests/cli.rs`'s `every_form_writes_a_file` and
`text_forms_show_what_the_program_can_reach`, document it in
`docs/<minor>/tools/build.md`, and add a `CHANGELOG.md` line.

**Change what a `.sk8r` holds.** That's `skate-program`'s `Compiled`
(`src/compiled.rs`) and its `to_bytes`/`from_bytes`. Check here that
`a_compiled_file_lists_as_its_source_does` still holds, and in
`skate-serve`'s `serves_a_compiled_file_without_the_source_or_its_settings`
that it still serves.

**Add a refusal.** Return `Stop::Usage` (exit 2) for a wrong command
line, `Stop::Failed` (exit 1) for a build that can't be made, or report
diagnostics and return `Stop::Reported`. Every message names what to run
instead. Add a case to `tests/cli.rs`.

## Testing it

- `tests/cli.rs`: the binary against copies of `corpus/semantic/ok/app`
  and projects made in temporary folders: where each form is written, the
  level rule (`bytecode_does_not_build_backwards`), `--only`, a library
  refused, settings errors stopping the build, build size, tests left out
  of the build, a later Skate refused.
- `tests/packages.rs`: a built program records its packages with the
  lock's hash and capabilities, embeds from a package's own folder, and
  holds only the package files the project reaches. It writes a lock and
  a cache by hand (`skate-lock` is a dev-dependency).
- That a `.sk8r` runs the same as its source is `skate-program`'s
  `programs_produce_their_results`.
- `cargo nextest run -p skate-build`. No unit tests, snapshots, fuzz
  targets or benches.

## Invariants and gotchas

- **Never build backwards.** Bytecode has lost the types the
  intermediate form needs; the refusal says to build from the project.
- **Settings are checked before code**, so a `.sk8r` never carries a
  `skate.toml` with errors.
- **A `.sk8r` must hold the whole program**, which is why `--only` is
  refused with bytecode.
- **Test files aren't built.** `skate_program::compile` leaves them out,
  and `tests_are_not_built` pins it.
- **Bytes on a terminal are refused**: `-o -` with bytecode needs a
  redirect.

## See also

- [`skate-program`](../skate-program/README.md),
  [`skate-bytecode`](../skate-bytecode/README.md),
  [`skate-semantics`](../skate-semantics/README.md),
  [`skate-serve`](../skate-serve/README.md),
  [`skate-run`](../skate-run/README.md),
  [`skate-config`](../skate-config/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/build.md`, `docs/<minor>/learn/how-skate-code-runs.md`.
