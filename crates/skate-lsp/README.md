# skate-lsp

The `skate lsp` program: the Skate language server.

## What it's for

Editors start `skate lsp` and communicate with it over stdin and stdout
with the Language Server Protocol. The server keeps the open documents
in memory. On every change, it analyses the whole project again, with
unsaved buffers in place of the files on disk. It provides:

- **diagnostics** (`textDocument/publishDiagnostics`): syntax errors,
  type errors, and lints once the project has no errors;
- **formatting** (`textDocument/formatting`), with `skate-format`;
- **go to definition**, **find references**, and the **document
  outline** (`documentSymbol`);
- **hover**: a declaration's signature and doc comment, an expression's
  type (an alias with what it stands for), or a translated message's
  text.

It is **not** responsible for:

- any analysis: names, types, definitions, references, symbols, and
  hover text all come from `skate-semantics`' `Analysis` (`definition_at`,
  `references`, `symbols`, `item_at`, `type_at`, `message_at`);
- the layout: [`skate-format`](../skate-format/README.md);
- lints: [`skate-lint`](../skate-lint/README.md);
- editor integration: the extensions in `editors/vscode/` and
  `editors/zed/` start `skate lsp`, and syntax highlighting comes from
  `editors/tree-sitter-skate/`, not from this server;
- the other checks of `skate check`: this server doesn't report on
  layout (F0001), on `skate.toml` and its checks against the code, or on
  the examples in doc comments. See
  [`skate-check`](../skate-check/README.md).

## Place in the system

The server runs only the first two stages of the pipeline (parse with
`skate-syntax`, check with `skate-semantics`). Its input is LSP messages
on stdin. Its output is LSP messages on stdout, and logs and fatal
errors on stderr.

- **Depends on:**
  - `skate-semantics`: `Project::discover`, `Program`
    (`load_with_overlays`, `add_file`), `analyze`, `Analysis`, `DefKind`;
  - `skate-syntax`: parsing the document for its syntax errors;
  - `skate-lint`: lints for a valid project;
  - `skate-format`: formatting;
  - `skate-diagnostics`: `Diagnostic`, `FileId`, `Level`, converted to
    the protocol's types;
  - `lsp-server` (the connection and message loop), `lsp-types`
    (pinned to `=0.97`), `serde_json`, `clap` (only `--help` and
    `--version`).
  - `skate-cli` is listed in `Cargo.toml` but not used: an editor reads
    the output, not a person at a terminal.
- **Called by:** editors, as `skate lsp` through the
  [`skate`](../skate/README.md) dispatcher: the VS Code extension
  (`editors/vscode/`, whose setting names the `skate` program it runs)
  and the Zed extension (`editors/zed/`). No crate links to it.

## Important pieces

1. **`src/main.rs`**, top to bottom:
   - `main` opens `Connection::stdio()` and runs `run`.
   - `capabilities`: full text sync, formatting, definition, hover,
     references, document symbols. Add a capability here when adding a
     request.
   - `run`: the initialize handshake, then the message loop:
     requests go to `Server::request`, notifications to
     `Server::notification`, shutdown is handled by `lsp-server`.
   - `Server`: just `documents`, open texts by canonical path.
   - `Snapshot` and `Server::snapshot`: the main part. For a path,
     `snapshot` finds the project (`Project::discover`) and loads it
     with every open document as an overlay. If there is no project, it
     builds a one-file `Program`. It maps each `FileId` to its path on
     disk, for message files too, so that go to definition can open a
     `.mf2`. Then it analyses the program and collects the document's
     diagnostics: its syntax errors, the analysis's diagnostics in this
     file, and, if no file has an error, its lints.
   - `Server::notification`: `didOpen`, `didChange` (full sync: the last
     change is the whole text), `didClose`; after an open or a change,
     it publishes the diagnostics of **every** open document again,
     because a change in one file can affect names in another.
   - `Server::request` dispatches to `formatting`, `definition`,
     `hover`, `references`, and `symbols`; anything else is
     `MethodNotFound`.
2. **`src/convert.rs`**: between Skate and the protocol.
   - `LineIndex`: byte offsets ↔ LSP positions, which count lines and
     **UTF-16 code units**.
   - `path` / `uri`: `file:` URIs ↔ canonical paths, with
     percent-decoding and -encoding.
   - `diagnostic`: notes and help messages are appended to the message,
     secondary labels become related information, levels map to
     error / warning / hint, and the code is kept.

