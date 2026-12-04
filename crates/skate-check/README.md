# skate-check

The `skate check` program: validates, lints and lays out `.sk8` files,
and with `--write` fixes and formats them. Given a `.sk8r`, checks it
as `skate serve` would before running it.

## What it's for

`skate check` is the one command for "is this code right?". It runs
four stages, each of whose work lives in its own crate; this crate only
adapts them to a run and reports:

| stage | asks | from | runs |
|---|---|---|---|
| validate | is this valid Skate? (syntax, names, types, `skate.toml`) | `skate-syntax`, `skate-semantics`, `skate-config` | always |
| lint | is it good Skate? (warnings, notices) | [`skate-lint`](../skate-lint/README.md) | unless `--no-lint`; needs a project with no errors |
| fix | apply the safe fixes | [`skate-fix`](../skate-fix/README.md) | only with `--write`, unless `--no-fix` |
| format | the one layout (F0001) | [`skate-format`](../skate-format/README.md) | unless `--no-format`; writes only with `--write` |

It also has two side jobs: checking a built `.sk8r` (`check_compiled`),
and `--translations`, a report of a project's message catalogues for
translators (`src/translations.rs`).

It is **not** responsible for:

- any rule about the language: a new error belongs in the stage crate
  that finds it, not here;
- running code: what top-level values compute is checked when a
  program loads (`skate serve`, `skate test`, `skate run`), not here;
- building a `.sk8r` or printing a listing: that's `skate build`
  (`--emit` here is a hidden flag that refuses with that fix);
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
  - `skate-program`, `skate-std`: unpacking, validating and inspecting
    a `.sk8r`.
- **Called by:** people as `skate check`, through the
  [`skate`](../skate/README.md) dispatcher; the
  `.githooks/pre-commit` hook, which runs `target/debug/skate-check
  --quiet --no-lint` on each staged `.sk8` file (corpora of broken
  files excepted); and other crates' tests that run the binary
  (`skate-init`'s `every_starter.rs`, `skate-build`'s, `skate-serve`'s,
  `skate-run`'s and `skate-test`'s CLI tests). No crate links to it.

## Important pieces

Read in this order:

