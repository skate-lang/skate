# skate

The `skate` command: dispatches `skate <command>` to the
`skate-<command>` program.

## What it's for

`skate` is the one program a user types. It knows nothing about any
command: `skate check src` looks for a program called `skate-check`,
first in the directory holding `skate` itself, then on each directory
of `PATH`, and runs it with the rest of the arguments (`src`). It also
lists the commands it can find (`skate help`), prints its version, and
says what to do when a command doesn't exist.

This is git-style dispatch, and it's deliberate: every official command
is a separate binary, so other tools can add a command by putting a
`skate-<name>` program on `PATH`, and any command can be replaced
(*Tools and the server*, [`docs/0.4/tools/skate.md`](../../docs/0.4/tools/skate.md)).

It is **not** responsible for:

- anything a command does: each `skate-<command>` crate owns its own
  arguments, help and output;
- the flags and output conventions every command shares (`--quiet`,
  `--format`, colour, exit codes): those are in
  [`skate-cli`](../skate-cli/README.md), which this crate uses only for
  its exit codes;
- installing the programs side by side: the `Makefile`'s `install`
  target copies every crate with a `src/main.rs` into one `bin`
  directory, which is what makes them "official".

## Place in the system

`skate` sits in front of everything. Nothing goes into it but a command
line, and what comes out is another process.

```
skate check src  ──►  <skate's directory>/skate-check src   (official)
                 └─►  <a PATH directory>/skate-check src    (external)
```

- **Depends on:** `skate-cli`, for the `exit` codes (`SUCCESS`,
  `FAILURE`, `USAGE`) so the dispatcher's own failures match every
  other program's. Nothing else in the workspace.
- **Called by:** people, scripts and editors. The VS Code and Zed
  extensions start the language server as `skate lsp`
  (`editors/vscode/package.json` has the setting naming the `skate`
  program). The Makefile's `retired`, `docs`, `book` and `site`
  targets build `skate` and put `target/debug` first on `PATH`, so the
  scripts they run reach the freshly built `skate-*` programs through
  it. No crate links to it.

The commands it finds in a normal install are the workspace's binaries:
`skate-check`, `skate-explain`, `skate-doc`, `skate-lsp`, `skate-init`,
`skate-serve`, `skate-build`, `skate-run`, `skate-test`,
`skate-package` and `skate-keys`.

## Important pieces

Read them in this order; the crate is two files.

1. **`src/main.rs`**: the whole command.
   - `main` handles the four shapes of a command line: nothing (usage
     on stderr, exit 2), `help`/`--help`/`-h` with or without a command
     (`skate help check` runs `skate-check --help`), `--version`/`-V`,
     and any other leading `-…` (refused: options go after the
     command). Everything else is `dispatch`.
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
     directory for the `help` listing, first one wins per name.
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
`bin_name = "skate <name>"` and `disable_help_flag = true` in its clap
`#[command]`, as `skate-explain` does. Add it to the list in
`docs/0.4/tools/skate.md`, to the crates table in the root `README.md`,
and a line in `CHANGELOG.md`.

**Change what `skate` itself accepts** (a new top-level flag, a change
to `help`). Edit `main` in `src/main.rs`, add a test in
`tests/dispatch.rs` that runs the real binary, and update
`docs/0.4/tools/skate.md`. Keep top-level flags rare: anything that
isn't about the dispatcher belongs to a command.

**Change how programs are found.** Edit `Programs` in `src/lookup.rs`.
The search order is a user-visible promise (official before `PATH`),
so it needs a dispatch test that would fail if the order flipped, as
`a_program_next_to_skate_wins_over_path` does.

## Testing it

- **Unit tests** in `src/lookup.rs`: edit distances, suggestions,
  `command_name`'s parsing, and `find` refusing names with path
  separators.
- **`tests/dispatch.rs`** (Unix only, `#![cfg(unix)]`): copies the
  real `skate` binary (`CARGO_BIN_EXE_skate`) into a temporary
  directory, writes small shell scripts as fake `skate-<command>`
  programs beside it and in a second directory used as the whole
  `PATH`, and checks dispatch, exit-code pass-through, precedence,
  non-executable files being ignored, unknown commands, `help`,
  `--version` and refused leading options.

Run just this crate with:

```sh
cargo nextest run -p skate
cargo nextest run -p skate --test dispatch
```

No snapshots, corpus, fuzz targets or benches touch it.

## Invariants and gotchas

- **The dispatcher knows no command names.** Don't add a special case
  for one in `main`: a command's behaviour lives in its own program.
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
  merely "is a file" elsewhere.
- **A `PATH` entry equal to `own_dir` is skipped**, so an official
  command isn't also listed as external when `skate`'s own directory
  is on `PATH`. The comparison is of paths as written: `own_dir` is
  canonicalised, `PATH` entries aren't.
- **Exit codes** come from `skate_cli::exit`: 2 for usage errors
  (no command, unknown command, an option before the command), 1 if
  the program couldn't be started.

## See also

- [`../README.md`](../README.md): the map of every crate.
- [`../skate-cli/README.md`](../skate-cli/README.md): the conventions
  every dispatched program shares.
- [`docs/0.4/tools/skate.md`](../../docs/0.4/tools/skate.md): the
  user-facing description of `skate` and its commands.
- [`docs/0.4/learn/install.md`](../../docs/0.4/learn/install.md):
  installing the programs side by side.
