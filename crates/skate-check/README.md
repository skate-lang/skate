# skate-check

The `skate check` program. It validates and lints `.sk8` files and
checks their formatting. With `--write`, it also fixes and formats them. If
you give it a `.sk8r`, it checks the file as `skate serve` does before
it runs one.

## What it's for

`skate check` is the one command that says whether code is correct. It
runs four stages. The work of each stage is in its own crate, and this
crate only runs them and reports the results:

| stage | asks | from | runs |
|---|---|---|---|
| validate | is this valid Skate? (syntax, names, types, `skate.toml`) | `skate-syntax`, `skate-semantics`, `skate-config` | always |
| lint | is it good Skate? (warnings, notices) | [`skate-lint`](../skate-lint/README.md) | unless `--no-lint`; needs a project with no errors |
| fix | apply the safe fixes | [`skate-fix`](../skate-fix/README.md) | only with `--write`, unless `--no-fix` |
| format | the one format (F0001) | [`skate-format`](../skate-format/README.md) | unless `--no-format`; writes only with `--write` |

It also has two side jobs: checking a built `.sk8r` (`check_compiled`),
and `--translations`, a report of a project's message files for
translators (`src/translations.rs`).

It is **not** responsible for:

- any rule about the language: a new error belongs in the stage crate
  that finds it, not here;
- running code: the values of top-level constants are checked when a
  program loads (`skate serve`, `skate test`, `skate run`), not here;
- building a `.sk8r` or printing a listing: that's `skate build`
  (`--emit` here is a hidden flag that refuses and names `skate build`);
- the editor's checks, which `skate-lsp` runs on its own, from the
  same crates.

## Place in the system

`skate check` drives the first two stages of the pipeline (parse with
`skate-syntax`, check and lower with `skate-semantics`) and stops
before bytecode, except for a `.sk8r`, which it reads through
`skate-program` and verifies against `skate-std`'s natives.

In: paths (files, folders, a `skate.toml`, or `.sk8r` files). Out:
diagnostics on stderr (or one JSON document on stdout), a summary line,
rewritten files under `--write`, and the exit status: 1 on any error or
warning, 0 otherwise (notices never fail).

- **Depends on:**
  - `skate-cli`: `CommonArgs`, `Output`, `report`, `exit`, and
    `sk8_files` (which files the paths name);
  - `skate-diagnostics`: the diagnostic type and the JSON documents
    with `program` and `translations` objects;
  - `skate-syntax`, `skate-semantics`: parsing, `Project`, `Program`,
    `analyze`, and the project checks run by validate
    (`examples::check`, `parameters::check`, `capabilities::check`,
    `destinations::check`, `commands::check`, `file_grants::check`,
    `scripts::check_declared`);
  - `skate-config`: reading `skate.toml`, `REFUSALS`, version moves
    (`changes`), the source folder check;
  - `skate-lock`: reading path dependencies before the code;
  - `skate-lint`, `skate-fix`, `skate-format`: the stages;
  - `skate-mf2`: message files, for `--translations`;
  - `skate-program`, `skate-std`: unpacking, validating, and inspecting
    a `.sk8r`.
- **Called by:** people as `skate check`, through the
  [`skate`](../skate/README.md) dispatcher; the `.githooks/pre-commit`
  hook, which runs `target/debug/skate-check --quiet --no-lint` on each
  staged `.sk8` file (except the corpora of files with errors); and
  other crates' tests that run the binary (`skate-init`'s
  `every_starter.rs`, and the CLI tests of `skate-build`, `skate-serve`,
  `skate-run`, and `skate-test`). No crate links to it.

## Important pieces

Read in this order:

