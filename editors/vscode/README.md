# Skate for VS Code

A VS Code extension for Skate: syntax highlighting (from a TextMate
grammar, including SQL and HTML inside `sql` and `html` templates), and
live diagnostics, formatting and go-to-definition from `skate lsp`.

## Installing

1. Install the Skate programs, so the extension can find `skate` on your
   `PATH`: `make && sudo make install` in the repository root (or set the
   path, see below).
2. Build the extension in this directory (`editors/vscode`):

   ```sh
   npm install
   npm run package
   ```

   This writes `skate-0.1.0.vsix`.
3. Install it:

   ```sh
   code --install-extension skate-0.1.0.vsix
   ```

   or run `Extensions: Install from VSIX...` in VS Code.

After changing the extension, repeat steps 2 and 3 and run
`Developer: Reload Window`.

Highlighting works without `skate`. When the extension can't find it, it
says so once and offers to open the settings.

## Settings

```json
{
  "[skate]": {
    "editor.formatOnSave": true
  },
  "skate.path": "/path/to/skate",
  "skate.trace.server": "off"
}
```

- `editor.formatOnSave` formats with `skate lsp` (the same as `skate fmt`)
  on every save. It's off by default, as for every language in VS Code.
- `skate.path` is optional: by default the extension runs `skate lsp` from
  your `PATH`. VS Code started from the Dock or a launcher reads `PATH`
  from your login shell, so `~/.local/bin` set there works too.
- `skate.trace.server` (`off`, `messages` or `verbose`) logs the messages
  between VS Code and the server in the "Skate" output channel.

## Templates

`sql` and `html` templates are highlighted as SQL and HTML, using the SQL
and HTML grammars that ship with VS Code, so nothing else needs
installing. Holes (`{expr}`) are highlighted as Skate, also inside SQL
strings and HTML attribute values; placeholders (`{$name}`) and escapes
(`` \` ``, `\{`, `\\`) have their own colours. Bare backticks and any other
label are text templates.

## Development

- `npm test` type-checks the extension and runs the grammar tests in
  `test/grammar` with `vscode-tmgrammar-test`. Each test file is Skate
  code with `^` lines asserting the scopes of the line above. The files
  end in `.sk8test`, not `.sk8`, because they aren't all valid Skate (the
  commit hook checks `.sk8` files). The SQL and HTML grammars for the
  tests come from the `tm-grammars` package.
- `Developer: Inspect Editor Tokens and Scopes` shows the scopes under the
  cursor in VS Code.
- To try changes without packaging, run `npm run compile` and then
  `code --extensionDevelopmentPath="$PWD"`, which opens a window with this
  copy of the extension loaded.

## Files

- `package.json`: the manifest (language, grammar, settings).
- `syntaxes/skate.tmLanguage.json`: the TextMate grammar, written by hand.
  The token set follows the tree-sitter grammar in
  `editors/tree-sitter-skate`.
- `language-configuration.json`: comments, brackets, auto-closing pairs
  and indentation.
- `src/extension.ts`: finds `skate` and starts `skate lsp` with
  `vscode-languageclient`. It's bundled into `out/extension.js` with
  esbuild.
