# skate-fix

The fix stage of `skate check --write`. It applies the mechanical fixes
that diagnostics suggest.

## What it's for

A diagnostic may contain suggested edits (`Help` entries with `Edit`s,
from [`skate-diagnostics`](../skate-diagnostics/README.md)). Those
marked `Applicability::Mechanical` keep the code's meaning and are
unambiguous: adding a missing `;`, removing an unused import, adding an
import that only one file offers, or moving a project to the running
Skate. This crate applies them to text in memory, in one function,
`apply`.

It is **not** responsible for:

- deciding what's mechanical: the crate that builds the diagnostic
  chooses the `Applicability` (and `Diagnostic::suggest` downgrades
  anything containing the `…` placeholder to `HasPlaceholders`);
- finding the problems: validate and lint do that, in `skate-check`;
- running rounds, reading or writing files: `skate-check`'s
  `src/main.rs` loops (`MAX_ROUNDS`) and its `src/sources.rs` saves;
- offering `NeedsReview` fixes in an editor: the language server
  doesn't offer code actions yet.

## Place in the system

This crate runs after the pipeline's check stage. Its input is the
diagnostics from `skate-syntax`, `skate-semantics`, `skate-config`, and
`skate-lint`, with the texts that they point into. Its output is the
same texts, edited.

- **Depends on:** `skate-diagnostics` only (`Diagnostic`,
  `Applicability`, `FileId`).
- **Called by:** `skate-check` alone, from `src/stage/fix.rs`, which
  puts each requested `.sk8` file and the project's `skate.toml` into
  the `texts` map by `FileId` and copies them back afterwards. That
  runs only under `skate check --write` without `--no-fix`.

## Important pieces

There's one file, `src/lib.rs`, and one function:

**`apply(texts: &mut BTreeMap<FileId, String>, found: &[Diagnostic]) -> usize`**

1. For each diagnostic, it takes the *first* help that is
   `Mechanical` and has edits; other helps are ignored.
2. It skips the fix if any edit is in a file that isn't in `texts` (the
   standard library, a file not being fixed).
3. It skips the fix if any edit overlaps one already chosen this round.
   Identical edits (same span, same replacement) don't count as
   overlapping and are applied once, so two diagnostics asking for the
   same import don't insert it twice.
4. It applies each file's edits from the end of the file backwards, so
   earlier offsets stay valid, and returns how many diagnostics it
   fixed.

## Change recipes

**Make a diagnostic's fix apply under `--write`.** Nothing changes
here. In the crate that builds the diagnostic, give it
`.suggest(message, edits, Applicability::Mechanical)`, only if the edit
can't change what the code means. Then:

1. add a case to `skate-check`'s `tests/fix.rs` with the text before
   and after, written by hand (the helpers `fixed` and
   `fixed_in_project` run `skate check --write --no-format`);
2. check `skate-conformance`'s `tests/suggestions.rs` still passes: it
   applies every suggestion in the corpus, and requires that the result
   has no new parse errors and that the diagnostic is gone;
3. if users would notice the change, describe it in
   `docs/<minor>/tools/check.md`, and add a `CHANGELOG.md` line.

**Change how fixes combine** (overlap rules, ordering). Edit `apply`.
`skate-check`'s `running_twice_changes_nothing`,
`never_applies_fixes_that_need_a_decision`, and
`leaves_code_it_cant_safely_fix_alone` must still hold.

## Testing it

This crate has no tests of its own. Other crates test it:

- `skate-check`'s **`tests/fix.rs`**: `skate check --write --no-format`
  on temporary files and projects, with expected text written by hand
  (missing semicolons, habits from other languages, unused imports,
  imports one file offers, moved standard-library names, idempotence,
  and that `NeedsReview` fixes are never applied).
- `skate-conformance`'s **`tests/suggestions.rs`**
  (`every_suggested_fix_can_be_applied`, in `.config/nextest.toml`'s
  run-alone list): every suggestion's edits are inside their file, start
  and end on character boundaries, and don't overlap. The result has no
  new parse errors, and the diagnostic is gone.

```sh
cargo nextest run -p skate-check --test fix
cargo nextest run -p skate-conformance --test suggestions
```

The crate has no snapshots, corpus folders, fuzz targets, or benches of
its own.

## Invariants and gotchas

- **Only `Mechanical` is ever applied.** `NeedsReview` and
  `HasPlaceholders` fixes are for a person; applying a
  `HasPlaceholders` one would write `…`, which doesn't parse.
- **One round may not fix everything.** `apply` leaves an overlapping
  fix for the next round, which gets the changed text and new
  diagnostics. One fix can also make another possible (a `;` that lets
  an import be resolved). `skate-check` runs at most `MAX_ROUNDS` (5)
  rounds, and stops early when a round fixes nothing.
- **Spans are byte offsets into the text the diagnostic was made from.**
  Give `apply` exactly those texts. When it has applied any fix, the
  diagnostics from that round are out of date. `replace_range` panics on
  an offset inside a UTF-8 character. `tests/suggestions.rs` checks that
  no suggestion has one.
- **Edits are sorted by `(start, end)` and applied in reverse.** Two
  insertions at the same offset are both applied, in the order their
  diagnostics came.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-check/README.md`](../skate-check/README.md): the stage
  that calls it, and its rounds.
- [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  `Applicability` and `Edit`.
- `docs/<minor>/tools/check.md`: what
  `--write` promises users.
