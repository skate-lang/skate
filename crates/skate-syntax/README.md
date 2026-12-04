# skate-syntax

Lexer, parser and lossless syntax tree for `.sk8` files.

## What it's for

`skate-syntax` turns the text of one `.sk8` file into a concrete syntax
tree and a list of syntax errors. The tree is lossless: every byte of
the input, whitespace and comments included, is in it, so the formatter
and the language server can rebuild the file from it exactly. A tree
always exists, even for broken code; errors go to a side list.

It also owns two rules every later stage relies on: what a **name** may
hold and the one spelling names are compared in (`src/names.rs`), and
which comments are **doc comments** and what each documents
(`src/docs.rs`).

It is not responsible for:

- what names refer to, types, or any rule that needs more than one file
  or the standard library: that is `skate-semantics`;
- layout: the formatter is `skate-format`, which reads this tree;
- turning errors into rendered output: a `SyntaxError` becomes a
  `skate_diagnostics::Diagnostic` (`Parse::to_diagnostics`), and
  `skate-diagnostics` renders it.

## Place in the system

```
.sk8 text ──► skate-syntax ──► skate-semantics ──► skate-compile ──► skate-program / skate-vm
              (tree + errors)  (checked IR)        (bytecode)        (runs it)
```

- **In:** a `&str`, one file. **Out:** a `Parse` (a rowan green tree
  plus `Vec<SyntaxError>`), viewed through `SyntaxNode` or the typed
  `ast` wrappers.
- **Depends on** `skate-diagnostics` only, for the `Diagnostic`,
  `FileId`, `Span` and `Edit` a `SyntaxError` converts into. External
  crates: `rowan` (the tree), `unicode-ident` and
  `unicode-normalization` (the name rule).
- **Called by:**
  - `skate-semantics`, which parses every file of a program before
    checking it;
  - `skate-format` (the formatter), `skate-lint`, `skate-doc`,
    `skate-lsp`, `skate-check` (`skate check`), `skate-program` (which
    re-parses to report syntax errors before loading);
  - `skate-route`, for the name rule only (`names::emoji_at` and
    friends), since a route parameter is named as a Skate name is;
  - `skate-conformance` and the `parse` fuzz target in `fuzz/`;
  - `skate-explain`'s tests (a dev-dependency).

  So every `skate-<command>` program that reads source reaches it:
  `skate check`, `skate build`, `skate serve`, `skate test`, `skate run`,
  `skate doc` and the language server.

## Important pieces

Read them in this order.

1. **`src/lib.rs`** — the public surface: `parse`, `Parse`,
   `SyntaxKind`, `SyntaxNode`/`SyntaxToken`/`SyntaxElement`,
   `SyntaxError`/`Fix`, `LexedStr`, `byte_range` and `trimmed_range`,
   and the public modules `ast`, `docs` and `names`.
2. **`src/parse.rs`** — `parse(text)`: lex, run the grammar to a list
   of events, build the tree, then merge lexer and parser errors (a
   parse error at the same position as a lexer error is dropped as its
   consequence) and add stray doc-comment errors. In debug builds it
   asserts the tree reproduces the text. `Parse::debug_tree` and
   `Parse::debug_tree_without_ranges` are the dumps the snapshot tests
   use; the doc comment on the latter explains why tree snapshots leave
   ranges out.
3. **`skate.ungram`** — the shape of the tree, in ungrammar notation.
   It says what nodes contain, not how they're parsed, and may allow
   more than the language does. It is the source of the node kinds and
   the typed AST.
4. **`tests/sourcegen.rs`** — the generator. It holds the token tables
   (`PUNCTUATION`, `KEYWORDS`, `RESERVED`, `TOKENS`) and writes
   `src/generated/kinds.rs` and `src/generated/ast.rs` from them and
   `skate.ungram`. As a test, it fails when the committed files are
   out of date.
5. **`src/kind.rs`** — the `syntax_kinds!` macro the generated list
   feeds: the `SyntaxKind` enum, `fixed_text`, `is_keyword`,
   `is_reserved`, `from_word`, `is_node`, and the table
   `SyntaxKind::NODES` that coverage is measured against. Hand-written
   helpers `is_trivia`, `is_type` and `is_declaration_pattern` follow.
6. **`src/lexer/mod.rs`** — `LexedStr`: every byte in exactly one
   token. The lexer has no context (keywords are always keyword tokens)
   except inside template literals, where it keeps a stack of modes.
   `lexer/brackets.rs` pairs brackets after lexing so the parser can
   look past a balanced group in one step; `lexer/hidden.rs` refuses
   direction controls, control characters and invisible characters
   (E0017, E0018). `lexer/unicode.rs` is generated.
