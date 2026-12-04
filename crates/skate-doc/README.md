# skate-doc

The `skate doc` program: writes the documentation of a file of a
project, or of the standard library, as a Markdown page.

## What it's for

`skate doc src/lib/users.sk8` prints one file's page: its `//!` file
comment, then its types, functions, constants and errors with their
signatures and `///` comments, every heading with a stable id and every
`[Name]` link resolved to a page and heading. The same code writes the
standard library's reference pages, `docs/<minor>/std/*.md`, which
`make docs` regenerates and a test keeps current.

The crate is a library (`src/lib.rs`, the page writer) with a thin
binary (`src/main.rs`) over it, so the page can be written in-process
by tests.

It is **not** responsible for:

- collecting doc comments, items, signatures and links: that's
  `skate-semantics`' `docs` module (`FileDocs`, `Item`, `DocText`,
  `Link`), filled in during analysis as `Analysis::docs`;
- checking the ```` ```sk8 ```` examples in doc comments: that's
  `skate_semantics::examples::check`, which `skate check` also runs;
- the docs site, the book, or hand-written pages: `docs/site/`,
  `tools/docs/book.sk8` and the pages under `docs/<minor>/` are their
  own;
- JSON output: there's none yet, and `--format json` is refused.

## Place in the system

A tool after the pipeline's check stage. In: one `.sk8` path. It
finds the project that claims the file (or recognises a file of
`packages/skate/`), parses and analyses the whole program with
`skate-syntax` and `skate-semantics`, refuses if anything has an error,
and otherwise writes Markdown to stdout. It never compiles or runs.

- **Depends on:**
  - `skate-semantics`: `Project`, `Program`, `analyze`, `Analysis::docs`,
    `examples::check`, `STD_FILES`, `NEVER_IMPORTED`,
    `locate_std_file`;
  - `skate-syntax`: parsing each file to report syntax errors first,
    and `docs::doc_comments` for `has_file_doc`;
  - `skate-format`: lays out the `import …` line at the top of a page;
  - `skate-diagnostics`: the problems that stop a page (E0770, E0771,
    L0012) and `Refusal::Problems`;
  - `skate-config`: reading the project's `skate.toml` (its problems
    stop a page too, and a library's `PackageSettings` name its
    pages);
  - `skate-cli`: flags, output, exit codes;
  - `pulldown-cmark`: reading the Markdown of doc comments (headings,
    links).
- **Called by:**
  - people, as `skate doc` through the [`skate`](../skate/README.md)
    dispatcher;
  - `make docs`, through `tools/docs/generate.sk8`, which runs
    `skate doc` for each standard-library file with a `//!` and
    writes `docs/<minor>/std/`;
  - `skate-conformance` (`src/lib.rs` uses `has_file_doc`;
    `tests/std_pages.rs` uses `render_std_pages` and
    `render_std_page` to check the committed pages);
  - `skate-explain`'s catalogue test (`render_std_page`, for E0770's
    and E0771's examples).

## Important pieces

1. **`src/main.rs`**: `Args` (the path, `--top-heading 1..=6`, a
   hidden `--name` that refuses with the fix), and the mapping of
   `Refusal` to exit codes: `Path` → 2 (a mistake in the command
   line), `Unreadable` → 1, `Problems` → 1 after reporting them as
   `skate check` would.
2. **`src/lib.rs`**, whose module comment is the specification of a
   page's shape. Then, in order:
   - `Refusal`: `Path`, `Unreadable`, `Problems`.
   - `render_page`: the entry point for a path. Refuses `-`, folders
     (`describe_folder`), non-`.sk8` files, and files no project
     claims (`describe_unclaimed`, `describe_stray`); otherwise
     `render_project_page`, or `render_std_page` for a file under
     `packages/skate/` that `STD_FILES` knows (`find_std_module`).
   - `render_project_page` and `name_project_file`: a project file's
     title is its import path (`lib.users`), a library's is what a
     dependent imports (`@acme.billing.money`).
   - `render_std_page` / `render_std_pages`: a standard-library file
     read *in place of* the copy built in (`build_program`), the
     second analysing the library once for many pages.
   - `write_checked`: refuses on errors, then on broken examples, then
     writes the page and refuses if writing found problems.
   - `PageWriter` and its methods: `write_page` (sections in order:
     Recipes, Types, Functions and constants, Errors), `sort_items`,
     `is_error` (types that extend `Error`, and unions of them),
     `write_type`/`write_entry`, `rewrite` and `write_link` (turning
     `[Name]` into a link via `locate` and `find_page`, or reporting
     L0012), `claim_id` (E0771 for duplicate ids),
     `report_missing_id` (E0770, with an id made by `write_id`).
   - `Site`, `Import`, `Target`, `Claim`: where a page sits among the
     pages it links to, and who owns each heading id.
   - `split_file_doc`: the `//!` cut into its first paragraph, a
     `Needs …` grants paragraph, the rest, and the recipes (from the
     first heading on).
   - `has_file_doc`: whether a source has a `//!`, which decides
     whether a standard-library page is generated or hand-written.

