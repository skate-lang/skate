# Skate

Skate is a programming language for serving web pages and JSON APIs, with
strict static typing. It is at a very early stage: nothing works yet.

## Layout

The code is a Cargo workspace. Library crates hold the implementation;
each command is a small separate program over them.

| Crate | Responsibility |
|---|---|
| `skate-diagnostics` | Diagnostic type shared by every stage and tool |
| `skate-syntax` | Lexer, parser and lossless syntax tree |
| `skate-semantics` | Name resolution and type checking |
| `skate-compile` | Compiles checked syntax trees to bytecode |
| `skate-vm` | Bytecode interpreter |
| `skate-runtime` | Web runtime and native standard library |
| `skate` | The `skate` command, which dispatches to the programs below |
| `skate-check`, `skate-fmt`, `skate-fix`, `skate-explain`, `skate-lsp` | One program per command |

`skate <command>` runs the program named `skate-<command>`, so new commands
can be added as separate programs.

## Building

```sh
cargo build
cargo test
```

## Installing

`make install` builds in release mode and installs `skate` and every
`skate-*` program side by side into `/usr/local/bin`. Choose another
location with `PREFIX`:

```sh
make install PREFIX=~/.local     # installs into ~/.local/bin
make uninstall PREFIX=~/.local   # removes them again
```

## Checks before committing

There's no CI yet. Run `make hooks` once to enable the git hooks in
`.githooks/`: `cargo fmt --check` and `cargo clippy` run before every
commit, and `cargo test` before every push.
