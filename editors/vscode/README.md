# Skate for VS Code

A VS Code extension for Skate: syntax highlighting (from a TextMate
grammar, including SQL, HTML, and XML inside `sql`, `html`, and `xml`
templates), and live diagnostics, formatting, and go-to-definition from
`skate lsp`.

To install and configure it, see [`docs/0.6/tools/editors.md`](../../docs/0.6/tools/editors.md).

Highlighting works without `skate`. If the extension can't find `skate`,
it says so once and offers to open the settings.

## Templates

`sql`, `html`, and `xml` templates are highlighted as SQL, HTML, and XML,
using the grammars that come with VS Code, so you don't have to install
anything else. Interpolations (`{expr}`) are highlighted as Skate, also
inside SQL strings and HTML and XML attribute values; placeholders
(`{$name}`) and escapes (`` \` ``, `\{`, `\\`) have their own colours. A
template with no label, or with any other label, is a text template.

## Development

- `npm test` type-checks the extension and runs the grammar tests in
  `test/grammar` with `vscode-tmgrammar-test`. Each test file is Skate
  code with `^` lines asserting the scopes of the line above. The files
  end in `.sk8test`, not `.sk8`, because they aren't all valid Skate (the
  commit hook checks `.sk8` files). The SQL, HTML, and XML grammars for
  the tests come from the `tm-grammars` package.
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
- `language-configuration.json`: comments, brackets, auto-closing pairs,
  and indentation.
- `src/extension.ts`: finds `skate` and starts `skate lsp` with
  `vscode-languageclient`. It's bundled into `out/extension.js` with
  esbuild.
