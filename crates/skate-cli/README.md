# skate-cli

The command-line conventions that every skate program shares: common
flags, output settings, and exit codes.

## What it's for

Every `skate-<command>` program is its own binary (see
[`skate`](../skate/README.md) for the dispatch), so anything that they
should all do the same way must be in a library that they share. This is
that library. It holds:

- the flags every command accepts (`--quiet`, `--format human|json`,
  `-h`/`--help`), as `CommonArgs`, which each program flattens into its
  own clap arguments;
- how those flags and the environment (`CI`, `NO_COLOR`, `TERM`, whether
  stderr is a terminal) resolve into `Output`;
- the exit codes (`exit::SUCCESS`, `exit::FAILURE`, `exit::USAGE`);
- writing diagnostics the way `Output` asks (`report`, `rendered`),
  including the closing "run `skate explain …`" hint;
- the few command-line rules that several commands share: which `.sk8`
  files a list of paths names (`sk8_files`) and whether a project
  argument is written as a path (`is_written_as_path`,
  `refuse_bare_word`).

It is **not** responsible for:

- the diagnostic type or how it renders: that's
  [`skate-diagnostics`](../skate-diagnostics/README.md). This crate only
  chooses between its human and JSON renderers, and chooses where the
  output goes;
- any command's own arguments or behaviour: those are in the command's
  crate;
- reading `skate.toml` or finding a project: that's `skate-config` and
  `skate-semantics` (`Project::find_config`). The caller of `sk8_files`
  gives it the project's source folder.

## Place in the system

Every program uses it, but it isn't part of the pipeline, and it knows
nothing about the language.

- **Depends on:** `skate-diagnostics`, for `Diagnostic`, `Files`, the
  two renderers, and `error_index` (to know which codes `skate explain`
  can explain); and `clap` for `CommonArgs`.
- **Called by** every binary crate: `skate` (only `exit`),
  `skate-check`, `skate-explain`, `skate-doc`, `skate-init`,
  `skate-serve`, `skate-build`, `skate-run`, `skate-test`,
  `skate-package`, and `skate-keys`. `skate-lsp` lists it in its
  `Cargo.toml` but doesn't use it, because an editor reads its output,
  not a terminal.