## Change recipes

**Change what a page shows.** Edit `PageWriter` in `src/lib.rs` and
the module comment that describes the shape. Then:

1. update the hand-written expected pages in `tests/page.rs` (the
   standard-library fixture) and `tests/project.rs` (the `shelf`
   project in `tests/fixtures/shelf/`);
2. run `make docs` to rewrite `docs/<minor>/std/`, and read the diff:
   `skate-conformance`'s `tests/std_pages.rs` fails until the
   committed pages match;
3. update `docs/0.4/tools/doc.md` and add a `CHANGELOG.md` line.

**Add a problem that stops a page.** Push a `Diagnostic` to
`PageWriter::problems` where it's found (as `report_missing_id` does),
with a new code page in `crates/skate-diagnostics/codes/`; add the code
to the `doc` list in `skate-explain`'s
`wrong_examples_produce_their_code_and_right_examples_nothing`, whose
`doc_codes` helper renders the example in place of `@skate.qr`; and add
a test in `tests/page.rs` or `tests/project.rs` with the message
written out.

**Document a new standard-library file.** Give the file a `//!`
comment in `packages/skate/`, add its page to
`docs/<minor>/contents.toml` if it isn't listed, and run `make docs`.
A file without `//!` keeps a hand-written page.

## Testing it

| target | covers |
|---|---|
| `tests/page.rs` | a standard-library page for a fixture read in place of `@skate.qr`, written out by hand in full; `--top-heading`; each problem that stops a page, with its message |
| `tests/project.rs` | a project's pages (fixture `tests/fixtures/shelf/`), links between its files, and every path `skate doc` can't document |
| `tests/cli.rs` | the binary: what goes to stdout and stderr, and exit statuses |

Also outside this crate: `skate-conformance`'s `tests/std_pages.rs`
(every committed `docs/<minor>/std/` page is what `skate doc` writes
now; the pre-commit hook runs it when a file under `packages/skate/`
is staged) and `skate-explain`'s catalogue test.

```sh
cargo nextest run -p skate-doc
cargo nextest run -p skate-conformance --test std_pages
make docs        # rewrite the standard library's pages
```

No snapshots (every expected page is written by hand), corpus folders,
fuzz targets or benches.

## Invariants and gotchas

- **A page is written only from a program with no problems**, anywhere
  in the project, its `skate.toml` or its examples; an error in another
  file stops this page too.
- **E0770 and E0771 are found only by `skate doc`.** `skate check`
  doesn't report a heading without an id or a duplicate id, so a
  project can check cleanly and still have no page. L0012 (a link that
  names nothing) is reported by both.
- **Standard-library pages are generated, never edited by hand**, for
  every file with a `//!`. Change the doc comments and run `make docs`.
- **A standard-library file is read in place of the copy built in.**
  `build_program` swaps the text in while keeping every `FileId`'s
  position (`debug_assert_eq!(id, info.id, …)`), and a file under
  `packages/skate/` that this Skate wasn't built with is refused,
  saying to rebuild. So after adding a std file, rebuild before
  `skate doc` can see it.
- **`render_std_pages` analyses once for many pages**, which is only
  equivalent to one page at a time while the texts given are the ones
  built in; if any file doesn't parse it falls back to one at a time.
- **Ids are stable, words aren't.** An item's heading id is its path in
  the file (`Redis.call`); a doc comment's heading needs one written
  (`{#id}`), and may not take an item's or a section's id.
- **Links outside the project are code, not links**: a standard-library
  or package item is written as `` `@skate.timestamp.Duration` ``,
  since there's no published address yet.

## See also

- [`../README.md`](../README.md): the map of every crate.
- [`../skate-format/README.md`](../skate-format/README.md): lays out the
  import line.
- [`../skate-check/README.md`](../skate-check/README.md): the same
  checks before a page is written.
- [`../skate-explain/README.md`](../skate-explain/README.md): the
  catalogue test that runs E0770's and E0771's examples.
- [`docs/0.4/tools/doc.md`](../../docs/0.4/tools/doc.md): the
  user-facing description of `skate doc` and `make docs`.
- [`docs/0.4/language/doc-comments.md`](../../docs/0.4/language/doc-comments.md):
  how doc comments are written.
