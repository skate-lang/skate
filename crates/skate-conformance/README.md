# skate-conformance

The cross-stage test harness: runs every language-feature case in
`corpus/features/` through every stage of the pipeline, measures how
much of the language the corpora reach, and holds the
repository-wide consistency checks (docs, standard-library names,
editor package versions).

## What it's for

The pipeline has four stages in four crates — parse (`skate-syntax`),
check and lower (`skate-semantics`), emit bytecode (`skate-compile`),
execute (`skate-program`/`skate-vm`) — and each crate tests its own
stage against its own corpus. A case in one of those proves nothing
about the others: a form can parse in every test and run in none. This
crate exists so that one program is read by all four stages, side by
side, and so that "a feature is done when it runs" is checked rather
than hoped for.

For each case in `corpus/features/` it:

1. **parses** it and snapshots the tree (`tree.snap`);
2. **checks** it: no diagnostics, and the IR snapshotted (`ir.snap`) —
   or, for a rejection, exactly the expected code (`diagnostics.snap`);
3. **compiles** it, verifies the bytecode, and snapshots the
   disassembly (`bytecode.snap`);
4. **runs** `main` and compares its rendered result with the value
   written by hand in the case's header — never a snapshot.

The snapshots are written **beside each case**, not under `tests/`, so
one directory holds everything about one feature.

The library (`src/lib.rs`) is shared by the test targets: reading cases
and their headers, the stage functions, the docs manifest and page ids,
the coverage measures, and a scoped-thread runner.

It is not responsible for each stage's own detailed tests (the
per-crate corpora below), and it produces nothing any program uses: it
is a test crate with a library so its targets can share code.
Nothing in the workspace depends on it.

## Place in the system

It sits beside the pipeline, not in it. It depends on every pipeline
crate to drive the stages itself:

- `skate-syntax` — `parse`, and `SyntaxKind::NODES` and `KEYWORDS`
  for coverage;
- `skate-semantics` — `Project::load_case`, `Program::load`,
  `analyze`, `ir::pretty_files`, `STD_FILES` and `docs::file_id`;
- `skate-compile` — `compile`;
- `skate-bytecode` — `verify`, `disassemble_files`, `Op::name`, and
  `Op::NAMES` for coverage;
- `skate-program` — loading and running (`compile_analysed`,
  `load_compiled`, `load_with`, the `development_*` helpers);
- `skate-vm` — `Limits`, logging capture;
- `skate-std` — the natives, and the per-thread settings a run needs;
- `skate-doc` — which std files `skate doc` writes pages for;
- `skate-diagnostics`; `serde` and `toml` for `contents.toml`.

Dev-dependencies add `skate-format` (the formatter check),
`skate-lint` (lints carry suggested fixes too), `skate-config`, `rayon`,
`unicode-normalization` and `serde_json`.

## The shared `corpus/`

Every corpus is at the repository root, so all the crates can read it.
Which harness reads which part:

| folder | shape | read by | what it checks |
|---|---|---|---|
| `corpus/ok/` | loose `.sk8` files | `skate-syntax` `tests/corpus.rs`; `skate-format` (`src/tests.rs`); `skate-check` `tests/check.rs` and `tests/format.rs`; coverage's `parse` stage | parses with no errors (tree snapshotted); formatter is stable and keeps comments |
| `corpus/err/` | loose `.sk8` files | `skate-syntax` `tests/corpus.rs`; `skate-check` `tests/check.rs` | the parser's diagnostics and tree, snapshotted |
| `corpus/semantic/ok/<project>/` | projects | `skate-semantics` `tests/semantic.rs`; `skate-compile` `tests/compile.rs`; coverage's `check` stage | no errors, nothing poisoned, IR snapshotted; compiles, verifies, disassembly snapshotted |
| `corpus/semantic/err/<project>/` | projects, first line `// expect: E0304, E0402` | `skate-semantics` `tests/semantic.rs` | exactly the declared codes; diagnostics snapshotted |
| `corpus/vm/ok/<case>/` | projects with `expect.txt` | `skate-program` `tests/programs.rs`; coverage's `run` stage | `main` renders exactly `expect.txt`, from source and from a `.sk8r` |
| `corpus/vm/err/<case>/`, `corpus/vm/limits/<case>/` | projects | `skate-program` `tests/programs.rs` | the error that stops the load or run (under small limits for `limits/`), snapshotted |
| `corpus/features/<feature>/` and `…/rejects/<name>/` | projects with a header | **this crate** (which also runs `skate-format` over every case); the editor grammars (`make grammar`, `make prism`); and many crates' tests that load one particular case | all four stages, formatting, coverage, and the sweeps below |
| `corpus/lint/<project>/` | projects | `skate-check` `tests/lint.rs`; `skate-semantics` `tests/translations.rs` | `skate check`'s lint report, snapshotted |
| `corpus/test/<project>/` | projects | `skate-test` `tests/cli.rs` | `skate test`'s report, snapshotted |
| `corpus/postgres/`, `corpus/redis/` | projects | `skate-test` and `skate-serve` tests | against a real server, started by the test (see the `SKATE_TEST_POSTGRES_*` / `SKATE_TEST_REDIS_*` variables those tests document) |