1. **`src/main.rs`**: the run.
   - `Args`: the paths and every flag; its doc comment is the help
     text.
   - `run`: splits `.sk8r` paths from source paths (and, under
     `--translations`, words naming nothing on disk as `addMessages`
     prefixes); refuses "nothing to check" as a failure; under
     `--write` runs up to `MAX_ROUNDS` rounds of validate → lint → fix,
     then format, then `Sources::save`; then validates, lints and
     checks the layout of what's there, and that is the report.
   - `check_compiled`: a `.sk8r` read with
     `skate_program::Compiled::from_bytes` (up to
     `skate_config::LARGEST_BUILD_SIZE`), validated with
     `skate_program::validate`, its built-in `skate.toml` re-read, and
     described with `skate_program::inspect::inspect`.
   - `report`: JSON or human output, the "fixed …, formatted …: wrote
     …" line, the note when a fix moved the project to this Skate, and
     the summary (with why names or lints weren't checked).
2. **`src/stage/mod.rs`**: the comment explains the stage design: each
   stage takes what it needs as an argument, so lint and fix can't
   run before validate, and taking a stage out means deleting its calls
   in `main.rs`.
3. **`src/sources.rs`**: `Sources`, the files a run reads and writes:
   each requested file's text by canonical path, the project's
   `skate.toml` as `ConfigFile`, and the originals to know what
   changed. `Sources::project` decides what kind of run this is,
   returning a `Found`: a `Project`, `Refused` (a version this Skate
   doesn't run, so only settings are checked), `Unreadable` (a path
   dependency can't be read) or `None` (no `skate.toml`: syntax only).
   `Sources::overlays` hands the in-memory texts to
   `Program::load_with_overlays`, so a `--write` round sees its own
   edits.
4. **`src/stage/validate.rs`**: `run` and `Validated`. `in_project`
   loads and analyses the whole project, keeps diagnostics for the
   requested files (and the catalogues they read, and errors in path
   dependencies and the standard library), checks doc-comment
   examples once the code is valid, then the project's settings
   against its code. `refused` and `syntax_only` are the other two
   kinds of run.
5. **`src/stage/lint.rs`**, **`src/stage/fix.rs`**,
   **`src/stage/format.rs`**: thin adapters over `skate_lint::lint`,
   `skate_fix::apply` and `skate_format::unformatted`/`format`.
6. **`src/translations.rs`**: `View` (`missing` or `all`), `Options`,
   `build` and `Report` (human text and JSON) for `--translations`.

## Change recipes

**Add a check of the project's settings against its code** (a new
`[section]` whose entries the code must match). Write the check in
`skate-semantics` (beside `destinations` or `file_grants`), returning
diagnostics against the `skate.toml` file id; call it in
`in_project` in `src/stage/validate.rs` with the other settings checks.
Add hand-written cases to `tests/check.rs` using `write_project`, a
page for each new code (see
[`skate-diagnostics`](../skate-diagnostics/README.md)), the setting's
description in `docs/0.4/tools/skate-toml/`, and a `CHANGELOG.md`
line.

**Add a flag.** Add it to `Args` with a doc comment (the help text),
handle it in `run`, test it in `tests/check.rs` (or the stage's own
test file), and describe it in `docs/0.4/tools/check.md`. A flag every
command should take belongs in `skate-cli`'s `CommonArgs` instead.

**Add a stage.** Put its work in its own crate, add an adapter in
`src/stage/` that takes what it needs from earlier stages as
arguments, call it from `run`, give it a `--no-…` flag if it can be
skipped, and a test file `tests/<stage>.rs`. Update the first point of
`docs/0.4/tools/check.md`.

**Report something new about a `.sk8r`.** The report is
`skate_program::inspect`'s; change it there, then the human and JSON
expectations in `tests/check.rs`
(`a_compiled_file_reports_what_it_may_open_and_reach`,
`a_compiled_file_is_described_as_json`) and the list in
`docs/0.4/tools/build.md`, which `check.md` points to.

## Testing it

All tests run the real binary (`CARGO_BIN_EXE_skate-check`) on the
shared corpus or on temporary projects:

| target | covers | corpus |
|---|---|---|
| `tests/check.rs` | validate, output, exit codes, paths, JSON, `.sk8r`, settings checks, version moves, the docs site and bench apps | `corpus/ok`, `corpus/err`, `corpus/semantic/ok`, `corpus/semantic/err` |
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
drives, not this binary. `make bench-checker` times `skate check` on a
generated project (`bench/checker.py`).

## Invariants and gotchas

- **Nothing checked is a failure, not a pass.** A path with no `.sk8`
  under it is an error ("no `.sk8` files to check"), because "checked 0
  files: no problems found" was a false negative.
- **Every path must belong to one project** (`find_config` in
  `src/sources.rs`); a run checks one project. The pre-commit hook
  calls it once per file for that reason.
- **The whole project is analysed even when one file is named**, and
  only that file's diagnostics are reported: names are checked across
  files.
- **`--write` changes nothing on disk until the end.** Rounds of fixes
  and the formatting happen in `Sources` in memory; `save` writes only
  files whose text changed, `skate.toml` included.
- **Moving the project to this Skate (E0717) is a fix** applied by
  `--write`, but reported on its own line rather than counted, with
  the version's changes from `skate_config::changes`: code that still
  checks may behave differently.
- **A project this Skate can't run isn't read**, only its settings
  (`Found::Refused`): the code may use what this Skate doesn't
  understand.
- **Errors in path dependencies and the standard library are reported
  too**, though no requested file holds them, so a clean check never
  precedes a refusal from the server.
- **JSON is always one document on stdout**, even for a `.sk8r` that
  couldn't be read (empty diagnostics, no `program`), with the error on
  stderr.
- **A `.sk8r` check reports structure only**: the human line says
  "types aren't checked yet".
- **A broken `skate-check` blocks commits** of `.sk8` files, since the
  pre-commit hook builds and runs it.

## See also

- [`../README.md`](../README.md): the map of every crate.
- Its stages: [`../skate-lint/README.md`](../skate-lint/README.md),
  [`../skate-fix/README.md`](../skate-fix/README.md),
  [`../skate-format/README.md`](../skate-format/README.md).
- [`../skate-cli/README.md`](../skate-cli/README.md) and
  [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  output and the diagnostic type.
- [`../skate-lsp/README.md`](../skate-lsp/README.md): the same checks in
  the editor.
- [`docs/0.4/tools/check.md`](../../docs/0.4/tools/check.md): the
  user-facing description, including `.sk8r` and `--translations`.
- [`docs/0.4/tools/skate-toml.md`](../../docs/0.4/tools/skate-toml.md):
  which project a file belongs to.
- [`docs/0.4/guides/check-translations.md`](../../docs/0.4/guides/check-translations.md):
  the translations report in use.