## Change recipes

**Add a request** (completion, rename, code actions, …).

1. If the answer needs new knowledge of the program, add a query to
   `skate-semantics`' `Analysis` beside `definition_at` and `type_at`,
   with its own tests there.
2. Add the capability in `capabilities`, an arm in `Server::request`
   using the method's `lsp_types::request::…::METHOD`, and a method on
   `Server` that parses the params, calls `Server::locate` for a
   position, and converts ranges with `LineIndex` and `Server::location`.
3. Add a test in `tests/lsp.rs` that drives the binary as an editor
   would and checks the answer against one written by hand.
4. Describe it in `docs/<minor>/tools/editors.md` and add a `CHANGELOG.md`
   line.

**Offer a diagnostic's fix as a code action.** Currently,
`convert::diagnostic` puts help in the message text. Its comment says
the edits "come later as code actions". That needs the
`codeActionProvider` capability, a request handler that re-runs
`Server::snapshot` and turns `Help::edits` into `TextEdit`s with
`LineIndex`, and a rule for each `Applicability`: offer `Mechanical` and
`NeedsReview`, but never an unchanged `HasPlaceholders`.

**Report more of what `skate check` reports.** Add it to
`Server::snapshot`'s `diagnostics`, and keep only those whose primary
span is in the document's file (`here`), because diagnostics are
published for each document.

## Testing it

- **`tests/lsp.rs`**: starts the real `skate-lsp` binary, writes
  `Content-Length`-framed JSON-RPC to its stdin and reads its stdout, in
  a temporary project. Tests: diagnostics, formatting, definition, and
  symbols together; a file outside the source folder checked on its own;
  hover on doc comments, unions, and aliases; a message's text and its
  definition in the message file. The test waits up to 10 seconds for each
  answer (`recv_timeout`).
- **Unit tests** in `src/convert.rs`: UTF-16 positions and URI round
  trips.

```sh
cargo nextest run -p skate-lsp
cargo nextest run -p skate-lsp --test lsp
```

Because of the 10-second wait, `.config/nextest.toml` runs the tests
that use every core alone. When they ran at the same time as these
tests, an answer from the language server came too late. There are no
snapshots, corpus folders, fuzz targets, or benches.

## Invariants and gotchas

- **stdout is the protocol.** Never print to it; logs and errors go to
  stderr (`main` prints a fatal error there as `skate lsp: …`).
- **Every request re-analyses.** `Server::snapshot` loads and analyses
  the whole project for each publish, hover, definition, reference, and
  outline request; the server caches nothing. A change publishes
  diagnostics for every open document, so one keystroke needs one
  analysis for each open file. This is fast enough because
  `skate-semantics` keeps the standard library's own analysis between
  calls. If the analysis gets slower, users notice it here first.
- **Positions are UTF-16 code units** in the protocol and byte offsets
  in Skate. Always convert them with `LineIndex`.
  `skate_diagnostics::Position` counts characters and is the wrong unit
  here.
- **Paths are canonicalised** (`convert::path`), and the open-document
  map, the overlays, and the `FileId` → path map all use canonical paths.
  A path that isn't canonical won't match its overlay.
- **Lints need a valid program**, as in `skate check`: they're added
  only when no diagnostic anywhere in the program is an error, and
  only inside a project.
- **A file that belongs to no project gets only syntax errors.** The
  server loads it as a one-file program and analyses it, so hover and
  definition still work inside it. But `Server::snapshot` publishes the
  analysis's diagnostics only when there's a project. `skate check` also
  checks only the syntax of such a file.
- **The module comment in `src/main.rs` lists the features without
  hover**, though hover is implemented. `capabilities` is the correct
  list.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-check/README.md`](../skate-check/README.md): the command
  line's checks, which include all of the editor's.
- [`../skate-format/README.md`](../skate-format/README.md) and
  [`../skate-lint/README.md`](../skate-lint/README.md): formatting and
  lints.
- [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  the diagnostic type converted here.
- `docs/<minor>/tools/editors.md`:
  installing the editor extensions and troubleshooting them.