- Who uses what, beyond `CommonArgs`/`Output`/`exit`:
  - `report`: `skate-check`, `skate-doc`, `skate-init`, `skate-build`,
    `skate-serve`, `skate-test`;
  - `rendered`: `skate-serve` and `skate-run` (to send a refusal
    somewhere other than this process's own stderr first);
  - `sk8_files`: `skate-check` (`src/sources.rs`);
  - `refuse_bare_word` / `is_written_as_path`: `skate-serve`,
    `skate-build`, `skate-test`.

## Important pieces

It's one file, `src/lib.rs`. Read it top to bottom:

1. **`exit`**: the three exit codes. `USAGE` is 2 because clap exits
   with 2 for an argument error, so a program's own usage errors match
   clap's.
2. **`CommonArgs`**: `quiet`, `format`, and `help`. The `help` field
   makes `-h` and `--help` print the same full help; a program that
   flattens `CommonArgs` must set `disable_help_flag = true` in its
   `#[command]`, or clap adds a second help flag and the two collide.
3. **`Format`** (`Human`, `Json`).
4. **`Output`**, with `Output::detect` (reads the real environment) and
   `Output::resolve` (takes the terminal flag and an environment lookup
   as arguments, so tests don't touch the process's environment). The
   doc comment on `Output` states the rule: only `quiet` and `format`
   change *what* is reported. `color`, `progress`, and `interactive`
   change only the presentation.
5. **`report` / `rendered`**: JSON always goes to stdout, even with no
   diagnostics, so a tool always gets a document. Human text goes to
   stderr, with colour when `Output::color` says so. The hint from
   `explain_hint` follows it, unless `--quiet` is given.
6. **`explain_hint`** (private): "For more detail on why, run `skate
   explain E…`" for every code that the error index has. For a package's
   code (`@acme.table/duplicateRoute`), a line that says the package's
   documentation explains it. The app's own codes (`app/…`) get neither.
7. **`sk8_files`**: turns command-line paths into a sorted list of
   `.sk8` files. A `skate.toml`, or a folder holding one, means that
   project's source folder; another file is taken as given; another
   folder is searched recursively, skipping hidden folders, `target`,
   and any folder with its own `skate.toml` (another project).
8. **`is_written_as_path`** and **`refuse_bare_word`**: a project
   argument is a path only by its form (a separator, a leading `.`, or a
   `.toml`/`.sk8r`/`.sk8` extension). A bare word is reserved to name an
   app in a later version. For now it's refused, and the message gives
   the `./word` to type.
9. **`not_implemented`**: what an unfinished program prints. Nothing
   calls it at present.

## Change recipes

**Add a flag every command takes.** Add the field to `CommonArgs` with
`global = true`, resolve it in `Output::resolve` if it affects output,
and add a unit test through the `resolve` helper in `mod tests`. Then
check every binary crate still parses its arguments (`cargo nextest run
-p <crate> --test cli` where a crate has one, and `skate-check`'s
`short_help_is_the_whole_help`). No page under `docs/<minor>/tools/`
describes the common flags as a set yet, so describe the flag on the
page of each command that it affects, and add a `CHANGELOG.md` line.

**Change what an environment variable does.** Edit `Output::resolve`
only (never read `std::env` elsewhere in this crate), and add a test
beside `ci_turns_off_presentation_but_not_verbosity`. Keep this rule:
the environment changes the presentation, never the verbosity. So `CI`
must not imply `--quiet`.

**Change the human report's closing hint.** Edit `explain_hint` and the
test `the_hint_sends_a_package_s_code_to_its_documentation`;
`skate-check`'s `tests/check.rs` (`an_error_says_where_to_read_more`,
`a_clean_file_has_nothing_to_read_more_about`) tests it end to end.

**Change which files a path names.** Edit `sk8_files`. `skate-check`'s
`tests/check.rs` covers it through the program
(`directories_are_searched_for_sk8_files_only`,
`the_settings_file_named_alone_checks_its_project`,
`the_settings_file_named_by_its_path_checks_its_project`); add a case
there, and update `docs/<minor>/tools/check.md`, which describes the rule.

## Testing it

- **Unit tests** in `src/lib.rs` (`mod tests`): `Output::resolve` under
  each combination of terminal, `CI`, `NO_COLOR`, `TERM=dumb`, and
  `--quiet`; the explain hint; `refuse_bare_word` against a list of
  forms that are and aren't paths.
- There are no integration tests here. Every binary's own tests run this
  crate end to end.

```sh
cargo nextest run -p skate-cli
```

There are no doc tests (`doctest = false` in `Cargo.toml`), snapshots,
corpus, fuzz targets, or benches.

## Invariants and gotchas

- **JSON output is one document on stdout, even when empty**
  (`rendered`). Tools and the editors parse stdout; don't print
  anything else there under `--format json`.
- **Human diagnostics go to stderr.** The output that you asked a
  command for (a page, a report) goes to stdout, and the problems go to
  stderr. Because of this split, you can pipe a command's output.
- **`Output::detect` looks at stderr, not stdout,** to decide whether a
  person is watching: stdout may be piped while the person still sees
  stderr.
- **An empty `CI` counts as unset** (`empty_ci_counts_as_unset`).
- **A `skate.toml` path names its project in `sk8_files`.** In an
  earlier version it matched no source file, so `skate check skate.toml`
  checked nothing and reported success. The parent of a plain
  `skate.toml` is the empty path, which `sk8_files` maps to `.`.
- **`is_written_as_path` never looks at the disk**, deliberately. A
  command line must mean the same whatever files exist. Then an argument
  keeps its meaning when a project later declares several apps.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate/README.md`](../skate/README.md): the dispatcher.
- [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  the diagnostic type and both renderers.
- [`../skate-check/README.md`](../skate-check/README.md),
  [`../skate-explain/README.md`](../skate-explain/README.md),
  [`../skate-doc/README.md`](../skate-doc/README.md): the developer
  tools built on it.
- `docs/<minor>/tools/check.md`: which
  files a path names, as users read it.
