# skate

The `skate` command. It runs the `skate-<command>` program for `skate
<command>`.

## What it's for

`skate` is the one program that a user types. It knows nothing about any
command. For `skate check src`, it looks for a program called
`skate-check`, first in the directory that holds `skate` itself, then in
each directory of `PATH`. It runs that program with the rest of the
arguments (`src`). `skate` also lists the commands that it can find
(`skate help`), prints its version, and says what to do when a command
doesn't exist.

Git works in the same way, and Skate does so deliberately. Every
official command is a separate binary. So another tool can add a command
by putting a `skate-<name>` program on `PATH`, and any command can be
replaced (*Tools and the server*, `docs/<minor>/tools/skate.md`).

It is **not** responsible for:

- anything a command does: each `skate-<command>` crate defines its own
  arguments, help, and output;
- the flags and output conventions every command shares (`--quiet`,
  `--format`, colour, exit codes): those are in
  [`skate-cli`](../skate-cli/README.md), which this crate uses only for
  its exit codes;
- installing the programs side by side: the `Makefile`'s `install`
  target copies the program of every crate with a `src/main.rs` into one
  `bin` directory. A command is "official" because it's in that
  directory.

## Place in the system

`skate` runs before every other program. Its only input is a command
line, and its result is another process.

```
skate check src  ──►  <skate's directory>/skate-check src   (official)
                 └─►  <a PATH directory>/skate-check src    (external)
```

- **Depends on:** `skate-cli`, for the `exit` codes (`SUCCESS`,
  `FAILURE`, `USAGE`) so that the dispatcher's own failures match every
  other program's. Nothing else in the workspace.
- **Called by:** people, scripts, and editors. The VS Code and Zed
  extensions start the language server as `skate lsp`
  (`editors/vscode/package.json` has the setting naming the `skate`
  program). The Makefile's `retired`, `docs`, `book`, and `site` targets
  build `skate` and put `target/debug` first on `PATH`, so the scripts
  that they run use the newly built `skate-*` programs. No crate links
  to it.

The commands it finds in a normal install are the workspace's binaries:
`skate-check`, `skate-explain`, `skate-doc`, `skate-lsp`, `skate-init`,
`skate-serve`, `skate-build`, `skate-run`, `skate-test`,
`skate-package`, and `skate-keys`.

## Important pieces

Read them in this order; the crate is two files.

1. **`src/main.rs`**: the whole command.
   - `main` handles four forms of command line: nothing (usage on
     stderr, exit 2), `help`/`--help`/`-h` with or without a command
     (`skate help check` runs `skate-check --help`), `--version`/`-V`,
     and any other leading `-…` (refused: options go after the command).
     Everything else is `dispatch`.
   - `own_dir` is the directory of the running executable *after
     resolving symlinks*, so a `skate` symlinked into `~/bin` still
     finds the real install's programs.
   - `dispatch` looks the program up and calls `run`, or
     `report_unknown`, which suggests close names.
   - `run` has two versions: on Unix it `exec`s the program, replacing
     the `skate` process; elsewhere it spawns it and passes the exit
     status through.
   - `help_text` lists official commands (next to `skate`) and external
     ones (on `PATH`, with where each was found).
2. **`src/lookup.rs`**: finding programs.
   - `Programs` holds the search directories; `Programs::search_order`
     yields `own_dir` first as `Origin::Official`, then each `PATH`
     entry as `Origin::External`, skipping a `PATH` entry equal to
     `own_dir`.
   - `Programs::find` returns the first executable
     `skate-<command><EXE_SUFFIX>`; `Programs::list` scans every search
     directory for the `help` listing, and keeps the first program with
     each name.
   - `command_name` turns a file name back into a command name and
     rejects build by-products such as `skate-check.d`.
   - `similar` and `edit_distance` produce the "Did you mean" list:
     at most one edit for names of four characters or fewer, two
     otherwise, or a prefix match.

## Change recipes

**Add an official command.** Nothing changes here. Make a new crate
`crates/skate-<name>/` with a `src/main.rs` (it's then built by
`cargo build --release` and installed by `make install`, which installs
every crate with a `src/main.rs`); flatten `skate_cli::CommonArgs`
into its arguments and set `name = "skate <name>"`,
`bin_name = "skate <name>"`, and `disable_help_flag = true` in its clap
`#[command]`, as `skate-explain` does. Add it to the list in
`docs/<minor>/tools/skate.md`, to the crates table in the root `README.md`,
and a line in `CHANGELOG.md`.

**Change what `skate` itself accepts** (a new top-level flag, a change
to `help`). Edit `main` in `src/main.rs`, add a test in
`tests/dispatch.rs` that runs the real binary, and update
`docs/<minor>/tools/skate.md`. Add few top-level flags. Anything that
isn't about the dispatcher belongs to a command.

**Change how programs are found.** Edit `Programs` in `src/lookup.rs`.
Users rely on the search order (official before `PATH`), so a dispatch
test must fail if the order changes, as
`a_program_next_to_skate_wins_over_path` does.

## Testing it

- **Unit tests** in `src/lookup.rs`: edit distances, suggestions,
  `command_name`'s parsing, and `find` refusing names with path
  separators.
- **`tests/dispatch.rs`** (Unix only, `#![cfg(unix)]`): copies the real
  `skate` binary (`CARGO_BIN_EXE_skate`) into a temporary directory,
  writes small shell scripts as fake `skate-<command>` programs beside
  it and in a second directory used as the whole `PATH`, and checks
  dispatch, that exit codes pass through, precedence, that files that
  aren't executable are ignored, unknown commands, `help`, `--version`,
  and refused leading options.

Run just this crate with:

```sh
cargo nextest run -p skate
cargo nextest run -p skate --test dispatch
```

No snapshots, corpus, fuzz targets, or benches cover it.

## Invariants and gotchas

- **The dispatcher knows no command names.** Don't add a special case
  for one in `main`: a command's behaviour belongs in its own program.
  The only names it treats specially are `help`, `--help`/`-h` and
  `--version`/`-V`.
- **On Unix the program replaces `skate`** (`exec` in `run`), so
  signals and the exit status belong to the command. Code after
  `exec` only runs if the program couldn't be started. On other
  platforms `skate` stays alive as the parent and maps the child's
  status to a `u8`, falling back to `exit::FAILURE`.
- **Command names with `/` or `\` are never looked up**
  (`Programs::find`), so `skate ../evil` can't run an arbitrary file.
- **"Executable" means the mode bits on Unix** (`is_executable`) and
  only "is a file" elsewhere.
- **A `PATH` entry equal to `own_dir` is skipped**, so an official
  command isn't also listed as external when `skate`'s own directory
  is on `PATH`. The comparison is of paths as written: `own_dir` is
  canonicalised, `PATH` entries aren't.
- **Exit codes** come from `skate_cli::exit`: 2 for usage errors
  (no command, unknown command, an option before the command), 1 if
  the program couldn't be started.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-cli/README.md`](../skate-cli/README.md): the conventions
  every dispatched program shares.
- `docs/<minor>/tools/skate.md`: the
  user-facing description of `skate` and its commands.
- `docs/<minor>/learn/install.md`:
  installing the programs side by side.
