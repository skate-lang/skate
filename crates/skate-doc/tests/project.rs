//! `skate doc`'s pages for a project's files, written out by hand in
//! full, and what it says of each path it can't write a page for.
//!
//! The fixture, `fixtures/shelf/`, is a project of three files:
//! `index` and `lib.books` link to each other's items (one a folder up,
//! one a folder down), to a member (found at its type), to another
//! file as a whole (beside it), and to the standard library's items,
//! which have no page among the project's and so are written as code;
//! `lib.shelving` has no doc comments at all. The standard library's own
//! page is pinned in `page.rs`, and what the program prints where in
//! `cli.rs`.

use std::path::{Path, PathBuf};

use skate_doc::{Refusal, render_page, render_std_page};

const SHELF: &str = "tests/fixtures/shelf";

fn render(path: &Path) -> String {
    match render_page(path, 1) {
        Ok(page) => page,
        Err(refusal) => panic!("no page: {}", describe(refusal)),
    }
}

/// What stopped the page, as `skate doc` prints it, without colour.
fn describe(refusal: Refusal) -> String {
    match refusal {
        Refusal::Path(message) | Refusal::Unreadable(message) => message,
        Refusal::Problems { files, diagnostics } => {
            skate_diagnostics::render_human(&diagnostics, &files, false)
        }
    }
}

/// A fresh folder of its own for one test, under Cargo's temporary
/// folder, which no project claims: the repository's root `skate.toml`
/// above it claims only `tools/`.
fn make_folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("skate-doc")
        .join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("the folder");
    folder
}

/// Writes `text` at `path` under `folder`, making its folders.
fn write(folder: &Path, path: &str, text: &str) {
    let path = folder.join(path);
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("its folder");
    std::fs::write(path, text).expect("the file");
}

/// The fixture project copied into a folder of its own, to change.
fn copy_shelf(name: &str) -> PathBuf {
    let folder = make_folder(name);
    for file in [
        "skate.toml",
        "src/index.sk8",
        "src/lib/books.sk8",
        "src/lib/shelving.sk8",
    ] {
        let text = std::fs::read_to_string(Path::new(SHELF).join(file)).expect("the fixture");
        write(&folder, file, &text);
    }
    folder
}

const INDEX: &str = r#"# index

```sk8
import index [Shelf, lendFrom, returnTo];
```

