# tree-sitter-skate

A [tree-sitter](https://tree-sitter.github.io/) grammar for Skate, used for
syntax highlighting and structure in Zed, Neovim and Helix.

It's deliberately more permissive than the real parser in
`crates/skate-syntax`: it only has to find the structure of valid code. The
shared corpus in `corpus/ok` must parse without errors.

## Working on the grammar

```sh
npm install                 # installs the tree-sitter CLI locally
npx tree-sitter generate    # regenerates src/parser.c from grammar.js
npx tree-sitter test        # runs test/corpus
npm run parse-corpus        # parses the shared corpus
```

The generated files in `src/` are committed, because editors build the
parser from them. Template text is scanned by `src/scanner.c`, so that
whitespace and `//` inside templates aren't taken for whitespace or
comments.

`queries/highlights.scm` and `queries/injections.scm` follow the common
capture names; SQL, HTML, and XML are injected into `sql`, `html`, and
`xml` templates, with interpolations left as Skate.

`queries/zed/` holds Zed's own queries: its injections (Zed needs a
different shape, see the comment in the file), brackets, indents, the
outline, scope overrides and text objects. The Zed extension in
`editors/zed` combines them with `queries/highlights.scm`.
