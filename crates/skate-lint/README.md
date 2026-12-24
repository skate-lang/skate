# skate-lint

The lint stage of `skate check`: warnings about valid code that is
probably wrong, and notices.

## What it's for

Validation checks that code is valid Skate, and reports errors. Lints
check that it's good Skate, and report warnings (`L…` codes) and notices
(`N…`). This crate's one entry point, `lint`, takes a program that
analysed with **no errors** and returns its warnings and notices for the
project's own files, in source order, with the files' `// allow L0001:
reason` comments applied.

Lints come from two places, and `lint` merges them:

- **Found by the type checker while it checks**, and stored in
  `Analysis::lints` by `skate-semantics` (`src/check_lints.rs` and a few
  others): L0004, L0005, L0007, L0009 to L0013, L0015 to L0022, L0024.
  They need types, which the checker has at that point.
- **Found here**, from the syntax tree, the name resolutions, and the
  IR: L0001, L0002, L0006 (`src/unused.rs`), L0003 (`src/purity.rs`),
  L0014 (`src/recursion.rs`), L0025 (`src/positions.rs`), N0001
  (`src/templates.rs`), and L0008 (`src/suppress.rs`, about `allow`
  comments themselves).

It is **not** responsible for:

- errors: those are validation's (`skate-syntax`, `skate-semantics`,
  `skate-config`), and can never be suppressed;
- layout: F0001 is [`skate-format`](../skate-format/README.md)'s;
- fixing what it finds: [`skate-fix`](../skate-fix/README.md) applies a
  lint's mechanical fix under `skate check --write`;
- deciding when to run: `skate-check`'s `src/stage/lint.rs` and
  `skate-lsp` run it only on a project with no errors.

## Place in the system

This crate runs after the pipeline's check stage. Its input is a
`skate_semantics::Program` and its `Analysis`, and its output is a
`Vec<skate_diagnostics::Diagnostic>`. It never lowers, compiles, or runs
anything. It reads the IR that the analysis already built.

- **Depends on:** `skate-semantics` (`Program`, `Analysis` with its
  resolutions, types, lints, and IR), `skate-syntax` (re-parsing each
  file for comments and syntax-level patterns), `skate-diagnostics`
  (the diagnostics it returns).