A shelf of books, some of them lent out with [`lib.books.lend`](lib/books.md#lend).

**On this page:** [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Shelf`](#Shelf) · [`lendFrom`](#lendFrom) · [`returnTo`](#returnTo)

## Types {#types}

### Shelf {#Shelf}

```sk8
type Shelf = {
    books: Book[],
    loans: Loan[],
}
```

Every book on the shelf, and the ones lent out.

## Functions and constants {#functions-and-constants}

### lendFrom {#lendFrom}

```sk8
constant lendFrom = (shelf: Shelf, book: Book): Shelf
```

The [`Shelf`](#Shelf) with `book` lent out for a [`Loan.length`](lib/books.md#Loan).

### returnTo {#returnTo}

```sk8
constant returnTo = (shelf: Shelf, book: Book): Shelf
```

The [`Shelf`](#Shelf) with `book` back on it.

Source: `src/index.sk8`
"#;

const BOOKS: &str = r#"# lib.books

```sk8
import lib.books [Book, Loan, lend];
```

Books, and the loans a [`index.Shelf`](../index.md#Shelf) keeps.

**On this page:** [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Book`](#Book) · [`Loan`](#Loan) · [`lend`](#lend)

## Types {#types}

### Book {#Book}

```sk8
type Book = {
    title: string,
}
```

A book, by its title.

### Loan {#Loan}

```sk8
type Loan = {
    book: Book,
    length: Duration,
}
```

A book lent out.

- `length: Duration`: How long it's lent for: a `@skate.timestamp.Duration`, written out with
  `@skate.timestamp.Duration.toIso`.

## Functions and constants {#functions-and-constants}

### lend {#lend}

```sk8
constant lend = (book: Book): Loan
```

`book` lent for two weeks: [`lib.shelving`](shelving.md) puts it back.

Source: `src/lib/books.sk8`
"#;

/// The entrypoint is `index`, imported as any file is, and its links go
/// down into `lib/`.
#[test]
fn the_entrypoints_page_is_as_decided() {
    assert_eq!(render(&Path::new(SHELF).join("src/index.sk8")), INDEX);
}

/// A file in a folder is named by its import path, and its links go up
/// to `index`, beside it to `lib.shelving`, and to the standard
/// library's items as code.
#[test]
fn a_nested_files_page_is_as_decided() {
    assert_eq!(render(&Path::new(SHELF).join("src/lib/books.sk8")), BOOKS);
}

/// A file with no doc comments still has a page: its signatures.
#[test]
fn a_file_without_doc_comments_has_its_signatures() {
    assert_eq!(
        render(&Path::new(SHELF).join("src/lib/shelving.sk8")),
        r#"# lib.shelving

```sk8
import lib.shelving [shelve];
```

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`shelve`](#shelve)

## Functions and constants {#functions-and-constants}

### shelve {#shelve}

```sk8
constant shelve = (books: Book[], book: Book): Book[]
```

Source: `src/lib/shelving.sk8`
"#
    );
}

/// A file that exports nothing says so where its import line would be.
#[test]
fn a_file_that_exports_nothing_says_so() {
    let folder = copy_shelf("exports-nothing");
    write(&folder, "src/lib/notes.sk8", "constant unused = 1;\n");
    assert_eq!(
        render(&folder.join("src/lib/notes.sk8")),
        "# lib.notes\n\nIt exports nothing, so no other file can import from it.\n\n\
         Source: `src/lib/notes.sk8`\n"
    );
}

/// A constant's type, worked out rather than written beside it, shows a
/// union in the order the file wrote it: the program's own type first
/// here, where the standard library's would sort first.
#[test]
fn a_union_is_shown_as_written() {
    let folder = copy_shelf("union-order");
    write(
        &folder,
        "src/lib/lookups.sk8",
        "import @skate.errors [SimpleError];\n\n\
         export type NotFound extends Error = {\n    id: integer,\n    \
         getter message: string = (self) => `no {self.id}`,\n};\n\n\
         export constant pick = (missing: boolean): NotFound | SimpleError =>\n    \
         (missing) ? NotFound({ id: 1 }) : SimpleError({ reason: 'broken' });\n\n\
         export constant fallback = pick(true);\n",
    );
    let page = render(&folder.join("src/lib/lookups.sk8"));
    assert!(
        page.contains("```sk8\nconstant fallback: NotFound | SimpleError\n```"),
        "{page}"
    );
}

/// A library's file is named as a dependent imports it: its `index` by
/// the package's name, another exported file by the name and its path,
/// and a file it doesn't export by the same, with its import inside the
/// package.
#[test]
fn a_librarys_files_are_named_by_the_package() {
    let folder = make_folder("library");
    write(
        &folder,
        "skate.toml",
        &format!(
            "[project]\nskate = '{}'\n\n[package]\nname = '@acme.billing'\nversion = '0.1.0'\n\
             exports = ['index', 'money']\n",
            skate_config::read_current_minor()
        ),
    );
    write(
        &folder,
        "src/index.sk8",
        "/// The total of nothing: [money.Money] is what it counts in.\n\
         export constant total = (): integer => 0;\n",
    );
    write(
        &folder,
        "src/money.sk8",
        "export type Money = { cents: integer };\n",
    );
    write(
        &folder,
        "src/rounding.sk8",
        "export constant round = (cents: integer): integer => cents;\n",
    );
    let index = render(&folder.join("src/index.sk8"));
    assert!(
        index.starts_with("# @acme.billing\n\n```sk8\nimport @acme.billing [total];\n```\n"),
        "{index}"
    );
    // Its own files' pages are beside each other by their paths inside
    // the package.
    assert!(
        index.contains(
            "The total of nothing: [`money.Money`](money.md#Money) is what it counts in."
        ),
        "{index}"
    );
    let money = render(&folder.join("src/money.sk8"));
    assert!(
        money.starts_with(
            "# @acme.billing.money\n\n```sk8\nimport @acme.billing.money [Money];\n```\n"
        ),
        "{money}"
    );
    let rounding = render(&folder.join("src/rounding.sk8"));
    assert!(
        rounding.starts_with(
            "# @acme.billing.rounding\n\nNot exported: only `@acme.billing`'s own files import \
             it, by its path inside the package.\n\n```sk8\nimport rounding [round];\n```\n"
        ),
        "{rounding}"
    );
}

/// An error anywhere in the project stops every file's page, and says so
/// beside an error in another file.
#[test]
fn a_project_that_does_not_check_has_no_page() {
    let folder = copy_shelf("broken");
    let index = std::fs::read_to_string(folder.join("src/index.sk8")).expect("the copy");
    write(
        &folder,
        "src/index.sk8",
        &index.replacen("books: shelf.books", "books: shelf.loans", 1),
    );
    let refusal = render_page(&folder.join("src/lib/books.sk8"), 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Problems { .. }), "{refusal:?}");
    assert_eq!(
        describe(refusal),
        r#"error[E0304]: expected `Book[]`, found `Loan[]`
   ╭▸ src/index.sk8:11:20
   │
11 │     Shelf({ books: shelf.loans, loans: [...shelf.loans, lend(book)] });
   │                    ━━━━━━━━━━━ this is `Loan[]`
   │
   ├ note: Skate never converts values implicitly: a value is used where its type fits.
   ├ note: A page is written only when its whole project has no errors, so this stops `lib.books`'s page too.
   ╰ help: make this a `Book[]`

"#
    );
}

/// An error in the project's settings stops the page as one in its code
/// does, shown in `skate.toml` as `skate check` shows it.
#[test]
fn a_project_whose_settings_have_errors_has_no_page() {
    let folder = copy_shelf("broken-settings");
    write(
        &folder,
        "skate.toml",
        &format!(
            "[project]\nskate = '{}'\n\n[files]\nread = 3\n",
            skate_config::read_current_minor()
        ),
    );
    let refusal = render_page(&folder.join("src/index.sk8"), 1).unwrap_err();
    assert_eq!(
        describe(refusal),
        r#"error[E0702]: `read` is a list of files and folders, such as `['guestbook.sqlite', 'uploads/']`
  ╭▸ skate.toml:5:8
  │
5 │ read = 3
  │        ━ this is a whole number
  │
  ├ note: A page is written only when its whole project has no errors, so this stops `index`'s page too.
  ╰ help: `skate explain config` shows every setting with its default

"#
    );
}

/// A link to another file's item that file doesn't export names nothing
/// the linking file can see, as `skate check` says (L0012), and here
/// it's an error.
#[test]
fn a_link_to_another_files_private_item_is_refused() {
    let folder = copy_shelf("private-link");
    let books = std::fs::read_to_string(folder.join("src/lib/books.sk8")).expect("the copy");
    write(
        &folder,
        "src/lib/books.sk8",
        &format!("{books}\nconstant loanDays = 14;\n"),
    );
    let index = std::fs::read_to_string(folder.join("src/index.sk8")).expect("the copy");
    write(
        &folder,
        "src/index.sk8",
        &index.replacen(
            "lent out with [lib.books.lend]",
            "lent out for [lib.books.loanDays]",
            1,
        ),
    );
    let message = describe(render_page(&folder.join("src/index.sk8"), 1).unwrap_err());
    assert_eq!(
        message,
        r#"error[L0012]: this doc comment links to `lib.books.loanDays`, which its file doesn't export
  ╭▸ src/index.sk8:1:50
  │
1 │ //! A shelf of books, some of them lent out for [lib.books.loanDays].
  │                                                  ━━━━━━━━━━━━━━━━━━ not exported
  │
  ├ note: A doc comment can link to what this file's code could use: another file's item only when that file exports it.
  ╰ help: export it from its file, or write it as code (`` `lib.books.loanDays` ``) instead of a link

"#
    );
}

/// The standard library's file is found by its path under
/// `packages/skate/` when no project claims it, and read in place
/// of the copy built in: the page `render_std_page` writes.
#[test]
fn a_standard_library_file_is_found_by_its_path() {
    let folder = make_folder("standard-library");
    let fixture = include_str!("fixtures/badges.sk8");
    write(&folder, "packages/skate/qr.sk8", fixture);
    let path = folder.join("packages/skate/qr.sk8");
    let page = render(&path);
    let expected = render_std_page("@skate.qr", &path.display().to_string(), fixture, 1)
        .expect("the fixture's page");
    assert_eq!(page, expected);
    assert!(page.starts_with("# @skate.qr\n"), "{page}");
    assert!(
        page.ends_with("Source: `packages/skate/qr.sk8`\n"),
        "{page}"
    );
}

#[test]
fn standard_input_has_no_path_to_name_a_page_by() {
    let refusal = render_page(Path::new("-"), 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Path(_)), "{refusal:?}");
    assert_eq!(
        describe(refusal),
        "`skate doc` can't read a file from standard input: a page is named by where its file \
         is (`src/lib/users.sk8` is `lib.users`), and standard input has no path. Give the \
         file's path instead of `-`."
    );
}