7. **`src/parser/mod.rs`** — the `Parser`: it sees only non-trivia
   tokens, opens a `Marker` where a node starts and completes it with
   a kind, and `CompletedMarker::precede` wraps an already-parsed node
   (how `a + b` wraps `a`). At most one error is kept per position.
   `parser/event.rs` is the flat event list.
8. **`src/parser/grammar/`** — one function per node kind:
   `items.rs` (the file, statements, declarations; `source_file` is the
   entry), `expressions.rs` (a Pratt parser; its module comment is the
   precedence table), `types.rs`, `patterns.rs`. `grammar/mod.rs` states
   the conventions: a rule named after a node is only called when the
   current token can start it, `opt_` rules may parse nothing, and every
   loop consumes a token or stops.
9. **`src/builder.rs`** — turns events plus tokens into the rowan tree,
   putting trivia back. It attaches a comment above (or trailing on the
   same line as) a declaration, statement, field, `match` arm and so on
   to that node, so the formatter keeps them together.
10. **`src/error.rs`** — `SyntaxError` (code, message, label, secondary
    labels, notes, help, `fixes`) and `Fix` (a list of edits plus an
    applicability), converted to a `Diagnostic` once the file is known.
11. **`src/names.rs`** — the name rule: `XID_Start`/`XID_Continue`
    minus invisible characters (E0018) and compatibility forms (E0019),
    compared in NFC through `normalized`; or a name made only of emoji
    (`is_emoji_name`, `emoji_at`). `names/emoji.rs` is generated.
12. **`src/docs.rs`** — `doc_comments` finds every `///` and `//!` and
    what it documents (`DocTarget`); `stray_errors` reports a block that
    documents nothing.
13. **`src/tree.rs`** and **`src/ast/mod.rs`** — the rowan language
    type and aliases, and the generated typed views (each accessor
    returns `None` when a part is missing).

`examples/tree.rs` prints a file's tree:
`cargo run -p skate-syntax --example tree -- file.sk8`.

## Change recipes

### Add a syntax form (a new node kind)

1. Add the node to `skate.ungram`.
2. Regenerate: `UPDATE_GENERATED=1 cargo test -p skate-syntax --test sourcegen`.
   Commit `src/generated/kinds.rs` and `src/generated/ast.rs` with it.
3. Parse it in the right file under `src/parser/grammar/`. If it should
   carry comments, add it to `attaches_comments` in `src/builder.rs`.
4. Add a formatted example to a file in `corpus/ok/` (parses cleanly,
   tree snapshotted) and, for a mistake people will make, a file in
   `corpus/err/`.
5. Teach `skate-semantics` to check and lower it, `skate-compile` to
   emit what it lowers to, and `skate-format` to lay it out.
6. Add a feature case in `corpus/features/<feature>/` that runs it.
   This is required, not optional: `skate-conformance`'s coverage test
   fails for any `SyntaxKind::NODES` entry no feature case reaches.
7. Update the editor grammars, which read the same feature corpus:
   `editors/tree-sitter-skate` (`make grammar`) and `editors/prism`
   (`make prism`).
8. Document it in `docs/<minor>/language/` and add a line to
   `CHANGELOG.md`.

### Add a keyword or reserved word

Add it to `KEYWORDS` or `RESERVED` in `tests/sourcegen.rs` and
regenerate as above. A reserved word exists so the parser can explain
the Skate equivalent; give it an explanation where the parser meets it
(`corpus/err/reserved_names.sk8` and `habit_words.sk8` show the style).
The Prism grammar's test checks every keyword in the lexer's table is
highlighted, so update `editors/prism` too, and
`docs/<minor>/language/keywords.md`.

### Add a parser diagnostic

1. Push a `SyntaxError` from the grammar rule (see `error.rs` for the
   fields). Lead with the fix, and give a `Fix` with edits when the fix
   is mechanical.
2. Write its catalogue page,
   `crates/skate-diagnostics/codes/E0xxx.md`, with a **Wrong** and a
   **Right** example: `skate-explain`'s catalogue test runs both.
3. Cover it with a file in `corpus/err/` (snapshot) and, where it
   belongs to a feature, a `rejects/` case under that feature in
   `corpus/features/` with `// expect: error E0xxx`. Parser codes are
   `E00xx` and `E01xx`; the conformance harness uses that to know the
   case won't parse cleanly.
4. `skate-conformance`'s `suggestions` test applies every fix and
   checks it removes the diagnostic without adding a parse error.