Several checks read **every project in `corpus/` and `examples/`**:
`skate-semantics`' `a_project_without_errors_lowers_every_function`,
this crate's `std_cache` and `suggestions`. `make fuzz` seeds the
`parse`, `format` and `check` targets with every `.sk8` under
`corpus/` (`fuzz/seed-sk8`).

### A feature case

`corpus/features/README.md` is the full guide; in short:

```
corpus/features/loop_control/
  src/index.sk8
  tree.snap  ir.snap  bytecode.snap
corpus/features/is_bindings/rejects/binding_in_a_ternary/
  src/index.sk8
  tree.snap  diagnostics.snap
```

`src/index.sk8` opens with a header, read by `Header::read` in
`src/lib.rs`:

```sk8
// feature: `break` and `continue`, in `for` and `while`
// describes: "language/control-flow"
// expect: { firstEven: 4, skipped: 3, tries: 3 }
```

- `feature` — what it proves, quoted in a failure.
- `describes` — one or more quoted ids of what it proves in
  `docs/<minor>/`: a page (`"language/records"`), a heading
  (`"language/records#field-defaults"`), or a standard-library file
  (`"@skate.redis.sk8"`). Checked against `list_documented_ids`.
- `expect` — the text `main`'s result renders as, followed by
  ` stdout: "…"` and ` stderr: "…"` when it wrote any; or
  `error E0123` (turned down; parser codes `E00xx`/`E01xx` mean it
  isn't expected to parse cleanly); or `refused E0123` (checks and
  compiles, then a load-time check refuses it; `refusal.snap`).

A case has a `skate.toml` only when it needs a setting; without one it
is loaded with `Project::load_case`, as if the file named only this
Skate's version. A case's `packages/` folder holds libraries it
depends on by path and isn't read as cases (`list_case_folders`).

`corpus/features/` also holds the waiver files: `not-covered.txt`
(coverage gaps; currently empty), `sweep-waivers.txt` (the check-vs-run
sweep), and `suggestions-not-applied.txt` if a suggestion ever needs
one (absent today, which means no waivers).

## Important pieces

