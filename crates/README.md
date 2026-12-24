# The crates

Skate is a Cargo workspace of library crates. Each `skate-<command>`
program is a thin `main` over them. `skate <command>` finds and runs that
program, as git does with its commands. This page says what each crate is
for and how the crates fit together. Each crate's own README says what to
read first, how to change the crate safely, and how to test it.

## The pipeline

Every way of running Skate code goes through the same four stages:

```
 .sk8 text
    │  skate-syntax        lexer, parser, lossless syntax tree
    ▼
 syntax tree
    │  skate-semantics     names, types, checks; lowers to the typed IR
    ▼
 typed IR
    │  skate-compile       emits bytecode
    ▼
 bytecode (skate-bytecode; a .sk8r file on disk)
    │  skate-program       loads it, links the natives, runs functions
    ▼                      on skate-vm, the interpreter
 a result, a response, a test report
```

The standard library is written in Skate (`packages/skate/*.sk8`) and
embedded in `skate-semantics`. Its `native` functions are implemented in
Rust in `skate-std`. `skate-program` links them in when it loads a
program.

Each stage has its own corpus and tests. `skate-conformance` also runs
the shared `corpus/features/` cases through all four stages, so you can
read one feature's cases side by side.

## The crates by role

**The language pipeline**

| Crate | What it's for |
|---|---|
| [skate-syntax](skate-syntax/README.md) | Lexer, parser, and lossless syntax tree for `.sk8` files. |
| [skate-semantics](skate-semantics/README.md) | Name resolution, type checking, and lowering to the typed IR; embeds the std's `.sk8` files. |
| [skate-compile](skate-compile/README.md) | Compiles the typed IR to bytecode. Never reads a syntax tree. |
| [skate-bytecode](skate-bytecode/README.md) | The instruction set, the compiled program's containers, the `.sk8r` format, a disassembler, and a verifier. |
| [skate-vm](skate-vm/README.md) | The bytecode interpreter: values, execution, and per-request limits. |
| [skate-program](skate-program/README.md) | Loads a program and runs its functions; the library behind `serve`, `test`, `run`, and `build`. |
| [skate-conformance](skate-conformance/README.md) | The cross-stage test harness and coverage checks over `corpus/`. |

**The standard library's Rust side and its building blocks**

| Crate | What it's for |
|---|---|
| [skate-std](skate-std/README.md) | The body of every `native` std function, the grants that limit them, and their process-wide state (pools, caches). |
| [skate-html](skate-html/README.md) | HTML templates: the strict parser, interpolation contexts, escaping, and the URL check. |
| [skate-mf2](skate-mf2/README.md) | Message catalogs (`.mf2`, MessageFormat 2) and locale data. |
| [skate-route](skate-route/README.md) | Route patterns: parsing, matching, specificity; shared by the checker and the runtime. |
| [skate-resp](skate-resp/README.md) | RESP3, the Redis protocol, decoded under limits. |
| [skate-compression](skate-compression/README.md) | gzip and zstd, decompressing under a size limit. |
| [skate-duration](skate-duration/README.md) | The one parser and writer for spans of time (`'30s'`). |
| [skate-log](skate-log/README.md) | The log: one entry per line on standard error. |

**The server**

| Crate | What it's for |
|---|---|
| [skate-runtime](skate-runtime/README.md) | The HTTP server: listening, reading requests, the worker pool, writing responses, WebSockets, and event streams. |
| [skate-hub](skate-hub/README.md) | The connections the server holds open, and the header rules, shared by its I/O threads and workers. |
| [skate-daemon](skate-daemon/README.md) | Running in the background: the fork, readiness pipe, log file, and pid file for `serve -d` and `run -d`. |
| [skate-fork](skate-fork/README.md) | Forking behind a safe interface; the only crate allowed `unsafe`. |

**Projects and packages**

| Crate | What it's for |
|---|---|
| [skate-config](skate-config/README.md) | `skate.toml`: settings, defaults, checks, and the generated reference pages. |
| [skate-lock](skate-lock/README.md) | `skate.lock`, the tree hash, and the package cache. |

