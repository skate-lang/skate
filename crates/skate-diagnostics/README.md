# skate-diagnostics

The diagnostic type that every stage and tool shares, with its human and
JSON renderings, and the error index that `skate explain` shows.

## What it's for

Every error, warning, and notice that Skate reports is one `Diagnostic`,
from the lexer's to the server's refusal of a `skate.toml`. A
`Diagnostic` has a level, a stable code, a one-line message, labelled
source spans, notes, and help entries, which may contain concrete edits.
This crate defines that type, the source files and spans it points into,
and the two ways it is rendered: for people (`render_human`, in the
style of rustc) and for tools (`render_json`, a versioned public
interface).

It also holds the **error index**, `codes/`: one Markdown page per
code, embedded in the binary at build time. `skate explain` prints these
pages, and the human report names the command that shows them.

It is **not** responsible for:

- finding problems: each stage builds its own diagnostics
  (`skate-syntax`, `skate-semantics`, `skate-lint`, `skate-config`,
  `skate-format`'s F0001, and so on);
- deciding where output goes, colour, or `--quiet`: that's
  [`skate-cli`](../skate-cli/README.md)'s `Output` and `report`;
- applying suggested edits: [`skate-fix`](../skate-fix/README.md) does
  that for `Mechanical` ones;
- the editor's form: [`skate-lsp`](../skate-lsp/README.md) converts a
  `Diagnostic` into the protocol's in its `src/convert.rs`;
- checking the error index against the compiler: that's
  [`skate-explain`](../skate-explain/README.md)'s `tests/error_index.rs`.

## Place in the system

It depends on no workspace crate, and almost every crate depends on it.
Each stage of the pipeline reports through it: parse (`skate-syntax`) →
check and lower (`skate-semantics`) → emit bytecode (`skate-compile`) →
execute (`skate-program`/`skate-vm`). So do the other tools and the
server.

- **Depends on:** no workspace crate. External: `annotate-snippets`
  (the human renderer), `serde`/`serde_json` (the JSON),
  `unicode-width` (underlines as wide as an emoji shows).
- **Called by:** `skate-syntax`, `skate-semantics`, `skate-compile`,
  `skate-program`, `skate-runtime`, `skate-std`, `skate-config`,
  `skate-lock`, `skate-mf2`, `skate-format`, `skate-lint`, `skate-fix`,
  `skate-cli`, `skate-conformance`, and every program crate
  (`skate-check`, `skate-explain`, `skate-doc`, `skate-lsp`,
  `skate-init`, `skate-serve`, `skate-build`, `skate-run`,
  `skate-package`), plus the fuzz targets in `fuzz/`.
- The extra JSON documents have one caller each:
  `render_json_program` and `render_json_translations` are
  `skate-check`'s, `render_json_project` is `skate-init`'s.

## Important pieces

Read in this order:

1. **`src/lib.rs`**: the data model.
   - `Level` (`Notice` < `Warning` < `Error`) and `Level::name`.
   - `Diagnostic` and its builder: `Diagnostic::error`/`warning`/
     `notice`, then `.primary(span, …)`, `.secondary(span, …)`,
     `.note(…)`, `.help(…)` (advice, no edits), and
     `.suggest(message, edits, applicability)`.
   - `Label`, `Help`, `Edit` (`Edit::replace`, `Edit::insert`,
     `Edit::delete`).
   - `Applicability`: `Mechanical` (it keeps the code's meaning and is
     unambiguous; `skate check --write` applies it), `NeedsReview`
     (shown, never applied), `HasPlaceholders` (contains `PLACEHOLDER`,
     `…`, and so can't be applied as it stands).
2. **`src/source.rs`**: `Files` (a list of `SourceFile`s, each a
   display name and text), `FileId` (an index into one `Files`),
   `Span` (a file and a byte range), `Position` (1-based line and
   column, columns in characters), and `SourceFile::position` /
   `SourceFile::offset` converting between them.
3. **`src/json.rs`**: `render_json` and the module comment, which *is*
   the specification of the JSON shape: `schemaVersion`, then
   `diagnostics`, each with `level`, `code`, `message`, `labels`,
   `notes`, and `help`; spans with byte offsets and line/column. Also
   `SCHEMA_VERSION`, `BuiltProgram`, `StartedProject`, and the
   variants that add a `program`, `project`, or `translations` object
   beside the diagnostics.
4. **`src/human.rs`**: `render_human`. Two parts of it need an
   explanation. `merge_repeats` turns identical "unknown name" and "no
   such member" errors (the codes in `ONE_CAUSE`) into one report with a
   label at each place, in the human form only. The emoji-alignment pass
   (`emoji_aligned`) redraws underlines, so that they line up with emoji
   made of several code points.
5. **`src/error_index.rs`**: the error index. `ERROR_INDEX` (generated, see
   below) is a sorted `(code, page)` slice; `explain` looks a code up
   and fills in `CURRENT_MINOR`; `title` and `examples` get the title
   and the `## Wrong`/`## Right` code blocks from a page;
   `split_library_code` and `is_library_name` recognise a package's or
   the app's own code (`@acme.table/duplicateRoute`, `app/unknownRole`).
6. **`build.rs`**: reads every `codes/*.md` and writes
   `$OUT_DIR/error_index.rs`, an `ERROR_INDEX` of `include_str!`s. So a
   rebuild adds a new page, with no code change.
7. **`codes/`**: the pages, and `codes/retired.toml`.

### The error index

A code is a letter and four digits. The letter is the level's family:
`E` errors, `L` lint warnings, `N` notices, `F` the format stage
(`F0001`, a file whose layout isn't the standard one). Within `E`, the
first two digits group codes by area. In the current pages, `E00`/`E01`
are the parser's, `E02` names and imports, `E03` types, `E04`
declarations and functions, `E05` control flow, `E06` templates and
other embedded languages (HTML, URLs, SQL, Redis), `E07` `skate.toml`,
projects, and the tools, and `E08` what the compiler can't run yet
(`E0800`). The error index tests use the same split: `E00`/`E01` examples
are checked with the parser alone.

Every page has the same shape, which `skate-explain`'s
`every_entry_is_complete` enforces:

```markdown
# E0002: string is never closed

What it means, in a sentence or two.

## Why
## Wrong      (a ```sk8 block, or TOML for skate.toml's codes)
## Right
## How to fix it
```

A code is never reused. When Skate stops reporting a code, delete its
page and add the code to `codes/retired.toml`, with `retired =
'YYYY-MM-DD'` and a one-line `reason`. A new code takes the next number
in its series that has no page and isn't in that list.

A page's example `skate.toml` leaves out the `[project]` table (the
error index tests supply it), so pages don't change between releases. The
only pages that may write the running version are `VERSION_PAGES`
(E0717, E0718, E0774), as the placeholder `{{current-minor}}`; `explain`
substitutes it. Read pages through `explain`, never from `ERROR_INDEX`
directly, or the reader sees the placeholder.

## Change recipes

**Add a diagnostic code.**

1. Pick the series (letter and first two digits) and the next free
   number: not a file in `codes/` and not a key in
   `codes/retired.toml`. (`skate-explain`'s
   `no_retired_code_is_given_again` names the next free one if you
   pick a retired number.)
2. Emit it where the problem is found, with
   `Diagnostic::error("E0xxx", "…")` and at least a primary label and
   a help. Write it for a relatively new user (*Diagnostics are a
   feature*, in `docs/<minor>/about/principles.md`): the reader's own names
   and types, the fix first, code in the help that compiles. Offer the fix as `.suggest(…)` with
   `Applicability::Mechanical` only if it can't change what the code
   means.
3. Write `codes/E0xxx.md` with the title line and the four sections. The
   wrong example must produce the code, and the right one must produce
   nothing. `skate-explain`'s
   `wrong_examples_produce_their_code_and_right_examples_nothing` runs
   them. If the code is found somewhere other than by analysing a
   one-file program (a `skate.toml` check, `skate init`, a message file,
   the server loading the program), add it to the matching list at the
   top of that test, or a new list with its own `…_codes` helper.
4. Add the case that exercises it at the stage that finds it (for the
   language, a `rejects/` case under the feature's folder in
   `corpus/features/`, as `corpus/features/README.md` describes), and
   a line in `CHANGELOG.md` if a user can meet it.

**Retire a code.** Stop emitting it, delete `codes/E0xxx.md`, and add an
entry to `codes/retired.toml` with today's date and why. Search the docs
for the code, and correct any page that still names it.

**Change the JSON.** An additive change (a new optional field) keeps
`SCHEMA_VERSION`. For any other change, including a rename or a changed
meaning, increase it. Update the module comment in `src/json.rs` (it's
the reference), the `json_output` snapshot test, and add a
`CHANGELOG.md` line: third-party tools read this. A new `applicability`
value is additive, and readers are told to treat an unknown one as
`needsReview`.

**Change the human rendering.** Edit `src/human.rs`, run `make bless`
and read every changed snapshot in `src/snapshots/`. Snapshots also
change in other crates that render diagnostics (`skate-check`'s
`tests/snapshots/`, and the snapshots of the `rejects/` cases under
`corpus/features/`). Read each of those too.

## Testing it

- **`src/tests.rs`** (unit tests, `mod tests` in `lib.rs`): five insta
  snapshots in `src/snapshots/` (`human_multiple_labels_and_suggestion`,
  `human_mechanical_suggestion`, `human_labels_in_two_files`,
  `human_without_labels_and_notice_level`, `json_output`), a colour
  test, and hand-written checks that positions count characters from 1
  and that `offset` inverts `position`.
- **`src/human.rs`** and **`src/error_index.rs`** have their own
  `mod tests`: repeat merging and which errors stay apart, underlines
  under wide characters and emoji; library code names and the
  `{{current-minor}}` pages.
- **The error index is tested elsewhere**: `skate-explain`'s
  `tests/error_index.rs` checks that every code written in any crate's
  `src/` has a page, that every page is complete, that its examples
  behave, and that `retired.toml` is respected. It's in
  `.config/nextest.toml`'s run-alone list, because it uses every core.

```sh
cargo nextest run -p skate-diagnostics
cargo nextest run -p skate-explain --test error_index   # the error index
make bless                                            # rewrite snapshots, then read git diff
```

The crate has no fuzz targets or benches of its own. Every `fuzz/`
target that analyses code builds diagnostics through it.

## Invariants and gotchas

- **The JSON is a public interface** (`src/json.rs`): `skate check
  --format json`, `skate init --format json`, and third-party tools read
  it. Make only additive changes, or increase `SCHEMA_VERSION`.
- **Byte offsets in spans, characters in columns.** `Span` holds byte
  offsets; `Position` columns count Unicode scalar values. The
  language server needs UTF-16 columns and converts in
  `skate-lsp/src/convert.rs`; don't feed it `Position`s.
- **A `FileId` belongs to one `Files`.** It's an index; using it with
  another `Files` panics or points at the wrong file. A tool that needs
  files from two sources adds them to one collection and never mixes two
  (`skate-check` adds `skate.toml` to a clone of the program's `Files`).
- **`suggest` derives `HasPlaceholders`.** Any edit whose replacement
  contains `…` is recorded as `HasPlaceholders`, whatever the caller
  passed. If the caller passed `Mechanical`, a `debug_assert!` fails,
  because `skate check --write` would otherwise write `…` into a file.
- **The error index is compiled in.** `build.rs` reruns when `codes/`
  changes, so a new or edited page needs a rebuild, not a code change.
  The `ERROR_INDEX` slice is sorted, and `explain` binary-searches it.
- **A code found by the codes-in-source scan must be a string literal of
  exactly `"E1234"` form** (`codes_in_source` in `skate-explain`'s
  error index test looks for `"E`/`"L`/`"N` and four digits). The check
  that every emitted code is documented doesn't see a code built at run
  time.
- **Repeats merge in the human form only.** The JSON keeps one
  diagnostic per place, which is what an editor marks.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-explain/README.md`](../skate-explain/README.md): the
  command that shows the error index, and the tests that check it.
- [`../skate-cli/README.md`](../skate-cli/README.md): where the output
  goes, and the `skate explain` hint.
- [`../skate-fix/README.md`](../skate-fix/README.md): applying
  `Mechanical` suggestions.
- [`../skate-lsp/README.md`](../skate-lsp/README.md): diagnostics in
  the editor.
- `docs/<minor>/tools/check.md`: levels,
  codes, and the three forms a code takes, as users read it.
- `docs/<minor>/std/diagnostics.md`:
  `refuse`, which gives a package's or the app's own codes.
