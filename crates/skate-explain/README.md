# skate-explain

The `skate explain` program: explains a diagnostic code, or every
`skate.toml` setting.

## What it's for

A diagnostic keeps its reason to a sentence so the fix stands out; the
full argument lives in the code catalogue, and `skate explain E0304`
prints it. This crate is that small program:

- `skate explain <code>` prints a code's page from the catalogue
  (`E0101`, `e101` and `0101` all mean `E0101`);
- `skate explain --list` prints every code with its title;
- `skate explain config` prints an annotated `skate.toml` with every
  setting, its default and what it does, commented out;
- a code with a `/` is a package's (`@acme.table/duplicateRoute`) or
  the app's own (`app/unknownRole`), and gets a short explanation of
  whose it is and where to look.

Just as important, this crate's **test suite is the catalogue's
oracle**: `tests/catalogue.rs` checks that every code any crate can
emit has a page, that every page is complete, and that every page's
wrong example produces its code and its right example nothing.

It is **not** responsible for:

- the pages themselves or how they're embedded: those are
  `crates/skate-diagnostics/codes/*.md` and that crate's `build.rs`
  and `catalogue` module ([`skate-diagnostics`](../skate-diagnostics/README.md));
- the `skate.toml` reference: `skate_config::example()` writes it, from
  the schema in `crates/skate-config/src/schema.rs`;
- the "run `skate explain …`" hint after a report: that's
  `explain_hint` in [`skate-cli`](../skate-cli/README.md).

## Place in the system

A leaf program beside the pipeline. In: a code or `config`. Out: Markdown
(or TOML for `config`) on stdout, or a small JSON object with
`--format json`.

- **Depends on:** `skate-cli` (flags, `Output`, exit codes),
  `skate-diagnostics` (`catalogue::explain`, `title`,
  `split_library_code`, `CATALOGUE`), `skate-config` (`example()` for
  `config`).
- **Dev-dependencies** are most of the workspace, because the catalogue
  test reproduces each tool's checks: `skate-syntax`,
  `skate-semantics`, `skate-std`, `skate-lint` (L and N codes),
  `skate-format` (F0001), `skate-doc` (E0770, E0771), `skate-init`
  (its shell examples), `skate-mf2` (message files), `skate-lock`
  (path dependencies), `skate-program`/`skate-vm`/`skate-route`/
  `skate-runtime` (codes found as a program loads or a server starts),
  `rayon` (parallel checking) and `toml` (`retired.toml`).
- **Called by:** the `skate` dispatcher as `skate explain`, people
  following the hint under a report, and `make book`
  (`tools/docs/book.sk8` runs `skate explain --list --format json`,
  then `skate explain <code> --format json` for each code, to write the
  book's diagnostics appendix). No crate links to it.

## Important pieces

1. **`src/main.rs`**, top to bottom:
   - `Args`: `code`, `--list`, and the flattened `CommonArgs`.
   - `main`: `--list` → `list`; `config` → `skate_config::example()`;
     a code containing `/` → `explain_library_code`; otherwise
     `normalise` then `catalogue::explain`, or an error suggesting
     codes that differ by one character (`close`).
   - `normalise`: upper-cases, adds a leading `E` when there's no
     letter, and pads to four digits.
   - `json_string`: a hand-rolled JSON string escaper. The JSON this
     program writes (`{"code","title","explanation"}`, a list of
     `{"code","title"}`, or `{"topic":"config","explanation"}`) is
     built by hand and is *not* the versioned diagnostics document of
     `skate_diagnostics::render_json`.
2. **`tests/catalogue.rs`**, the important file. Read in this order:
   - `codes_in_source` and `every_emitted_code_is_documented`: scans
     every `crates/*/src` (skipping `tests/`, `snapshots/` and
     `tests.rs`) for string literals `"E1234"`, `"L1234"`, `"N1234"`
     and requires a page for each.
   - `every_code_the_standard_library_refuses_with_is_documented`: the
     same for `code: '…'` in `packages/skate/*.sk8`.
   - `retired`, `next_free`, `no_retired_code_is_given_again`,
     `every_retired_code_says_when_and_why`: `codes/retired.toml`.
   - `every_entry_is_complete`: `# CODE: title` and the four sections.
   - `wrong_examples_produce_their_code_and_right_examples_nothing`:
     the heart of it. For each page it extracts the examples with
     `catalogue::examples`, decides *how* that code is found (lists of
     codes at the top of the test: `config`, `daemon`, `open_files`,
     `serving`, `parameters`, `paths`, `loaded`, `served`, `refused`,
     `scripts`, `init`, `message_file`, `doc`, F codes, or the default
     analysis), and runs the matching helper: `codes_for` (parse, and
     with `semantic` analyse a small project; `// file: path` lines
     split an example into several files), `config_codes`,
     `load_codes`, `served_codes`, `refused_codes`, `doc_codes`,
     `message_file_codes`, `path_codes`, `parameter_codes`,
     `script_codes`, `init_codes`, `open_file_codes`, `serving_codes`,
     `daemon_codes`.
   - `supply_project_table` / `write_project_table`: adds the
     `[project] skate = '…'` table that pages leave out of their
     `skate.toml` examples.
   - The CLI tests at the end (`explains_a_code`,
     `config_prints_every_setting`, `unknown_codes_suggest_close_ones`,
     `lists_every_code`, `json_output`, and the three library-code
     tests) run the real binary.

## Change recipes

**Add a page for a new code.** Write
`crates/skate-diagnostics/codes/<CODE>.md` (see that crate's README for
the shape and numbering), then run this crate's catalogue test. If the
code isn't found by parsing and analysing a small program (it's a
`skate.toml` check, something `skate init` or `skate serve` refuses, a
message file's, `skate doc`'s), add it to the matching list at the top
of `wrong_examples_produce_their_code_and_right_examples_nothing`. If
no list fits, write a new `…_codes(example)` helper that runs the check
the way the real tool does, and a new list for it; if the helper needs
another crate, add it to `[dev-dependencies]` with a comment saying
which codes need it, as the existing entries have.