1. **`src/lib.rs`**:
   - `Case`, `Expect`, `list_cases`, `list_case_folders`, `Header`,
     `HEADER_FORM`;
   - the stages: `parse_tree`, `analyse_case`, `gather_problems`
     (parser plus checker diagnostics, notices dropped, as `skate
     check` gathers them), `render_errors`, `list_codes`, `render_ir`
     (the case's own files, std dispatch tables left out),
     `render_bytecode`/`render_code` (verify, then disassemble the
     case's own files), `run`, `run_analysed`, `run_project`;
   - `run_on_a_worker` — the run stage: a 16 MiB-stack thread, the
     `development` profile's parameters and `skate_std` settings,
     `Limits::checked`, log entries captured (so a case reads them
     with `readLog()`), stdout and stderr captured and appended;
   - `run_on_every_core` — scoped threads rather than rayon, so a
     panic's message lands in the right test's output;
   - docs: `root`, `find_docs`, `read_docs_version`, `Contents` /
     `read_contents` (`contents.toml`), `read_pages`, `Page`,
     `Heading`, `list_documented_ids`, `list_generated_pages`;
   - coverage: `list_corpora`, `list_node_kinds`, `find_kind_name`,
     `list_emitted_ops`, `list_ir_nodes`, `list_ir_node_names`
     (the forms of IR node, named by exhaustive matches in
     `name_forms!`, so a new IR variant doesn't build until it's
     named), and `UNRUNNABLE_IR_NODES`.
2. **`tests/features.rs`** — the four stages. `cases_parse_to_their_tree`
   and `cases_check_compile_and_run` (one test for the three later
   stages, so each case is analysed once). `check_cases` collects every
   failing case instead of stopping at the first, so one run writes
   every pending snapshot. Also `every_case_says_what_it_proves`,
   `the_corpus_lists_its_features` (a snapshot of every case and its
   expectation), `the_formatter_leaves_every_case_as_it_found_it`, and
   `a_case_without_a_skate_toml_runs_at_every_stage`.
3. **`tests/coverage.rs`** — `the_corpora_reach_every_element`: every
   node kind and keyword in `SyntaxKind::NODES` and `KEYWORDS`, every
   form of IR node, and every
   `Op` name is reached by a feature case that runs (rejections and
   refused cases don't count); no waiver in `not-covered.txt` is stale;
   and the coverage matrix
   (`tests/snapshots/coverage__the_coverage_matrix.snap`).
4. **The property sweeps**, which need no hand-written expected values:
   - `tests/sweep.rs` — every guarded operation against every kind of
     type, both axes derived from the checker's source (`TypeKind`
     variants and refusal predicates): a program `skate check` accepts
     must run without an internal trap, and a refusal of the direct
     form must also refuse the generic form;
   - `tests/suggestions.rs` — every suggested fix in every corpus
     project is applied: edits are well formed, the result parses no
     worse, and the diagnostic is gone;
   - `tests/normalization.rs` — the feature corpus again with every
     name decomposed (NFD) and every emoji without U+FE0F: same IR,
     bytecode and result;
   - `tests/std_cache.rs` — every program analysed with the kept
     standard library and without it gives identical results.
5. **Repository-wide checks**: `documentation.rs` (every code block in
   `docs/<minor>/` parses and names only real types; `<!-- fragment:
   … -->` and `<!-- example: path -->` markers), `contents.rs`
   (`contents.toml`, headings, links, versions, the homepage's pin),
   `std_pages.rs` and `config_pages.rs` (generated pages are current;
   `make docs` rewrites them), `std_names.rs` (every exported std
   function starts with a verb; `VERBS` and `EXCEPTIONS`),
   `doc_paths.rs` (no file names a versioned docs folder, except those
   in `tests/doc-paths-allowed.txt`), `editor_versions.rs`,
   `web_main.rs` (nothing serves a `main` that takes a request), and
   `handle_ids.rs` (one feature case alone in its process).

## Change recipes

### Add a feature case

1. Write the project under `corpus/features/<feature>/` (or
   `<feature>/rejects/<name>/`), `src/index.sk8` only unless it needs a
   `skate.toml`. Run `skate check --write` on it so it's in formatted
   form (`the_formatter_leaves_every_case_as_it_found_it` fails
   otherwise).
2. Add the header. Write `expect` by hand, and make its value able to
   fail: equal operands for an ordering, same-size sets with different
   members for equality, every escapable character for an encoder.
   Record fields in `expect` are sorted by name.
3. `CASE=<feature> cargo nextest run -p skate-conformance --test features`
   to see it fail, then `make bless` and read every new snapshot.
4. If the docs describe the feature, `describes` must name the page or
   section; if not, describe it in `docs/<minor>/` (or mark it
   **(later)**).

### Close a coverage gap

A new `SyntaxKind` node or `Op` fails `coverage.rs` until a feature
case reaches it. Write the case. Waiving it in
`corpus/features/not-covered.txt` (`<stage> <element> -- <reason>`)
needs a reason and a **(later)** marker in the docs, and the waiver
fails as soon as it isn't needed.

### Extend the sweep

A new `TypeKind` variant or a new refusal predicate in the checker
fails `sweep.rs` until it has a template in `VALUES`/`OPERATIONS` there
or a line in `corpus/features/sweep-waivers.txt` saying why not.

### Approve a new std name

`std_names.rs` fails for an exported function whose first word isn't
in `VERBS`. Add the verb if it is one; anything else is renamed or
needs the owner's approval, recorded in `EXCEPTIONS` with its reason.

## Testing it

```sh
cargo nextest run -p skate-conformance                           # everything
cargo nextest run -p skate-conformance --test features           # the four stages
CASE=loop_control cargo nextest run -p skate-conformance --test features
cargo nextest run -p skate-conformance --test coverage
make bless                                                       # write snapshots, then read git diff
make docs                                                        # rewrite generated pages
```

- `CASE=name` narrows `features.rs` to cases whose name contains
  `name`. It deliberately doesn't narrow `coverage.rs`.
- Snapshots: the feature snapshots live beside each case; the others
  (`features__the_corpus_lists_its_features.snap`,
  `coverage__the_coverage_matrix.snap`) in `tests/snapshots/`.
- **Run alone** (in `.config/nextest.toml`, because they spread over
  every core): the `cases_*` tests in `features`, all of `coverage`,
  `sweep`'s `every_guarded_operation_meets_every_kind_of_type`,
  `suggestions`' `every_suggested_fix_can_be_applied`, and
  `std_cache`'s
  `every_program_analyses_the_same_with_the_standard_library_kept`.
- The pre-commit hook runs `std_pages` when a file under
  `packages/skate/` is staged and `config_pages` when a file of
  `crates/skate-config/src/` is.
- `UPDATE_GENERATED=1` makes `config_pages`'
  `every_generated_page_is_current` write the `skate.toml` reference
  instead of checking it (what `make docs` does).

## Invariants and gotchas

- **The `expect:` value is compared, never blessed.** A re-blessed
  snapshot isn't evidence a behaviour is right; only a moved `expect:`
  or a new case is.
- **Everything is measured from generated tables** (`SyntaxKind::NODES`,
  `Op::NAMES`, `TypeKind`, the checker's predicates), never a list kept
  by hand, so a new element fails a test until it's covered.
- **Rejections don't count for coverage**: they're parsed and checked
  but never run (`list_corpora` filters `rejects/`).
- **A run changes per-thread `skate-std` state** and handle ids are
  numbered per process. That's why each run gets its own thread, and
  why `handle_ids.rs` runs `corpus/features/handle_equality` alone in
  its own process: in `features.rs` other cases' handles come first.
- **One test for three stages** (`cases_check_compile_and_run`):
  nextest runs each test in its own process, so splitting them would
  analyse every case once per stage. Coverage is one test for the same
  reason.
- **Checking a case checks the whole standard library**; the process
  keeps the std analysis (`skate_semantics::analyze`), which is what
  makes the corpus affordable, and why `std_cache.rs` must hold.
- **Each case runs with `Limits::checked`**, so a value of the wrong type
  reaching a call traps as a compiler bug even when the result would
  have looked right.

## See also

- [`../README.md`](../README.md) — the crates map.
- [`../../corpus/features/README.md`](../../corpus/features/README.md) —
  writing a case.
- The stages: [`../skate-syntax/README.md`](../skate-syntax/README.md),
  [`../skate-semantics/README.md`](../skate-semantics/README.md),
  [`../skate-compile/README.md`](../skate-compile/README.md),
  [`../skate-bytecode/README.md`](../skate-bytecode/README.md),
  [`../skate-program/README.md`](../skate-program/README.md),
  [`../skate-vm/README.md`](../skate-vm/README.md).
- `../../docs/<minor>/contents.toml` (`docs/<minor>/contents.toml`) — the
  docs manifest the `describes` ids and `contents.rs` read.
