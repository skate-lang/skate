# Skate for Zed

A Zed extension for Skate: syntax highlighting (from the tree-sitter
grammar in `editors/tree-sitter-skate`), and live diagnostics, formatting
and go-to-definition from `skate lsp`.

## Installing for development

1. Install the Skate programs, so Zed can find `skate` on your `PATH`:
   `make && sudo make install` in the repository root (or set the path,
   see below).
2. Commit any grammar changes: Zed builds the grammar from a commit.
3. Run `make zed-dev`. It assembles the extension in `target/zed-extension`,
   with the grammar pointing at this checkout's current commit.
4. In Zed, run `zed: install dev extension` and pick
   `target/zed-extension`. Zed compiles the extension to WebAssembly and
   builds the grammar. It adds the `wasm32-wasip2` target through rustup
   but builds with whichever `cargo` is first on your `PATH`, so that must
   be rustup's: with Homebrew, a standalone `rust` formula ahead of
   rustup's tools fails with "can't find crate for `core`". Put
   `$(brew --prefix rustup)/bin` first on `PATH` and restart Zed.

After changing the grammar, the queries or the extension, repeat steps 2–4
(`zed: rebuild dev extension` isn't enough when the grammar's commit
changed).

SQL and HTML inside `sql` and `html` templates are highlighted only when
Zed's SQL and HTML extensions are installed.

## Settings

```json
{
  "languages": {
    "Skate": {
      "format_on_save": "on",
      "formatter": "language_server"
    }
  },
  "lsp": {
    "skate": {
      "binary": { "path": "/path/to/skate", "arguments": ["lsp"] }
    }
  }
}
```

`lsp.skate.binary` is optional: by default the extension runs `skate lsp`
from your `PATH`.

## Files

- `extension.toml`: the manifest. The grammar's `repository` and `rev`
  point at the public repository; `make zed-dev` replaces them in its copy.
- `src/lib.rs`: finds `skate` and starts `skate lsp`.
- `languages/skate/config.toml`: the language settings. The queries come
  from `editors/tree-sitter-skate/queries` (`highlights.scm` and
  everything in `queries/zed/`) when the extension is assembled.
- `assemble.sh`: assembles an installable copy (used by `make zed-dev`).