**Shared by the tools**

| Crate | What it's for |
|---|---|
| [skate-diagnostics](skate-diagnostics/README.md) | The one diagnostic type, its human and JSON renderings (the JSON is a public interface), and the catalogue of codes. |
| [skate-cli](skate-cli/README.md) | Common flags, output settings, and exit codes for every program. |
| [skate-format](skate-format/README.md) | The formatter. |
| [skate-lint](skate-lint/README.md) | Lint warnings and notices. |
| [skate-fix](skate-fix/README.md) | Applies the mechanical fixes diagnostics suggest. |

**The programs**

| Crate | Program | What it does |
|---|---|---|
| [skate](skate/README.md) | `skate` | Dispatches `skate <command>` to `skate-<command>`. |
| [skate-check](skate-check/README.md) | `skate check` | Checks, lints, and formats; `--write` fixes and formats. |
| [skate-test](skate-test/README.md) | `skate test` | Runs a project's tests. |
| [skate-run](skate-run/README.md) | `skate run` | Runs a script's `main` once. |
| [skate-serve](skate-serve/README.md) | `skate serve` | Runs a project as a web server; stops, reloads, and reports on one. |
| [skate-build](skate-build/README.md) | `skate build` | Compiles a project to a `.sk8r`, or writes its listing or IR. |
| [skate-init](skate-init/README.md) | `skate init` | Starts a project from a starter. |
| [skate-package](skate-package/README.md) | `skate package` | Adds, removes, fetches, and upgrades dependencies. |
| [skate-doc](skate-doc/README.md) | `skate doc` | Writes a file's documentation as Markdown. |
| [skate-explain](skate-explain/README.md) | `skate explain` | Explains a diagnostic code or the `skate.toml` settings. |
| [skate-keys](skate-keys/README.md) | `skate keys` | Makes a new key for `@skate.crypto`. |
| [skate-lsp](skate-lsp/README.md) | `skate lsp` | The language server. |

## Which program uses which crates

This table lists each program's direct workspace dependencies, from its
`Cargo.toml`. It leaves out `skate-cli`, which every program uses, and
`skate-diagnostics` and `skate-config`, which almost every program uses.

| Program | Uses |
|---|---|
| `skate check` | syntax, semantics, format, lint, fix, lock, mf2, program, std |
| `skate test` | semantics, program, vm, std, log |
| `skate run` | semantics, program, vm, std, daemon, log |
| `skate serve` | semantics, program, vm, std, runtime, hub, html, daemon, log |
| `skate build` | semantics, program, bytecode |
| `skate package` | semantics, lock |
| `skate doc` | syntax, semantics, format |
| `skate lsp` | syntax, semantics, format, lint |
| `skate keys` | std |
| `skate init`, `skate explain` | (only the shared crates) |

`skate-program` itself depends on the whole pipeline (`skate-syntax`,
`skate-semantics`, `skate-compile`, `skate-bytecode`, and `skate-vm`)
and on `skate-std`. So every program that runs code contains all of
them.

## Where to start

- **Changing the language:** start at [skate-syntax](skate-syntax/README.md)
  and follow the pipeline; [skate-conformance](skate-conformance/README.md)
  explains how a feature's cases are laid out across `corpus/`.
- **Adding a std function:** the `.sk8` declaration goes in
  `packages/skate/`, and the native goes in
  [skate-std](skate-std/README.md).
- **Adding or changing a diagnostic:** [skate-diagnostics](skate-diagnostics/README.md)
  covers the type, the catalogue pages under `codes/`, and the tests that
  require every emitted code to have a page.
- **The server:** [skate-serve](skate-serve/README.md) for the program and
  reloads, [skate-runtime](skate-runtime/README.md) for requests.

The user-facing description of the language, the std, and the tools is
under `docs/<minor>/`. `<minor>` is the version being worked on, which is
the newest folder under `docs/`. The crate READMEs write `<minor>` too,
so a release doesn't have to change every reference.