**Change what `skate explain` prints or accepts.** Edit `src/main.rs`
and add a CLI test at the end of `tests/catalogue.rs`. If the JSON
changes, check `tools/docs/book.sk8`, which decodes it (`Code[]` and
`Explanation`), and run `make book`.

**Add a fact a page states that code also knows** (a list of
extensions, limits). Pin the two together with a test, as
`e0693_lists_the_content_types_add_file_knows` does against
`skate_route::content_type::CONTENT_TYPES`.

## Testing it

```sh
cargo nextest run -p skate-explain                      # everything
cargo nextest run -p skate-explain --test catalogue     # the same target
```

- There's one test target, `tests/catalogue.rs`, and no unit tests.
- `wrong_examples_produce_their_code_and_right_examples_nothing` checks
  every page in parallel with `rayon`, each analysing the whole
  standard library; it's listed in `.config/nextest.toml` so nextest
  runs it with nothing beside it. A new test here that spreads over
  every core belongs in that list too.
- A failing example prints the example and the codes it actually
  produced: fix the page (or the checker, if the page is right).
- No snapshots, corpus folders, fuzz targets or benches.

## Invariants and gotchas

- **Every emitted code has a page, and the check is textual.** A code
  must appear in `src/` as the literal `"E0123"` to be seen; a code
  assembled at run time, or written only in a `tests.rs` or a
  `tests/` folder, is invisible to `every_emitted_code_is_documented`.
  F codes aren't scanned at all (only `E`, `L` and `N`).
- **A page's examples are checked as the tool that reports the code
  checks them**, so the routing lists must stay in step with where
  each code is found. A code put in the wrong list fails with "should
  produce E07xx, got []".
- **`config` is the only topic that isn't a code**, and it's matched
  before normalising: no code may ever be a word.
- **A library code isn't upper-cased.** `main` routes anything with a
  `/` to `explain_library_code` before `normalise`, so
  `@acme.table/duplicateRoute` is kept as written.
- **Read pages through `catalogue::explain`**, never `CATALOGUE`
  directly, so `{{current-minor}}` on the version pages is filled in;
  the test does this too.

## See also

- [`../README.md`](../README.md): the map of every crate.
- [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  the catalogue's pages, numbering and retirement.
- [`../skate-cli/README.md`](../skate-cli/README.md): the hint that
  sends readers here.
- [`docs/0.4/tools/check.md`](../../docs/0.4/tools/check.md): codes and
  `skate explain`, as users read them.
- [`docs/0.4/tools/skate-toml.md`](../../docs/0.4/tools/skate-toml.md):
  `skate explain config`.
- [`docs/0.4/learn/commands.md`](../../docs/0.4/learn/commands.md): the
  commands at a glance.