1. **`src/main.rs`**: the run.
   - `Args`: the paths and every flag. Its doc comment is the help text.
   - `run`: separates `.sk8r` paths from source paths. Under
     `--translations`, it takes a word that names nothing on disk as an
     `addMessages` prefix. If there's nothing to check, it fails. Under
     `--write`, it runs up to `MAX_ROUNDS` rounds of validate → lint →
     fix, then format, then `Sources::save`. Last, it validates, lints,
     and checks the formatting of the result, and reports that.
   - `check_compiled`: a `.sk8r` read with
     `skate_program::Compiled::from_bytes` (up to
     `skate_config::LARGEST_BUILD_SIZE`), validated with
     `skate_program::validate`, its built-in `skate.toml` re-read, and
     described with `skate_program::inspect::inspect`.
   - `report`: JSON or human output, the "fixed …, formatted …: wrote
     …" line, the note when a fix moved the project to this Skate, and
     the summary (with why names or lints weren't checked).
2. **`src/stage/mod.rs`**: the comment explains the stage design. Each
   stage takes what it needs as an argument, so lint and fix can't run
   before validate. To remove a stage, delete its calls in `main.rs`.
3. **`src/sources.rs`**: `Sources`, the files that a run reads and
   writes. It holds each requested file's text by canonical path, the
   project's `skate.toml` as `ConfigFile`, and the original texts, to
   know what changed. `Sources::project` decides what kind of run this
   is, and returns a `Found`: a `Project`, `Refused` (a version this
   Skate doesn't run, so only settings are checked), `Unreadable` (a
   path dependency can't be read), or `None` (no `skate.toml`: syntax
   only). `Sources::overlays` hands the in-memory texts to
   `Program::load_with_overlays`, so a `--write` round sees its own
   edits.
4. **`src/stage/validate.rs`**: `run` and `Validated`. `in_project`
   loads and analyses the whole project. It keeps the diagnostics for
   the requested files and the message files they read, and the errors in
   path dependencies and the standard library. When the code is valid,
   it checks the examples in doc comments, then checks the project's
   settings against its code. `refused` and `syntax_only` handle the
   other two kinds of run.
5. **`src/stage/lint.rs`**, **`src/stage/fix.rs`**,
   **`src/stage/format.rs`**: thin adapters over `skate_lint::lint`,
   `skate_fix::apply`, and `skate_format::unformatted`/`format`.
6. **`src/translations.rs`**: `View` (`missing` or `all`), `Options`,
   `build`, and `Report` (human text and JSON), for `--translations`.

## Change recipes

**Add a check of the project's settings against its code** (a new
`[section]` whose entries the code must match). Write the check in
`skate-semantics` (beside `destinations` or `file_grants`), returning
diagnostics against the `skate.toml` file id; call it in
`in_project` in `src/stage/validate.rs` with the other settings checks.
Add hand-written cases to `tests/check.rs` using `write_project`, a
page for each new code (see
[`skate-diagnostics`](../skate-diagnostics/README.md)), the setting's
description in `docs/<minor>/tools/skate-toml/`, and a `CHANGELOG.md`
line.

**Add a flag.** Add it to `Args` with a doc comment (the help text),
handle it in `run`, test it in `tests/check.rs` (or the stage's own test
file), and describe it in `docs/<minor>/tools/check.md`. If every command
should take the flag, put it in `skate-cli`'s `CommonArgs` instead.

**Add a stage.** Put its work in its own crate, add an adapter in
`src/stage/` that takes what it needs from earlier stages as
arguments, call it from `run`, give it a `--no-…` flag if it can be
skipped, and a test file `tests/<stage>.rs`. Update the first point of
`docs/<minor>/tools/check.md`.

**Report something new about a `.sk8r`.** The report is
`skate_program::inspect`'s; change it there, then the human and JSON
expectations in `tests/check.rs`
(`a_compiled_file_reports_what_it_may_open_and_reach`,
`a_compiled_file_is_described_as_json`) and the list in
`docs/<minor>/tools/build.md`, which `check.md` points to.

## Testing it

All tests run the real binary (`CARGO_BIN_EXE_skate-check`) on the
shared corpus or on temporary projects:

