# skate-doc

The `skate doc` program. It writes the documentation of one file, in a
project or in the standard library, as a Markdown page.

## What it's for

`skate doc src/lib/users.sk8` prints one file's page: its `//!` file
comment, then its types, functions, constants, and errors with their
signatures and `///` comments. Every heading has a stable id, and every
`[Name]` link is resolved to a page and heading. The same code writes
the standard library's reference pages, `docs/<minor>/std/*.md`. `make
docs` regenerates them, and a test checks that they're current.

The crate is a library (`src/lib.rs`, the page writer) with a thin
binary (`src/main.rs`) over it, so that tests can write a page in their
own process.

It is **not** responsible for:

- collecting doc comments, items, signatures, and links: that's
  `skate-semantics`' `docs` module (`FileDocs`, `Item`, `DocText`,
  `Link`), filled in during analysis as `Analysis::docs`;
- checking the ```` ```sk8 ```` examples in doc comments: that's
  `skate_semantics::examples::check`, which `skate check` also runs;
- the docs site, the book, or hand-written pages: those are
  `docs/site/`, `tools/docs/book.sk8`, and the pages under
  `docs/<minor>/`;
- JSON output: there's none yet, and `--format json` is refused.

## Place in the system

`skate doc` uses the pipeline up to the check stage. Its input is one
`.sk8` path. It finds the project that the file belongs to (or
recognises a file of `packages/skate/`), then parses and analyses the
whole program with `skate-syntax` and `skate-semantics`. If anything has
an error, it refuses. Otherwise, it writes Markdown to stdout. It never
compiles or runs the code.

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
  - `skate-explain`'s error index test (`render_std_page`, for E0770's
    and E0771's examples).

## Important pieces

1. **`src/main.rs`**: `Args` (the path, `--top-heading 1..=6`, a hidden
   `--name` that refuses and says what to run), and the mapping of
   `Refusal` to exit codes: `Path` → 2 (a mistake in the command line),
   `Unreadable` → 1, `Problems` → 1 after reporting them as `skate
   check` would.
2. **`src/lib.rs`**, whose module comment is the specification of a
   page's shape. Then, in order:
   - `Refusal`: `Path`, `Unreadable`, `Problems`.
   - `render_page`: the entry point for a path. It refuses `-`, folders
     (`describe_folder`), non-`.sk8` files, and files that belong to no
     project (`describe_unclaimed`, `describe_stray`). Otherwise it
     calls `render_project_page`, or `render_std_page` for a file under
     `packages/skate/` that `STD_FILES` knows (`find_std_module`).
   - `render_project_page` and `name_project_file`: a project file's
     title is its import path (`lib.users`), a library's is what a
     dependent imports (`@acme.billing.money`).
   - `render_std_page` / `render_std_pages`: a standard-library file,
     read *in place of* the built-in copy (`build_program`). The second
     function analyses the library once for many pages.
   - `write_checked`: refuses on errors, then on broken examples, then
     writes the page and refuses if writing found problems.
   - `PageWriter` and its methods: `write_page` (sections in order:
     Recipes, Types, Functions and constants, Errors), `sort_items`,
     `is_error` (types that extend `Error`, and unions of them),
     `write_type`/`write_entry`, `rewrite`, and `write_link` (turning
     `[Name]` into a link via `locate` and `find_page`, or reporting
     L0012), `claim_id` (E0771 for duplicate ids),
     `report_missing_id` (E0770, with an id made by `write_id`).
   - `Site`, `Import`, `Target`, `Claim`: where a page is, relative to
     the pages it links to, and which item has each heading id.
   - `split_file_doc`: splits the `//!` into its first paragraph, a
     `Needs …` paragraph about grants, the rest, and the recipes (from
     the first heading on).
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
3. update `docs/<minor>/tools/doc.md` and add a `CHANGELOG.md` line.

**Add a problem that stops a page.** Push a `Diagnostic` to
`PageWriter::problems` where it's found (as `report_missing_id` does),
with a new code page in `crates/skate-diagnostics/codes/`; add the code
to the `doc` list in `skate-explain`'s
`wrong_examples_produce_their_code_and_right_examples_nothing`, whose
`doc_codes` helper renders the example in place of `@skate.qr`; and add
a test in `tests/page.rs` or `tests/project.rs` that contains the whole
message.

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
is staged) and `skate-explain`'s error index test.

```sh
cargo nextest run -p skate-doc
cargo nextest run -p skate-conformance --test std_pages
make docs        # rewrite the standard library's pages
```

There are no snapshots (every expected page is written by hand), corpus
folders, fuzz targets, or benches.

## Invariants and gotchas

- **A page is written only if the program has no problems** in the
  project, its `skate.toml`, or its examples. An error in another file
  stops this page too.
- **E0770 and E0771 are found only by `skate doc`.** `skate check`
  doesn't report a heading without an id or a duplicate id, so a
  project can check cleanly and still have no page. L0012 (a link that
  names nothing) is reported by both.
- **Standard-library pages are generated, never edited by hand**, for
  every file with a `//!`. Change the doc comments and run `make docs`.
- **A standard-library file is read in place of the copy built in.**
  `build_program` replaces the text and keeps every `FileId`'s position
  (`debug_assert_eq!(id, info.id, …)`). It refuses a file under
  `packages/skate/` that this Skate wasn't built with, and says to
  rebuild. So after you add a std file, rebuild before you run `skate
  doc` on it.
- **`render_std_pages` analyses once for many pages**, which gives the
  same pages as one analysis per page only if the given texts are the
  built-in ones. If any file doesn't parse, it writes the pages one at a
  time.
- **Ids are stable, but the words of a heading aren't.** An item's
  heading id is its path in the file (`Redis.call`). A heading in a doc
  comment needs a written id (`{#id}`), which can't be the same as an
  item's or a section's.
- **Links outside the project are code, not links**: a standard-library
  or package item is written as `` `@skate.timestamp.Duration` ``,
  since there's no published address yet.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-format/README.md`](../skate-format/README.md): lays out the
  import line.
- [`../skate-check/README.md`](../skate-check/README.md): the same
  checks before a page is written.
- [`../skate-explain/README.md`](../skate-explain/README.md): the
  error index test that runs E0770's and E0771's examples.
- `docs/<minor>/tools/doc.md`: the
  user-facing description of `skate doc` and `make docs`.
- `docs/<minor>/language/doc-comments.md`:
  how doc comments are written.
