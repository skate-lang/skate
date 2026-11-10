# Skate

Skate is a programming language for serving web pages and JSON APIs, with
strict static typing. It is at an early stage: `skate serve` runs web apps
on Skate's bytecode VM, from source or from a file `skate build` compiled,
with SQLite, HTML and SQL templates and JSON, and `skate test` runs their
tests. `skate check`, `lint`, `fmt`, `fix` and `explain`, a language
server, and extensions for Zed and VS Code help write it.
[`examples/guestbook`](examples/guestbook) is a small app to start from.

[`docs/language.md`](docs/language.md) describes the language as it's
currently designed, and [`docs/planned-features.md`](docs/planned-features.md)
lists what's planned or being considered.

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
| `skate-build`, `skate-check`, `skate-explain`, `skate-lsp`, `skate-test`, `skate-serve` | One program per command |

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

Extensions for Zed and VS Code: [`docs/editors.md`](docs/editors.md)
explains how to install them and keep them up to date. `editors/` holds
the tree-sitter grammar and the extensions' sources.

## Checks before committing

There's no CI yet. Run `make hooks` once to enable the git hooks in
`.githooks/`: `cargo fmt --check` and `cargo clippy` run before every
commit, and `cargo test` before every push.
