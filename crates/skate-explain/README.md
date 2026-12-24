# skate-explain

The `skate explain` program: explains a diagnostic code, or every
`skate.toml` setting.

## What it's for

A diagnostic gives its reason in one sentence, so that the fix is easy
to see. The full argument is in the error index, and `skate explain
E0304` prints it. This crate is that small program:

- `skate explain <code>` prints a code's page from the error index
  (`E0101`, `e101`, and `0101` all mean `E0101`);
- `skate explain --list` prints every code with its title;
- `skate explain config` prints an annotated `skate.toml` with every
  setting, its default, and what it does, commented out;
- a code with a `/` is a package's (`@acme.table/duplicateRoute`) or the
  app's own (`app/unknownRole`). For these, it prints a short
  explanation of who defines the code and where to look.

This crate's **test suite also checks the error index**.
`tests/error_index.rs` checks that every code that a crate can emit has a
page, and that every page is complete. It also checks that each page's
wrong example produces its code, and that its right example produces
nothing.

It is **not** responsible for:

- the pages themselves or how they're embedded: those are
  `crates/skate-diagnostics/codes/*.md` and that crate's `build.rs`
  and `error_index` module
  ([`skate-diagnostics`](../skate-diagnostics/README.md));
- the `skate.toml` reference: `skate_config::example()` writes it, from
  the schema in `crates/skate-config/src/schema.rs`;
- the "run `skate explain …`" hint after a report: that's
  `explain_hint` in [`skate-cli`](../skate-cli/README.md).

## Place in the system

This program isn't part of the pipeline. Its input is a code or `config`.
Its output is Markdown (or TOML for `config`) on stdout, or a small JSON
object with `--format json`.

- **Depends on:** `skate-cli` (flags, `Output`, exit codes),
  `skate-diagnostics` (`error_index::explain`, `title`,
  `split_library_code`, `ERROR_INDEX`), `skate-config` (`example()` for
  `config`).
- **Dev-dependencies** are most of the workspace, because the error index
  test reproduces each tool's checks: `skate-syntax`,
  `skate-semantics`, `skate-std`, `skate-lint` (L and N codes),
  `skate-format` (F0001), `skate-doc` (E0770, E0771), `skate-init`
  (its shell examples), `skate-mf2` (message files), `skate-lock`
  (path dependencies), `skate-program`/`skate-vm`/`skate-route`/
  `skate-runtime` (codes found as a program loads or a server starts),
  `rayon` (parallel checking), and `toml` (`retired.toml`).
- **Called by:** the `skate` dispatcher as `skate explain`, people who
  follow the hint under a report, and `make book` (`tools/docs/book.sk8`
  runs `skate explain --list --format json`, then `skate explain <code>
  --format json` for each code, to write the book's diagnostics
  appendix). No crate links to it.

## Important pieces

1. **`src/main.rs`**, top to bottom:
   - `Args`: `code`, `--list`, and the flattened `CommonArgs`.
   - `main`: `--list` → `list`; `config` → `skate_config::example()`;
     a code containing `/` → `explain_library_code`; otherwise
     `normalise` then `error_index::explain`, or an error suggesting
     codes that differ by one character (`close`).
   - `normalise`: upper-cases, adds a leading `E` when there's no
     letter, and pads to four digits.
   - `json_string`: this program's own JSON string escaper. The JSON
     this program writes (`{"code","title","explanation"}`, a list of
     `{"code","title"}`, or `{"topic":"config","explanation"}`) is built
     without a library, and is *not* the versioned diagnostics document
     of `skate_diagnostics::render_json`.
