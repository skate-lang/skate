# skate-format

The Skate formatter. The format stage of `skate check` and the language
server use it.

## What it's for

Skate has one format and no formatter settings, like gofmt. So every
file has the same style, and a change to code never includes unrelated
reformatting. This crate turns `.sk8` text into that format.
`format(text)` parses the text, builds a pretty-printing document from
the syntax tree, and prints it at a width of 100 columns with four-space
indents.

It also provides:

- `unformatted`, the F0001 diagnostic, which the format stage of `skate
  check` reports for a file that isn't in the standard formatting;
- `meaning`, a description of what a file means that ignores the
  formatter's allowed rewrites, so that tests and the fuzzer can assert
  that formatting never changed a program;
- `doc`, the small document language and printer it's built on.

It is **not** responsible for:

- parsing or reporting syntax errors: `skate-syntax` parses, and a file
  with syntax errors is refused (`Err` with the errors) for the caller
  to report;
- deciding when to format or writing files: `skate-check`'s
  `src/stage/format.rs` (check, and `--write`) and `skate-lsp`'s
  `formatting` request do that;
- fixing code: the formatter never changes what code means, and
  [`skate-fix`](../skate-fix/README.md) applies safe fixes.

## Place in the system

The formatter needs only the pipeline's first stage. `skate-syntax`
parses the text to a lossless `rowan` tree, and the formatter writes
text from the tree. It doesn't need names or types, so it runs on files
with type errors.

- **Depends on:** `skate-syntax` (the parser, `SyntaxKind`,
  `SyntaxNode`, `names::normalized`, `trimmed_range`),
  `skate-diagnostics` (to build F0001), `rowan` (tree types), and
  `unicode-width` (a line is measured in the columns it takes on
  screen).
- **Called by:**
  - `skate-check`: `src/stage/format.rs` calls `unformatted` to report
    and `format` under `--write`;
  - `skate-lsp`: the `textDocument/formatting` request;
  - `skate-doc`: formats the `import …` line at the top of a page;
  - tests: `skate-explain`'s error index test (F0001's examples),
    `skate-conformance`'s `features.rs` (every feature case is already
    formatted) and `normalization.rs`, `skate-program`'s
    `tests/natives.rs`;
  - the `format` fuzz target in `fuzz/fuzz_targets/format.rs`.

## Important pieces

Read in this order:

1. **`src/lib.rs`**: `format`, `unformatted`, and `first_difference`.
   `format` asserts that every comment was printed exactly once, trims
   trailing whitespace, and ends a non-empty file with one newline.
2. **`src/doc.rs`**: the document language, in the style of Wadler's
   "prettier printer". `Doc` has `Text`, `Line` (space or newline),
   `SoftLine`, `HardLine`, `FreshLine` (a newline unless the line is
   only indentation, for comments), `Group` (flat if it fits, else
   broken), `Indent`, `IfBreak` (trailing commas), `LineSuffix`
   (trailing comments), `ArrowBody` (a lambda body after `=>`),
   `MayEndLine`, `HugLast` (a call whose last record or array argument
   breaks inside, `send(url, {`), and `Concat`. `print` is the printer; `fits` and `flat_width` decide
   whether a group fits; `columns` measures display width. `WIDTH` is
   100, `INDENT` is 4.
3. **`src/format.rs`**: syntax tree to `Doc`.
   - `Formatter::new` walks every token first and attaches each comment
     to a token: leading comments on their own lines, one trailing
     comment on the same line, and whether blank lines surround them.
   - `Formatter::tok` (and `tok_as`, `skip`) is the only way to emit a
     token. It emits the token's comments too, so every comment is
     printed exactly once.
   - `Formatter::node` is the dispatch: one arm per `SyntaxKind`, each
     calling a method (`list`, `block`, `lambda`, `bin_expr`,
     `match_expr`, `chain`, `union_type`, …). A kind with no arm goes to
     `tight`, which puts parts next to each other.
   - `template`/`verbatim`: template literals are printed exactly as
     written, except for the label.
   - Helpers shared with `meaning`: `lone_return_value`,
     `failure_argument`, `is_name_token`, `single_quoted`.
4. **`src/meaning.rs`**: `meaning(text)`, an S-expression of node kinds
   and significant tokens, with quote style, quotes on plain object
   keys, commas, `{ return x; }` lambda bodies, `return failure(x)`, and
   names' spelling (composed, NFC) normalised. It's here and not in a
   test because the tests of two corpora use it.
5. **`src/tests.rs`**: worth reading as a specification of the formatting
   (single quotes, list breaking with trailing commas, arrow bodies,
   method chains, hugging, comments in awkward places).

The formatter also makes these changes, beyond whitespace. `rewrites` in
`src/tests.rs` tests them:

