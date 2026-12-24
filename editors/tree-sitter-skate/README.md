# tree-sitter-skate

A [tree-sitter](https://tree-sitter.github.io/) grammar for Skate, used for
syntax highlighting and structure in Zed, Neovim, and Helix.

It deliberately accepts more than the real parser in `crates/skate-syntax`,
because it only has to find the structure of valid code. The shared corpus
in `corpus/ok` must parse without errors.

## Working on the grammar

```sh
npm install                 # installs the tree-sitter CLI locally
npx tree-sitter generate    # regenerates src/parser.c from grammar.js
npx tree-sitter test        # runs test/corpus
npm run parse-corpus        # parses the shared corpus
```

The generated files in `src/` are committed, because editors build the
parser from them. `src/scanner.c` scans template text, so that
whitespace and `//` inside a template aren't read as Skate's own
whitespace and comments.

`queries/highlights.scm` and `queries/injections.scm` follow the common
capture names; SQL, HTML, and XML are injected into `sql`, `html`, and
`xml` templates, and interpolations stay Skate.

`queries/zed/` holds Zed's own queries: its injections (Zed needs a
different form; see the comment in the file), brackets, indents, the
outline, scope overrides, and text objects. The Zed extension in
`editors/zed` combines them with `queries/highlights.scm`.
