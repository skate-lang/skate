# Editor support

Skate has extensions for **Zed** and **VS Code**. Both give syntax
highlighting (including SQL and HTML inside `sql` and `html` templates)
and, through the language server `skate lsp`, live diagnostics,
formatting, hover and go-to-definition.

Neither extension is published yet: you build and install it from this
repository.

## Install the Skate programs {#install}

The extensions start the language server by running `skate lsp`, so
install the programs first, from the repository root:

```sh
make && sudo make install          # into /usr/local/bin
make && make install PREFIX=~/.local   # or into ~/.local/bin
```

Highlighting works without them; diagnostics and formatting don't. If
`skate` isn't on the editor's `PATH`, give its path in the settings
(below).

## Zed {#zed}

1. **Use rustup's Rust.** Zed compiles the extension to WebAssembly with
   whichever `cargo` is first on your `PATH`, and that must be rustup's.
   With Homebrew, a standalone `rust` formula ahead of rustup's tools fails
   with "can't find crate for `core`": put `$(brew --prefix rustup)/bin`
   first on `PATH` and restart Zed.
2. **Build the extension:** `make zed-dev` in the repository root. It
   assembles the extension in `target/zed-extension`, with the grammar
   taken from this checkout's **current commit** (Zed builds grammars from
   a commit, so commit any grammar changes first).
3. **Install it:** in Zed, run `zed: install dev extension` and pick
   `target/zed-extension`.

For SQL and HTML highlighting inside templates, also install Zed's SQL and
HTML extensions (from `zed: extensions`).

Settings (`zed: open settings`):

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

## VS Code {#vscode}

1. **Build the extension**, in `editors/vscode`:

   ```sh
   npm install
   npm run package
   ```

   This writes `skate-0.5.0.vsix`: the extension carries the version of
   the Skate it comes with.
2. **Install it:** `code --install-extension skate-0.5.0.vsix`, or run
   `Extensions: Install from VSIX...` in VS Code.

SQL and HTML inside templates use the grammars that ship with VS Code, so
nothing else is needed.

Settings (`Preferences: Open User Settings (JSON)`):

```json
{
  "[skate]": {
    "editor.formatOnSave": true
  },
  "skate.path": "/path/to/skate",
  "skate.trace.server": "off"
}
```

- `editor.formatOnSave` formats with `skate lsp` (the same formatter as `skate check --write`)
  on save. It's off by default, as for every language in VS Code.
- `skate.path` is optional: by default the extension runs `skate lsp` from
  your `PATH`. VS Code started from the Dock or a launcher reads `PATH`
  from your login shell, so `~/.local/bin` set there works too.
- `skate.trace.server` (`off`, `messages` or `verbose`) logs the messages
  between VS Code and the server in the "Skate" output channel.

## Keeping them up to date {#updating}

The extensions don't update themselves. After pulling changes to Skate:

- **The language server:** `make && sudo make install` again (the editors
  pick up the new `skate` the next time they start the server; restart the
  editor or reload the window).
- **Zed:** `make zed-dev`, then `zed: install dev extension` again.
  `zed: rebuild dev extension` isn't enough when the grammar has changed,
  because the grammar is pinned to the commit `make zed-dev` was run at.
- **VS Code:** `npm run package` and install the new `.vsix`, then
  `Developer: Reload Window`.

## Troubleshooting {#troubleshooting}

- **Highlighting stops partway through a file**, and the rest is one
  colour (only names the language server colours stand out): the
  extension's grammar is older than the language, so it can't parse newer
  syntax and gives up. Rebuild and reinstall the extension (section 4).
  To check which commit Zed's grammar is from, look at `rev` in
  `~/Library/Application Support/Zed/extensions/installed/skate/extension.toml`
  (macOS).
- **No diagnostics or formatting:** the editor can't find `skate`. Check
  `skate --version` in a terminal, then set the path in the settings above.
  VS Code says so once and offers to open the settings; in Zed, look at
  `zed: open log`.
- **Zed fails to build the extension** with "can't find crate for `core`":
  see step 1 under Zed.

Working on the extensions themselves: see `editors/zed/README.md`,
`editors/vscode/README.md` and `editors/tree-sitter-skate/README.md`.
