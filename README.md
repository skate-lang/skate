# Skate

Skate is a strictly typed language, designed for general-purpose
programming and built first for the web. Today Skate programs run on a
bytecode VM: as web apps under the Skate server, as scripts, and as
tests. Native compilation comes later.

It is at an early stage: `skate init` starts a web app or a library,
`skate serve` runs web apps, from source or from a file `skate build`
compiled, with SQLite, HTML and SQL templates and JSON, `skate run`
runs scripts, and `skate test` runs their tests. `skate check` (which
also lints, fixes and formats), `skate explain`, a language server, and
extensions for Zed and VS Code help write it. [`examples/guestbook`](examples/guestbook)
is a larger app to learn from.

```sh
skate init guestbook
cd guestbook
skate serve --profile development    # http://127.0.0.1:8080
```

[`docs/0.4/index.md`](docs/0.4/index.md) is where the documentation
starts. The chapters of [`docs/0.4/language/`](docs/0.4/language/syntax.md) describe the language as it's
currently designed, and [`docs/0.4/about/planned-features.md`](docs/0.4/about/planned-features.md)
lists what's planned or being considered. `make site` serves them as the
documentation site, at http://127.0.0.1:8901, and `make homepage` serves
Skate's homepage (`homepage/`, pinned to the release
`homepage/release.toml` names) at
http://127.0.0.1:8900.
Coming from JavaScript or TypeScript,
[`docs/0.4/learn/skate-for-javascript.md`](docs/0.4/learn/skate-for-javascript.md) lists
where Skate is close but spelt differently.

## Layout

The code is a Cargo workspace. Library crates hold the implementation;
each command is a small separate program over them.

| Crate | Responsibility |
|---|---|
| `skate-diagnostics` | Diagnostic type shared by every stage and tool |
| `skate-config` | `skate.toml`: settings, defaults and checks (and the annotated example `skate explain config` prints) |
| `skate-syntax` | Lexer, parser and lossless syntax tree |
| `skate-semantics` | Name resolution and type checking |
| `skate-format` | The formatter, used by `skate check` and the language server |
| `skate-bytecode` | Instructions, compiled programs, the disassembler and the verifier |
| `skate-compile` | Compiles checked syntax trees to bytecode |
| `skate-html` | HTML templates: the strict parser and the escaping tables |
| `skate-vm` | Bytecode interpreter |
| `skate-std` | The standard library's native functions |
| `skate-program` | Loads a project and runs its functions |
| `skate-runtime` | Web runtime: HTTP serving and the worker pool |
| `skate-cli` | Flags, output and exit codes every program shares |
| `skate` | The `skate` command, which dispatches to the programs below |
| `skate-lint` | The lints: the lint stage of `skate check` |
| `skate-fix` | Applies mechanical fixes: the fix stage of `skate check --write` |
| `skate-build`, `skate-check`, `skate-explain`, `skate-init`, `skate-lsp`, `skate-test`, `skate-serve` | One program per command |

The standard library is in `packages/skate/`, one file per `@skate` package
(`packages/skate/http.sk8` is `@skate.http`), embedded in the toolchain.

`skate <command>` runs the program named `skate-<command>`, so new commands
can be added as separate programs.

## Building

```sh
cargo build
cargo test
```

## Installing

`make` builds in release mode, and `make install` installs `skate` and
every `skate-*` program side by side into `/usr/local/bin`:

```sh
make && sudo make install
```

Choose another location with `PREFIX`:

```sh
make install PREFIX=~/.local     # installs into ~/.local/bin
make uninstall PREFIX=~/.local   # removes them again
```

## Editors

Extensions for Zed and VS Code: [`docs/0.4/tools/editors.md`](docs/0.4/tools/editors.md)
explains how to install them and keep them up to date. `editors/` holds
the tree-sitter grammar and the extensions' sources, and a Prism grammar
for web pages that show Skate code ([`editors/prism`](editors/prism)).

## Checks before committing

There's no CI yet. Run `make hooks` once to enable the git hooks in
`.githooks/`: `cargo fmt --check` and `cargo clippy` run before every
commit, and `cargo test` before every push.

## Releasing

`main` always carries the next, unreleased version: the workspace's
`version` in `Cargo.toml` is `X.Y.0`, and `CHANGELOG.md` opens with
`## X.Y (unreleased)`, where each change that a project may need to act
on is written down as it lands. `make release` then, from a clean `main`
level with `origin/main`:

1. dates that entry (`## X.Y (YYYY-MM-DD)`), writes the same day into
   `docs/X.Y/contents.toml` as `released = 'YYYY-MM-DD'`, and commits
   them as "Release Skate X.Y.0";
2. tags that commit `vX.Y.0`, annotated;
3. moves `main` to `X.(Y+1).0`: copies `docs/X.Y/` to `docs/X.(Y+1)/`
   without the `released` line, leaving `docs/X.Y/` as it was released;
   moves the workspace version and `Cargo.lock`, the version of the
   editor packages published as the Skate they describe
   (`editors/prism`, `editors/vscode`), every `skate = 'X.Y'`
   and `docs/X.Y/` outside the released docs (the examples, the new
   docs, the few corpus cases about `skate.toml`) and adds a new
   `## X.(Y+1) (unreleased)` entry; refuses any tracked file still
   naming `X.Y` as the running version; runs the tests; and commits it
   as "Start Skate X.(Y+1)".

It refuses a changelog entry that says nothing, a tag that already
exists, or a tree that isn't clean or up to date. It pushes nothing,
and prints the command that does: `git push origin main vX.Y.0`.

`make release DRY_RUN=1` does the same in a temporary worktree of the
current commit, from any branch, and reports what it would refuse,
which files the move changes and whether the tests pass, leaving the
checkout, its branches and its tags as they were.

The tests name the running version through
`skate_config::read_current_minor()`, never as a literal, so a release
needs no hand edits to them; a test about a particular version (the
move from 0.1, say) names that one. A corpus case has a `skate.toml`
only when it's about the file's settings (or a command runs on it),
and code names a doc page by its id, so the move touches few files.

## License

Skate (the language, its toolchain, the standard library and the
documentation) is licensed under either of the [MIT license](LICENSE-MIT)
or the [Apache License, Version 2.0](LICENSE-APACHE), at your option.
The editor packages in `editors/` are MIT-licensed.

Unless you say otherwise, any contribution you submit for inclusion in
Skate is licensed as above, with no further terms or conditions.