2. **`tests/error_index.rs`**, the important file. Read in this order:
   - `codes_in_source` and `every_emitted_code_is_documented`: scans
     every `crates/*/src` (skipping `tests/`, `snapshots/`, and
     `tests.rs`) for string literals `"E1234"`, `"L1234"`, `"N1234"`,
     and requires a page for each.
   - `every_code_the_standard_library_refuses_with_is_documented`: the
     same for `code: '…'` in `packages/skate/*.sk8`.
   - `retired`, `next_free`, `no_retired_code_is_given_again`,
     `every_retired_code_says_when_and_why`: `codes/retired.toml`.
   - `every_entry_is_complete`: `# CODE: title` and the four sections.
   - `wrong_examples_produce_their_code_and_right_examples_nothing`: the
     main test. For each page it extracts the examples with
     `error_index::examples`, decides *how* that code is found (lists of
     codes at the top of the test: `config`, `daemon`, `open_files`,
     `serving`, `parameters`, `paths`, `loaded`, `served`, `refused`,
     `scripts`, `init`, `message_file`, `doc`, F codes, or the default
     analysis), and runs the matching helper: `codes_for` (parse, and
     with `semantic` analyse a small project; `// file: path` lines
     split an example into several files), `config_codes`, `load_codes`,
     `served_codes`, `refused_codes`, `doc_codes`, `message_file_codes`,
     `path_codes`, `parameter_codes`, `script_codes`, `init_codes`,
     `open_file_codes`, `serving_codes`, `daemon_codes`.
   - `supply_project_table` / `write_project_table`: adds the `[project]
     skate = '…'` table, which pages leave out of their `skate.toml`
     examples.
   - The CLI tests at the end (`explains_a_code`,
     `config_prints_every_setting`, `unknown_codes_suggest_close_ones`,
     `lists_every_code`, `json_output`, and the three library-code
     tests) run the real binary.

## Change recipes

**Add a page for a new code.** Write
`crates/skate-diagnostics/codes/<CODE>.md` (see that crate's README for
the shape and numbering), then run this crate's error index test. If the
code isn't found by parsing and analysing a small program (it's a
`skate.toml` check, something `skate init` or `skate serve` refuses, a
message file's, `skate doc`'s), add it to the matching list at the top
of `wrong_examples_produce_their_code_and_right_examples_nothing`. If no
list fits, write a new `…_codes(example)` helper that runs the check as
the real tool does, and a new list for it. If the helper needs another
crate, add it to `[dev-dependencies]`, with a comment that says which
codes need it, as the existing entries do.

**Change what `skate explain` prints or accepts.** Edit `src/main.rs`
and add a CLI test at the end of `tests/error_index.rs`. If the JSON
changes, check `tools/docs/book.sk8`, which decodes it (`Code[]` and
`Explanation`), and run `make book`.

**Add a fact that both a page and the code state** (a list of
extensions, limits). Add a test that the two agree, as
`e0693_lists_the_content_types_add_file_knows` does against
`skate_route::content_type::CONTENT_TYPES`.

## Testing it

```sh
cargo nextest run -p skate-explain                      # everything
cargo nextest run -p skate-explain --test error_index     # the same target
```

- There's one test target, `tests/error_index.rs`, and no unit tests.
- `wrong_examples_produce_their_code_and_right_examples_nothing` checks
  every page in parallel with `rayon`, and each check analyses the whole
  standard library. It's listed in `.config/nextest.toml`, so nextest
  runs it alone. If you add a test that uses every core, add it to that
  list too.
- If an example fails, the test prints the example and the codes that it
  produced. Fix the page (or the checker, if the page is right).
- There are no snapshots, corpus folders, fuzz targets, or benches.

## Invariants and gotchas

- **Every emitted code has a page, and the check is textual.**
  `every_emitted_code_is_documented` finds a code only if it appears in
  `src/` as the literal `"E0123"`. It doesn't find a code that is built
  at run time, or that is only in a `tests.rs` or a `tests/` folder. It
  doesn't look for F codes at all (only `E`, `L`, and `N`).
- **A page's examples are checked as the tool that reports the code
  checks them**, so each code must be in the list for the place where
  it's found. A code put in the wrong list fails with "should produce
  E07xx, got []".
- **`config` is the only topic that isn't a code**, and `main` matches
  it before it normalises a code. So no code may ever be a word.
- **A library code isn't upper-cased.** `main` passes anything with a
  `/` to `explain_library_code` before `normalise`, so
  `@acme.table/duplicateRoute` is kept as written.
- **Read pages through `error_index::explain`**, never `ERROR_INDEX`
  directly, so that `{{current-minor}}` on the version pages is
  replaced. The test does this too.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-diagnostics/README.md`](../skate-diagnostics/README.md):
  the error index's pages, numbering, and retirement.
- [`../skate-cli/README.md`](../skate-cli/README.md): the hint that
  sends readers here.
- `docs/<minor>/tools/check.md`: codes and
  `skate explain`, as users read them.
- `docs/<minor>/tools/skate-toml.md`:
  `skate explain config`.
- `docs/<minor>/learn/commands.md`: the
  commands at a glance.