| target | covers | corpus |
|---|---|---|
| `tests/check.rs` | validate, output, exit codes, paths, JSON, `.sk8r`, settings checks, version moves, the docs site, and bench apps | `corpus/ok`, `corpus/err`, `corpus/semantic/ok`, `corpus/semantic/err` |
| `tests/lint.rs` | the lint stage | `corpus/lint/*` (snapshots) |
| `tests/fix.rs` | `--write --no-format`, each fix written by hand | temporary files |
| `tests/format.rs` | F0001 and `--write` formatting | `corpus/ok` |
| `tests/translations.rs` | `--translations`, every report written by hand | `corpus/lint/translations`, `corpus/features/translated_messages` |
| `tests/packages.rs` | dependencies from `skate.lock` and the package cache | temporary |
| `tests/paths.rs` | path dependencies read in place | temporary (one snapshot) |

Snapshots are in `tests/snapshots/`: `lint__reports_each_lint@*.snap`
(one per `corpus/lint` project) and
`paths__a_name_that_isn_t_the_library_s_is_refused.snap`. `make bless`
rewrites them; read the diff. There are also unit tests in
`src/stage/validate.rs` (standard-library errors reported as Skate's)
and `src/translations.rs` (`--match` patterns).

```sh
cargo nextest run -p skate-check
cargo nextest run -p skate-check --test lint
```

None of its tests is in `.config/nextest.toml`'s run-alone list. The
`check` fuzz target (`make fuzz FUZZ=check`) exercises the analysis it
drives, not this binary. `make bench-checker` measures the time that
`skate check` takes on a generated project (`bench/checker.py`).

## Invariants and gotchas

- **Nothing checked is a failure, not a pass.** A path with no `.sk8`
  file under it is an error ("no `.sk8` files to check"). An earlier
  version said "checked 0 files: no problems found", which hid the
  mistake.
- **Every path must belong to one project** (`find_config` in
  `src/sources.rs`), because a run checks one project. For that reason,
  the pre-commit hook runs the program once per file.
- **The whole project is analysed even when you name one file**, because
  names are checked across files. Only that file's diagnostics are
  reported.
- **`--write` changes nothing on disk until the end.** The rounds of
  fixes and the formatting happen in memory, in `Sources`. `save` writes
  only the files whose text changed, `skate.toml` included.
- **Moving the project to this Skate (E0717) is a fix** that `--write`
  applies. It isn't counted with the other fixes: it's reported on its
  own line, with the version's changes from `skate_config::changes`,
  because code that still checks may behave differently.
- **The code of a project this Skate can't run isn't read**, only its
  settings (`Found::Refused`). The code may use features that this Skate
  doesn't understand.
- **Errors in path dependencies and the standard library are reported
  too**, though they aren't in a requested file. Otherwise a check could
  pass and the server could still refuse the project.
- **JSON is always one document on stdout**, even for a `.sk8r` that
  couldn't be read (empty diagnostics, no `program`), with the error on
  stderr.
- **A `.sk8r` check reports structure only**: the human line says
  "types aren't checked yet".
- **A broken `skate-check` blocks commits** of `.sk8` files, because the
  pre-commit hook builds and runs it.

## See also

- [`../README.md`](../README.md): what every crate is for.
- Its stages: [`../skate-lint/README.md`](../skate-lint/README.md),
  [`../skate-fix/README.md`](../skate-fix/README.md),
  [`../skate-format/README.md`](../skate-format/README.md).
- [`../skate-cli/README.md`](../skate-cli/README.md) and
  [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  output and the diagnostic type.
- [`../skate-lsp/README.md`](../skate-lsp/README.md): the same checks in
  the editor.
- `docs/<minor>/tools/check.md`: the
  user-facing description, including `.sk8r` and `--translations`.
- `docs/<minor>/tools/skate-toml.md`:
  which project a file belongs to.
- `docs/<minor>/guides/check-translations.md`:
  the translations report in use.