#[test]
fn a_path_that_is_not_a_skate_file_is_refused() {
    let refusal = render_page(&Path::new(SHELF).join("skate.toml"), 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Path(_)), "{refusal:?}");
    assert_eq!(
        describe(refusal),
        "`tests/fixtures/shelf/skate.toml` isn't a Skate file: `skate doc` writes the page of a \
         `.sk8` file, such as `src/index.sk8`"
    );
}

/// A project's folder names its entrypoint as the fix; any other folder
/// can only be told to name a file.
#[test]
fn a_folder_is_refused_with_a_file_to_name() {
    let refusal = render_page(Path::new(SHELF), 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Path(_)), "{refusal:?}");
    assert_eq!(
        describe(refusal),
        "`tests/fixtures/shelf` is a folder, and `skate doc` writes one file's page: name the \
         file, such as its project's entrypoint, `skate doc tests/fixtures/shelf/src/index.sk8`"
    );
    let folder = make_folder("plain-folder");
    assert_eq!(
        describe(render_page(&folder, 1).unwrap_err()),
        format!(
            "`{}` is a folder, and `skate doc` writes one file's page: name a `.sk8` file in it",
            folder.display()
        )
    );
}

/// Without a project there's no import path to name the page by, and
/// the message doesn't say the command is only for the standard
/// library.
#[test]
fn a_file_outside_any_project_is_refused() {
    // Outside the repository, whose root `skate.toml` is above Cargo's
    // temporary folder.
    let dir = tempfile::tempdir().expect("a folder");
    let folder = dir.path();
    write(folder, "draft.sk8", "export constant one = 1;\n");
    let path = folder.join("draft.sk8");
    let refusal = render_page(&path, 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Path(_)), "{refusal:?}");
    assert_eq!(
        describe(refusal),
        format!(
            "`{}` isn't in a project: no folder above it has a `skate.toml`, and a page is named \
             by its file's import path, which starts at a project's source folder. Document a \
             file inside a project, or start one around this file with `skate init <folder>`.",
            path.display()
        )
    );
}