- **Called by:**
  - `skate-check`, `src/stage/lint.rs`, which keeps only the results for
    the requested files and the message catalogs that they read;
  - `skate-lsp`, in `Server::snapshot`, keeping the lints in the open
    document;
  - tests: `skate-explain`'s error index test (each L and N code's examples),
    `skate-conformance`'s `normalization.rs` (lints don't change when
    names are decomposed) and `suggestions.rs` (lints' fixes apply).

## Important pieces

1. **`src/lib.rs`**: `lint`. Read it first, because it shows the order of
   work: parse each non-standard-library file, keep the analysis's own lints
   that point into the project, run this crate's lints file by file
   (`unused::imports`, `unused::locals`, `unused::loop_variables`,
   `templates::find_dollar_before_interpolation`, `positions::counters`),
   then the whole-program ones (`unused::top_level`,
   `recursion::unconditional`, `purity::unused_results`), then
   `suppress::apply`, then sort.
2. **`src/suppress.rs`**: `allow` comments. A comment `// allow L0001,
   L0002: reason` on the line before a warning, or at the end of its
   line, removes it. `problem` refuses an `allow` with no code, with an
   error or notice code, with L0008, or with no reason. An `allow` that
   suppresses nothing is reported too. All of these are L0008, which
   can't be allowed.
3. **`src/unused.rs`**: L0001, L0002, L0006, from the name resolutions:
   a name is used when some other name resolves to it. The rules for
   which locals count (never a parameter, a `for` variable, or a
   lambda's parameter) are tested in `skate-check`'s
   `unused_names_are_reported_where_a_name_can_go`.
4. **`src/purity.rs`**: L0003, a pure call whose value isn't used.
   Purity is a fixpoint over the IR's call graph. A function has an
   effect if it uses a handle (a value of a `native` type), panics,
   calls a function value it can't see, or calls one with an effect.
5. **`src/recursion.rs`**: L0014, a function that calls itself on every
   path. The module comment states the rule: no false positives.
6. **`src/positions.rs`**: L0025, a hand-kept position counter that
   `enumerate()` replaces. The module comment lists every condition. The
   conditions are strict, because a counter may be a tally and not a
   position.
7. **`src/templates.rs`**: N0001, `${` in a template.

## Change recipes

**Add a lint.**

1. Take the next free `L` number (not a page in
   `crates/skate-diagnostics/codes/`, not in `codes/retired.toml`).
2. Decide where it's found. If it needs types, or the checker already
   has the information, add a builder to `skate-semantics`'s
   `src/check_lints.rs` and push to `Analysis::lints`. If it needs only
   the syntax tree, the resolutions, or the IR, add a module here with a
   `//!` comment naming the code and its rule, and call it from `lint`
   in `src/lib.rs` (per file, or whole-program).
3. Build it with `Diagnostic::warning("L00xx", …)`, a primary label, and
   a help; offer a `Mechanical` fix only if it can't change meaning.
4. Write `codes/L00xx.md` (title, *Why*, *Wrong*, *Right*, *How to fix
   it*); `skate-explain`'s error index test runs its examples with lints
   on, so the wrong one must produce the code, and the right one must
   produce nothing.
5. Add a finding to a project in `corpus/lint/` (`findings` holds one
   of each simple lint; give a larger lint its own project with a
   `skate.toml` and `src/index.sk8`, which `reports_each_lint` picks up
   by its glob), run `make bless`, and read the new snapshot in
   `crates/skate-check/tests/snapshots/`. Add a hand-written test in
   `crates/skate-check/tests/lint.rs` whose expectation tells the
   right finding from the nearest wrong one, as
   `a_position_kept_by_hand_is_reported_and_a_tally_is_not` does.
6. Add it to the list of lints in `docs/<minor>/tools/check.md`, and a
   `CHANGELOG.md` line (a new warning fails `skate check` on code that
   passed).

**Add a notice.** Follow the same steps, with
`Diagnostic::notice("N00xx", …)` and an `N` page. Notices never fail a
run and need no `allow`.

**Change a lint's rule.** Edit its module, then change an expectation: a
hand-written case in `crates/skate-check/tests/lint.rs`, or a change to
the `corpus/lint` project that tests the new boundary. A re-blessed
snapshot isn't enough.

## Testing it

This crate has no tests of its own (no `#[test]` in `src/`). Tests in
other crates cover it:

- **`crates/skate-check/tests/lint.rs`**: `reports_each_lint` runs
  `skate check --no-format` on each project under `corpus/lint/`
  (`clean`, `doc_links`, `findings`, `recursion`, `translations`) and
  snapshots the human report with the exit code
  (`crates/skate-check/tests/snapshots/lint__reports_each_lint@*.snap`);
  the other tests read the JSON and assert exact findings by hand.
- **`crates/skate-explain/tests/error_index.rs`**: every L and N page's
  examples.
- **`skate-conformance`**: `tests/normalization.rs` and
  `tests/suggestions.rs`.

```sh
cargo nextest run -p skate-check --test lint
cargo nextest run -p skate-explain --test error_index
make bless       # then read the diff of crates/skate-check/tests/snapshots/
```

No fuzz target calls `lint` directly; the `check` fuzz target covers the
analysis that produces `Analysis::lints`.

## Invariants and gotchas

- **Only run on a program with no errors.** `lint`'s doc comment says
  so, and both callers check first. The analysis of an invalid program
  has unresolved names, so its "unused" findings would often be wrong.
  `skate check` says "(not linted: …)" when it skips them.
- **The standard library is never linted.** `lint` keeps only files
  whose `info.is_std` is false, and diagnostics pointing into them or
  into the message catalogs they read.
- **Lints are kept by their primary span's file.** `lint` drops an
  analysis lint or an L0003 whose primary label isn't in a project file
  or a catalog, and `skate-check` and `skate-lsp` then drop any that
  isn't in the files they report on. So a user never sees a lint with no
  primary label.
- **L0008 can't be suppressed**, and an `allow` needs a reason after
  `:`. Errors can't be allowed at all, and notices need no `allow`.
- **Each file is parsed again here** (`skate_syntax::parse` in `lint`)
  for its comments and syntax. It doesn't reuse a tree from the
  analysis. This takes little time compared with the analysis, but don't
  parse each file a second time.
- **No false positives over coverage.** The rules in `recursion.rs` and
  `positions.rs` are deliberately narrow. Before you widen one, add a
  case which shows that the code it would newly report is always wrong.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-check/README.md`](../skate-check/README.md): the stage
  that runs it and the lint corpus tests.
- [`../skate-lsp/README.md`](../skate-lsp/README.md): lints in the
  editor.
- [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  codes and the error index.
- `docs/<minor>/tools/check.md`: every
  lint and the `allow` comment, as users read them.