### Change the Unicode tables

`src/lexer/unicode.rs` and `src/names/emoji.rs` are generated by
`tools/unicode-tables.py`; don't edit them.

## Testing it

```sh
cargo nextest run -p skate-syntax                    # everything here
cargo nextest run -p skate-syntax --test corpus      # the corpus harness
```

- **`tests/corpus.rs`** reads the shared corpus at the repository root:
  - `corpus/ok/*.sk8` must parse with no errors; each tree is
    snapshotted without ranges
    (`tests/snapshots/corpus__ok_files_parse_cleanly@<file>.snap`).
  - `corpus/err/*.sk8` have their rendered diagnostics plus the tree
    *with* ranges snapshotted (`corpus__err_files_report_their_mistakes@…`).
    Each intended mistake should produce exactly one diagnostic.
  - `never_gets_stuck_on_garbage` parses 20,000 generated jumbles: no
    panic, no stuck parser, and the tree reproduces the input.
  - Hand-written assertions for single behaviours (`>=` after a type
    argument list, the `for (i, x in …)` and C-style `for` messages).
- **`tests/sourcegen.rs`** fails when the generated files are stale.
- **Unit tests** in `src/lexer/tests.rs` (the lexer, including the
  variations of `corpus/features/hidden_characters` and
  `corpus/features/emoji_names` that can't be written as formatted
  cases), `src/names.rs`, `src/docs.rs` and `src/kind.rs`.
- **Other crates' harnesses read this crate's output.** The feature
  corpus's `tree.snap` beside each case is written by
  `skate-conformance` (`tests/features.rs`, `cases_parse_to_their_tree`),
  not here; a change to how something parses shows up there too.
  `skate-format`'s tests run every `corpus/ok/` file through the
  formatter, and `skate-conformance` runs it over every feature case.
- **Snapshots:** `make bless` rewrites all of them; `git diff` is the
  review. Read every tree you accept.
- **Fuzzing:** `fuzz/fuzz_targets/parse.rs` (`make fuzz FUZZ=parse`)
  checks the parser never panics, the tree is lossless, and every error
  range, secondary label and fix lands inside the text on character
  boundaries. `make fuzz` seeds it from every `.sk8` in `corpus/`.

## Invariants and gotchas

- **The tree must reproduce the source byte for byte.** `parse`
  asserts it in debug builds; the garbage test and the fuzzer check it.
  A grammar rule that drops or duplicates a token breaks the formatter
  and the language server.
- **Every loop in a grammar rule must consume a token or stop.** The
  parser counts steps without progress and panics past `STEP_LIMIT`
  (`src/parser/mod.rs`), which is a bug in a rule, not in the input.
- **One error per position** (`Parser::error_starts`), and lexer errors
  win over parser errors at the same position (`src/parse.rs`). A
  second diagnostic at a spot is silently dropped, so don't rely on
  reporting two things at one offset.
- **Keywords are always keyword tokens.** The parser accepts them in
  member, key and field positions (`routes.match`, `{ class: 'card' }`);
  a rule that wants a name there has to accept the keyword kinds too.
- **The tree keeps names as written.** Anything that compares names
  must go through `names::normalized` (NFC). `skate-conformance`'s
  `normalization` test runs the whole feature corpus decomposed to
  catch a reader that doesn't.
- **`>=` after a type argument list is split by the parser** into `>`
  and `=` (`Event::Part` in `parser/event.rs`, `Parser::parts`); the
  lexer can't know. See `a_type_argument_list_closes_before_an_equals_sign`.
- **Generated files:** `src/generated/*`, `src/lexer/unicode.rs` and
  `src/names/emoji.rs` are never edited by hand.
- **The analysis doesn't report syntax errors.** `skate-semantics`
  parses files but leaves syntax errors to this crate's diagnostics, so
  every caller that reports problems collects both (for example
  `skate_conformance::gather_problems`, `skate-program`'s `find_errors`).

## See also

- [`../README.md`](../README.md) — the crates map.
- [`../skate-semantics/README.md`](../skate-semantics/README.md) — the
  next stage.
- [`../skate-conformance/README.md`](../skate-conformance/README.md) —
  the feature corpus and its coverage gates.
- [`../../corpus/features/README.md`](../../corpus/features/README.md)
  — how a feature case is written.
- User-facing docs: [syntax](../../docs/0.4/language/syntax.md),
  [names](../../docs/0.4/language/names.md),
  [keywords](../../docs/0.4/language/keywords.md),
  [doc comments](../../docs/0.4/language/doc-comments.md).