#[test]
fn a_file_outside_the_source_folder_is_refused() {
    let folder = copy_shelf("stray");
    write(&folder, "tools/seed.sk8", "export constant one = 1;\n");
    let path = folder.join("tools/seed.sk8");
    let refusal = render_page(&path, 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Path(_)), "{refusal:?}");
    assert_eq!(
        describe(refusal),
        format!(
            "`{}` isn't in a project: the `skate.toml` above it, in `{}`, claims only the `.sk8` \
             files under its source folder, `src/`, and a page is named by its file's import \
             path, which starts there. Move the file into that folder, or document a file that's in it.",
            path.display(),
            folder.canonicalize().unwrap().display()
        )
    );
    // One under the source folder but in a folder starting with `.` is
    // the project's, and left out of it.
    write(
        &folder,
        "src/.drafts/seed.sk8",
        "export constant one = 1;\n",
    );
    let path = folder.join("src/.drafts/seed.sk8");
    assert_eq!(
        describe(render_page(&path, 1).unwrap_err()),
        format!(
            "`{}` isn't one of its project's files, so it has no import path to name its page \
             by: a project's files are the `.sk8` files under its source folder, `src/`, leaving \
             out folders whose names start with `.`. Move the file into that folder, or document a file that's in it.",
            path.display()
        )
    );
}

/// A standard-library file under a project that doesn't claim it, as in
/// Skate's own repository, whose root `skate.toml` has `source =
/// 'tools'`: the file's page is the standard library's, not refused as
/// outside the project's source folder.
// describes: "tools/doc#standard-library"
#[test]
fn a_standard_library_file_under_a_root_project_is_still_the_standard_library_s() {
    let folder = make_folder("root-project");
    write(
        &folder,
        "skate.toml",
        &format!(
            "[project]\nskate = '{}'\nsource = 'tools'\n",
            skate_config::read_current_minor()
        ),
    );
    write(&folder, "tools/index.sk8", "export constant one = 1;\n");
    let fixture = include_str!("fixtures/badges.sk8");
    write(&folder, "packages/skate/qr.sk8", fixture);
    let path = folder.join("packages/skate/qr.sk8");
    let page = render(&path);
    let expected = render_std_page("@skate.qr", &path.display().to_string(), fixture, 1)
        .expect("the fixture's page");
    assert_eq!(page, expected);
}

/// A file in a `packages/skate/` folder that this Skate wasn't built
/// with: a newer checkout than the binary.
#[test]
fn a_standard_library_file_this_skate_lacks_is_refused() {
    let folder = make_folder("unbuilt");
    write(
        &folder,
        "packages/skate/abacus.sk8",
        "export constant one = 1;\n",
    );
    let path = folder.join("packages/skate/abacus.sk8");
    let refusal = render_page(&path, 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Path(_)), "{refusal:?}");
    assert_eq!(
        describe(refusal),
        format!(
            "`{}` is in the standard library's folder, but this Skate wasn't built with \
             `@skate.abacus`: build Skate again (`cargo build`) and run `skate doc` with the new \
             one",
            path.display()
        )
    );
}

#[test]
fn a_file_that_is_not_there_is_named() {
    let refusal = render_page(Path::new("no/such/file.sk8"), 1).unwrap_err();
    assert!(matches!(refusal, Refusal::Unreadable(_)), "{refusal:?}");
    let message = describe(refusal);
    assert!(
        message.starts_with("couldn't read no/such/file.sk8: "),
        "{message}"
    );
}
