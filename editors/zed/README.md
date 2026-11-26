# Skate for Zed

A Zed extension for Skate: syntax highlighting (from the tree-sitter
grammar in `editors/tree-sitter-skate`), and live diagnostics, formatting
and go-to-definition from `skate lsp`.

Installing it and its settings: [`docs/0.4/tools/editors.md`](../../docs/0.4/tools/editors.md).

## Development

`make zed-dev` assembles an installable copy in `target/zed-extension`,
with the grammar pinned to this checkout's current commit: commit grammar
changes first. After changing the grammar, the queries or the extension,
run it again and `zed: install dev extension` again
(`zed: rebuild dev extension` isn't enough when the grammar's commit
changed).

## Files

- `extension.toml`: the manifest. The grammar's `repository` and `rev`
  point at the public repository; `make zed-dev` replaces them in its copy.
- `src/lib.rs`: finds `skate` and starts `skate lsp`.
- `languages/skate/config.toml`: the language settings. The queries come
  from `editors/tree-sitter-skate/queries` (`highlights.scm` and
  everything in `queries/zed/`) when the extension is assembled.
- `assemble.sh`: assembles an installable copy (used by `make zed-dev`).