- `"…"` becomes `'…'`;
- quotes on object keys that are plain names are removed;
- a trailing comma is added to a list on several lines, and removed from
  a list on one line;
- `(x) => { return x; }` becomes `(x) => x`;
- `return failure(e)` becomes `fail e`;
- the space between a template's label and its backtick is removed;
- a leading byte order mark is removed;
- names are written composed (NFC), and an emoji name with its variation
  selector.

## Change recipes

**Format a new syntax kind.** When `skate-syntax` gains a node kind:

1. decide whether `tight` (the fallback in `Formatter::node`) or
   `spaced` is right; if not, add an arm to `Formatter::node` and a
   method for it, emitting every token through `tok`/`skip`;
2. if the formatter rewrites anything inside it, add the same rewrite to
   `meaning`, or the meaning tests and the fuzzer will fail, as they
   should;
3. add a unit test in `src/tests.rs` with the input and the expected
   output written by hand;
4. if the kind appears in `corpus/ok/*.sk8`, run `make bless` and read
   the changed snapshots in `src/snapshots/`;
5. every feature case in `corpus/features/` must already be in the
   formatter's formatting (`skate-conformance`'s
   `the_formatter_leaves_every_case_as_it_found_it`), so format the new
   feature's cases with `skate check --write`.

**Change a formatting rule.** Edit the method in `src/format.rs` (or the
printer in `src/doc.rs` for a rule about fitting). Add a test that also
shows a similar case that must not change, as the existing tests do.
Then run the whole suite: tests check the formatting of `corpus/ok` and of
every feature case, and the pre-commit hook runs `skate-check --no-lint`
on every staged `.sk8` file. Reformat the files whose formatting changes:
run `skate check --write` on the affected folders, `examples/` and
`packages/` included. Add a `CHANGELOG.md` line, because every project's
`skate check` will report F0001 until the project is reformatted.

**Add an allowed rewrite.** Implement it in `src/format.rs`, then make
`meaning` normalise it (a shared helper in `format.rs`, as
`failure_argument` is), add a line to `rewrites`, and describe it in
the language docs where the rewritten construct is described (for
example, `docs/<minor>/language/syntax.md` says the formatter writes `'`).

## Testing it

- **Unit tests** in `src/tests.rs`, written by hand, plus two that run
  over every `corpus/ok/*.sk8` with `insta::glob!`:
  `every_corpus_file_is_stable_and_keeps_its_comments` (idempotent,
  comments preserved, snapshot in `src/snapshots/`) and
  `formatting_never_changes_meaning`.
- **`skate-conformance`'s `tests/features.rs`**
  (`the_formatter_leaves_every_case_as_it_found_it`): every case in
  `corpus/features/` is in the standard formatting, means the same after
  formatting, and doesn't change in a second pass. The test skips cases
  with parse errors.
- **`skate-check`'s `tests/format.rs`**: F0001 end to end, `--write`,
  and `the_corpus_is_formatted` over `corpus/ok`.
- **Fuzzing**: `make fuzz FUZZ=format` runs `fuzz/fuzz_targets/format.rs`
  (never panics, idempotent, meaning preserved), seeded from every
  `.sk8` file in `corpus/`.

```sh
cargo nextest run -p skate-format
cargo nextest run -p skate-check --test format
make bless          # rewrites the corpus snapshots; then read git diff
```

## Invariants and gotchas

- **Idempotent in one pass.** `format(format(x)) == format(x)`, checked
  by the unit tests, the feature corpus, and the fuzzer. If the formatting
  changes again in a second pass, that's a bug.
- **Meaning is preserved, as `meaning` defines it.** If `meaning`
  doesn't ignore a rewrite, the tests fail. When you make `meaning`
  ignore one, you state that the rewrite is safe.
- **Every comment exactly once.** `format` asserts it
  (`all_comments_emitted`), so a method that drops a token without
  `skip` panics rather than losing a comment.
- **A file with syntax errors is never formatted.** `format` returns
  `Err`, `unformatted` returns `None`, and `skate check --write` leaves
  the file alone and reports the syntax error.
- **Template literals are verbatim.** Their text is the program's
  output (HTML, SQL), so reflowing it would change behaviour.
- **Width is display width.** A Han character or a wide emoji is two
  columns, a combining accent none (`columns` in `src/doc.rs`), the
  same measure `skate-diagnostics` uses for underlines.
- **No settings, deliberately.** Don't add an option. With a second
  layout, files would look different from project to project.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-check/README.md`](../skate-check/README.md): the format
  stage and `--write`.
- [`../skate-lsp/README.md`](../skate-lsp/README.md): formatting in the
  editor.
- `docs/<minor>/tools/check.md`: the
  stages of `skate check`, as users read them.
- `docs/<minor>/language/syntax.md`
  and `docs/<minor>/language/names.md`:
  what the formatter writes for strings, commas, and names.
