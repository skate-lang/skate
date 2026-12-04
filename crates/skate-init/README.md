# skate-init

The `skate init` program: starts a project, a web app or a library, from
a starter that runs as it is.

## What it's for

`skate init <directory> [--kind web|library] [--name @scope.name]`
writes a project that `skate check` and `skate test` pass as it is, and
for a web app one that `skate serve` serves: `skate.toml`, a README, a
`.gitignore`, the code in `src/` with its tests, and for a web app a
stylesheet in `assets/`. It never replaces a file, asks nothing, and runs
no other program. A `README.md` or `.gitignore` already there is left as
it is and reported (with the `.gitignore` lines it lacks).

It is **not** responsible for: checking, testing, building or serving
the result (those are the other commands, which its tests run); reading
`skate.toml` beyond finding an enclosing project
([`skate-config`](../skate-config/README.md)); or adding dependencies
(`skate package add`, [`skate-package`](../skate-package/README.md)).

## Place in the system

- **In:** a directory (relative to the current one; `.` is this one), a
  kind, and a library's name.
- **Out:** the starter's files, with two placeholders filled in; a short
  report saying what was written, what was left, and what to run next
  (or a JSON report with `--format json`); or one diagnostic refusing,
  with nothing written.
- **Depends on:** `skate-cli` (common flags, `Output`, exit codes,
  reporting the refusal), `skate-config` (`find_claiming_config` to tell
  whether the new directory is inside another project, `FILE_NAME`,
  `is_package_name`), `skate-diagnostics` (the refusal and its JSON).
- **Called by:** the `skate` dispatcher, as `skate init …`.
  `skate-explain`'s catalogue test (a dev-dependency) calls `plan` to run
  the shell examples of `skate init`'s own diagnostic codes.

## Important pieces

1. **`starters/`**: two real projects, `starters/web/` and
   `starters/library/`. Read them first: they *are* the output. Two
   placeholders are filled in: `{directory}` (`DIRECTORY_PLACEHOLDER`,
   the README's title, replaced once) and `@scope.name`
   (`NAME_PLACEHOLDER`, the library's name, which the library starter
   spells literally so it's a valid project as it stands in the
   repository).
2. **`src/lib.rs`**:
   - `WEB` and `LIBRARY`: each starter's files, embedded with
     `include_str!`, in the order they're written and reported.
   - `Kind` (`Web`, `Library(name)`) and `files(kind, directory_name)`,
     the files with names filled in.
   - `plan(request)`: every check, reading and never writing. It refuses
     a directory that's already a project (E0730), files it would write
     that are already there (E0731), a path that's a file rather than a
     directory (E0733), a bad library name (E0734, with
     `suggested_name`), and another project's source folder (E0777, as
     `skate_config::check_source_folder` would). Inside another
     project's source folder it succeeds with `Plan::separate`, a note
     that the new project isn't part of that one.
   - `write(plan)`: creates the directory and missing parents, writes
     each file with `create_new`, and on failure removes what this run
     created (`WriteError::undone` says whether that worked).
   - `command` and `shell_word`: the next command to run, quoted only
     where a shell would split it.
3. **`src/main.rs`**: the command line (`Args`), `usage` (the directory
   is required, with a message of its own), and `report`, the human and
   JSON output.

## Change recipes

**Change what a starter contains.** Edit the file under `starters/`.
For a new file, add it there *and* to the `WEB` or `LIBRARY` array in
`src/lib.rs` (the array's length changes too), and to `WEB_FILES` or
`LIBRARY_FILES` in `src/tests.rs`. Then:

- run `cargo nextest run -p skate-init --test every_starter` (after
  building the other programs; see below), which proves the starter still
  checks clean, passes its tests, builds and serves;
- update `docs/<minor>/tools/init.md`;
- add a `CHANGELOG.md` line.

**Add a refusal.** Make the check in `plan` (never in `write`), return a
`Diagnostic` with a new code, add its page to
`crates/skate-diagnostics/codes/` with shell examples (`skate-explain`'s
catalogue test runs them through `plan`), add a case to `src/tests.rs`
and let `rendered_refusals`' snapshot show the wording (`make bless`,
then read the diff), and check `tests/cli.rs`'s `a_refusal_changes_nothing`
still covers it through `refusals`.

**Add a kind.** Add a `Kind` variant and its `starter()`, a `KindArg`
in `src/main.rs`, a `starters/<kind>/` project, and the kind to
`every_starter.rs`'s matrix.

## Testing it

- `src/tests.rs`: unit tests of `plan`, `files`, `write`, naming and
  quoting. Snapshot: `src/snapshots/skate_init__tests__rendered_refusals.snap`.
- `tests/cli.rs`: the binary: what it says, its JSON, exit codes, and
  that a refusal or a failed write leaves the directory exactly as it
  was.
- `tests/every_starter.rs`, `every_starter_works`: every kind, started in
  every kind of directory (new, nested, empty, `.`, a cloned repository
  with a README and `.gitignore`, an empty git repository), is put through the real `skate-check`,
  `skate-test`, `skate-build` and `skate-serve`, found **beside
  `skate-init` in the build directory**. `make test` builds them all; run
  alone, build them first with `cargo build --workspace --bins`, or the
  test fails saying so. It's listed in `.config/nextest.toml` to run
  alone, since it spreads over every core.
- `cargo nextest run -p skate-init`.
- No fuzz targets or benches.

## Invariants and gotchas

- **The starters are real projects in the repository.** Their
  `skate = 'X.Y'` is moved by `tools/release.sh` with every other
  `skate.toml`, and the release's own test run proves them on the new
  version; `each_starter_names_the_running_skate` checks they name the
  current minor. Don't generate their text in code.
- **Plan, then write.** `plan` makes every check so a refusal leaves
  nothing behind; `write` never replaces a file (`create_new`) and
  undoes its own work on failure. Keep new checks in `plan`.
- **Symbolic links are followed** before looking for an enclosing
  project, so a parent project is found wherever the path really leads.
- **No prompts, no subprocesses.** `skate init` runs no `git init` and
  asks nothing; the next steps are printed for the reader to run.

## See also

- [`skate-config`](../skate-config/README.md),
  [`skate-cli`](../skate-cli/README.md), and the commands the starters
  are proven with: [`skate-check`](../skate-check/README.md),
  [`skate-test`](../skate-test/README.md),
  [`skate-build`](../skate-build/README.md),
  [`skate-serve`](../skate-serve/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/init.md`.
