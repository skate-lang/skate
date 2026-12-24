//! `skate doc`'s page for a small standard-library file, written out by
//! hand in full, and each problem that stops it, with its message. A
//! project's pages, and what `skate doc` says of a path it can't
//! document, are in `project.rs`.
//!
//! The fixture stands in for `@skate.qr`, a file nothing else in the
//! standard library imports, so reading it in that file's place changes
//! nothing else. It has a `//!` with a recipe under a heading and a
//! heading below that, a union with a documented alternative, a record
//! type with a documented field and a private one, an associated and a
//! `self` function, a constant, an error type, and `[Name]` links to
//! items of its own, to a member, and to two other files' items, each
//! linked at its heading on the page `skate doc` writes, and to a whole
//! file (`[@skate.toml.sk8]`), shown as code imports it and linked to
//! its page. (A link to a
//! page written by hand goes to the page alone, but every
//! standard-library file has a `//!` now, so no file can show it.)

use skate_doc::{Refusal, render_std_page};

const FIXTURE: &str = include_str!("fixtures/badges.sk8");
const PATH: &str = "tests/fixtures/badges.sk8";

fn render(source: &str, top_heading: usize) -> String {
    match render_std_page("@skate.qr", PATH, source, top_heading) {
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

/// The problems a changed fixture has: `from` replaced by `to`, once.
fn refuse(from: &str, to: &str) -> String {
    assert!(FIXTURE.contains(from), "the fixture has `{from}`");
    let source = FIXTURE.replacen(from, to, 1);
    match render_std_page("@skate.qr", PATH, &source, 1) {
        Ok(page) => panic!("a page was written:\n{page}"),
        Err(refusal) => describe(refusal),
    }
}

const PAGE: &str = r#"# @skate.qr

```sk8
import @skate.qr [Colour, Badge, maximumLength, TooLong];
```

Badges: short labels for a page, drawn as text. [`Badge.create`](#Badge.create)
makes one.

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`Badge`](#Badge) · [`Badge.create`](#Badge.create) · [`Colour`](#Colour) · [`TooLong`](#TooLong) · [`draw`](#Badge.draw) · [`maximumLength`](#maximumLength)

A badge is made once and drawn wherever it's wanted, and drawing
one is cheap: see [`Badge.draw`](#Badge.draw).

## Recipes {#recipes}

### Draw a badge {#draw-a-badge}

```sk8
constant badge = Badge.create('new') ?? panic('a badge');
constant drawn = badge.draw();
```

#### In colour {#in-colour}

Give [`Badge.create`](#Badge.create) a [`Colour`](#Colour).

## Types {#types}

### Colour {#Colour}

```sk8
type Colour = 'plain' | 'loud'
```

How a badge is coloured.

- `'plain'`: The page's own colour.

### Badge {#Badge}

```sk8
type Badge = {
    text: string,
    colour: Colour,
    …
}
```

A label: its text and its colour, shown for a [`Duration`](timestamp.md#Duration) and read
with [`Toml.decode`](toml.md#Toml.decode) from [`@skate.toml`](toml.md).

- `text: string`: What it says, at most [`maximumLength`](#maximumLength) characters.

#### Badge.create {#Badge.create}

```sk8
constant Badge.create = (text: string, colour: Colour = 'plain'): Result<Badge, TooLong>
```

A badge saying `text`, or a [`TooLong`](#TooLong).

#### draw {#Badge.draw}

```sk8
constant draw = (self: Badge): string
```

The badge as text, `[new]`.

## Functions and constants {#functions-and-constants}

### maximumLength {#maximumLength}

```sk8
constant maximumLength: integer
```

The longest text a badge holds.

## Errors {#errors}

### TooLong {#TooLong}

```sk8
type TooLong extends Error = {
    length: integer,
    getter message: string,
}
```

A badge's text was longer than [`maximumLength`](#maximumLength).

Source: `packages/skate/qr.sk8`
"#;

#[test]
fn the_page_is_as_decided() {
    assert_eq!(render(FIXTURE, 1), PAGE);
}

/// A second paragraph beginning `Needs ` (the grants the file needs) goes
/// straight under the import line, ahead of the first; any other second
/// paragraph stays with the rest of the `//!`, after the names.
#[test]
fn a_needs_paragraph_goes_under_the_import_line() {
    let summary = "Badges: short labels for a page, drawn as text. [`Badge.create`](#Badge.create)\nmakes one.\n\n";
    let with = |paragraph: &str| {
        FIXTURE.replacen(
            "//! makes one.\n",
            &format!("//! makes one.\n//!\n//! {paragraph}\n"),
            1,
        )
    };
    let expected = PAGE.replacen(summary, &format!("Needs no grants.\n\n{summary}"), 1);
    assert_eq!(render(&with("Needs no grants."), 1), expected);

    let page = render(&with("Needed by every page."), 1);
    let names = page.find("**All names:**").expect("the names");
    let paragraph = page.find("Needed by every page.").expect("the paragraph");
    assert!(names < paragraph, "{page}");
}

/// The same page a level down, as it sits under a part's heading in the
/// book: every heading one `#` longer, the `//!`'s own too.
#[test]
fn a_top_heading_moves_every_heading_down() {
    let expected = r#"## @skate.qr

```sk8
import @skate.qr [Colour, Badge, maximumLength, TooLong];
```

Badges: short labels for a page, drawn as text. [`Badge.create`](#Badge.create)
makes one.

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`Badge`](#Badge) · [`Badge.create`](#Badge.create) · [`Colour`](#Colour) · [`TooLong`](#TooLong) · [`draw`](#Badge.draw) · [`maximumLength`](#maximumLength)

A badge is made once and drawn wherever it's wanted, and drawing
one is cheap: see [`Badge.draw`](#Badge.draw).

### Recipes {#recipes}

#### Draw a badge {#draw-a-badge}

```sk8
constant badge = Badge.create('new') ?? panic('a badge');
constant drawn = badge.draw();
```

##### In colour {#in-colour}

Give [`Badge.create`](#Badge.create) a [`Colour`](#Colour).

### Types {#types}

#### Colour {#Colour}

```sk8
type Colour = 'plain' | 'loud'
```

How a badge is coloured.

- `'plain'`: The page's own colour.

#### Badge {#Badge}

```sk8
type Badge = {
    text: string,
    colour: Colour,
    …
}
```

A label: its text and its colour, shown for a [`Duration`](timestamp.md#Duration) and read
with [`Toml.decode`](toml.md#Toml.decode) from [`@skate.toml`](toml.md).

- `text: string`: What it says, at most [`maximumLength`](#maximumLength) characters.

##### Badge.create {#Badge.create}

```sk8
constant Badge.create = (text: string, colour: Colour = 'plain'): Result<Badge, TooLong>
```

A badge saying `text`, or a [`TooLong`](#TooLong).

##### draw {#Badge.draw}

```sk8
constant draw = (self: Badge): string
```

The badge as text, `[new]`.

### Functions and constants {#functions-and-constants}

#### maximumLength {#maximumLength}

```sk8
constant maximumLength: integer
```

The longest text a badge holds.

### Errors {#errors}

#### TooLong {#TooLong}

```sk8
type TooLong extends Error = {
    length: integer,
    getter message: string,
}
```

A badge's text was longer than [`maximumLength`](#maximumLength).

Source: `packages/skate/qr.sk8`
"#;
    assert_eq!(render(FIXTURE, 2), expected);
}

/// Headings stop at `######`: at level 5 the sections are `######`, and
/// so is everything below them.
#[test]
fn no_heading_is_deeper_than_six() {
    let page = render(FIXTURE, 5);
    let headings: Vec<&str> = page.lines().filter(|line| line.starts_with('#')).collect();
    assert_eq!(
        headings,
        [
            "##### @skate.qr",
            "###### Recipes {#recipes}",
            "###### Draw a badge {#draw-a-badge}",
            "###### In colour {#in-colour}",
            "###### Types {#types}",
            "###### Colour {#Colour}",
            "###### Badge {#Badge}",
            "###### Badge.create {#Badge.create}",
            "###### draw {#Badge.draw}",
            "###### Functions and constants {#functions-and-constants}",
            "###### maximumLength {#maximumLength}",
            "###### Errors {#errors}",
            "###### TooLong {#TooLong}",
        ]
    );
}

#[test]
fn a_file_with_errors_has_no_page() {
    assert_eq!(
        refuse("drawn: 0 }", "drawn: '0' }"),
        r#"error[E0304]: expected `integer`, found `string`
   ╭▸ tests/fixtures/badges.sk8:39:44
   │
39 │     return ok(Badge({ text, colour, drawn: '0' }));
   │                                            ━━━ this is `string`
   │
   ├ note: Skate never converts values implicitly: a value is used where its type fits.
   ╰ help: convert it: `integer.parse('0')`, which returns a `Result`, since the text may not be a number

"#
    );
}

#[test]
fn a_file_that_does_not_parse_has_no_page() {
    assert_eq!(
        refuse("export constant draw", "export constant draw draw"),
        r#"error[E0100]: expected `=` and a value, found the name `draw`
   ╭▸ tests/fixtures/badges.sk8:43:22
   │
43 │ export constant draw draw = (self: Badge): string => `[{self.text}]`;
   │                      ━━━━ expected `=` and a value
   │
   ├ note: A declaration gives its name a value with `=`.
   ╰ help: add `=` between them: `constant total = 5;`

"#
    );
}

/// The `//!`'s recipe is checked as `skate check` checks a project's
/// examples, with what the file exports in scope.
#[test]
fn a_broken_example_has_no_page() {
    assert_eq!(
        refuse("badge.draw();", "badge.drawIt();"),
        r#"error[E0325]: `Badge` has no field, property, or function `drawIt`
   ╭▸ tests/fixtures/badges.sk8:11:28
   │
11 │ //! constant drawn = badge.drawIt();
   │                            ━━━━━━ not a member of `Badge`
   │
   ├ note: What `Badge` has: `text`, `colour`, `drawn`, `draw`.
   ├ note: This is in a ```sk8 example in a doc comment. `skate check` checks each one as code at the top level of a test file, with what this file exports in scope.
   ╰ help: did you mean `drawn`?

"#
    );
}

/// `skate check` warns of a link to nothing (L0012) in a project's
/// files, and says nothing of the standard library's; a page can't have
/// one, so here it's an error.
#[test]
fn a_link_to_nothing_offers_the_nearest_name() {
    assert_eq!(
        refuse("see [Badge.draw]", "see [Badge.drew]"),
        r#"error[L0012]: this doc comment links to `Badge.drew`, which isn't a name this file can see
  ╭▸ tests/fixtures/badges.sk8:5:24
  │
5 │ //! one is cheap: see [Badge.drew].
  │                        ━━━━━━━━━━ names nothing
  │
  ╰ note: `[Name]` in a doc comment links to what `Name` means in this file's code: a name it declares or imports, a member such as `Money.cents`, a full path such as `@skate.http.Request`, or a whole file such as `@skate.http.sk8`.
help: link to `Badge.draw`
  ╭╴
5 - //! one is cheap: see [Badge.drew].
5 + //! one is cheap: see [Badge.draw].
  ╰╴

"#
    );
}

/// A link to a file's own private field resolves, as it does in any
/// file, but the page doesn't show the field, so there's nowhere for it
/// to go.
#[test]
fn a_link_to_what_the_page_leaves_out_is_refused() {
    assert_eq!(
        refuse("see [Badge.draw]", "see [Badge.drawn]"),
        r#"error[L0012]: this doc comment links to `Badge.drawn`, which `@skate.qr` doesn't export, so its page has no heading for it
  ╭▸ tests/fixtures/badges.sk8:5:24
  │
5 │ //! one is cheap: see [Badge.drawn].
  │                        ━━━━━━━━━━━ not exported
  │
  ├ note: A page shows what its file exports, and a link goes to a heading on one.
  ╰ help: make it public by taking away its `private`, or write it as code (`` `Badge.drawn` ``) instead of a link

"#
    );
}

#[test]
fn a_heading_without_an_id_is_given_one() {
    assert_eq!(
        refuse("# Draw a badge {#draw-a-badge}", "# Draw a badge"),
        r#"error[E0770]: the heading `Draw a badge` has no id, so nothing can link to it
  ╭▸ tests/fixtures/badges.sk8:7:5
  │
7 │ //! # Draw a badge
  │     ━━━━━━━━━━━━━━ needs an id
  │
  ╰ note: Every heading on a page ends with an id, `{#id}`. Links and the contents use the id, so they still find the heading when its words change.
help: give it one: `Draw a badge {#draw-a-badge}`
  ╭╴
7 │ //! # Draw a badge {#draw-a-badge}
  ╰╴                   +++++++++++++++

"#
    );
}

#[test]
fn two_headings_cannot_share_an_id() {
    assert_eq!(
        refuse("## In colour {#in-colour}", "## In colour {#draw-a-badge}"),
        r#"error[E0771]: `draw-a-badge` is the id of two headings on `@skate.qr`'s page
   ╭▸ tests/fixtures/badges.sk8:14:5
   │
 7 │ //! # Draw a badge {#draw-a-badge}
   │     ────────────────────────────── the first
   ‡
14 │ //! ## In colour {#draw-a-badge}
   │     ━━━━━━━━━━━━━━━━━━━━━━━━━━━━ a second heading with this id
   │
   ╰ help: give one of them another id

"#
    );
}

#[test]
fn a_heading_cannot_have_an_items_id() {
    assert_eq!(
        refuse("## In colour {#in-colour}", "## In colour {#Badge}"),
        r#"error[E0771]: `Badge` is the id of two headings on `@skate.qr`'s page
   ╭▸ tests/fixtures/badges.sk8:14:5
   │
14 │ //! ## In colour {#Badge}
   │     ━━━━━━━━━━━━━━━━━━━━━ a second heading with this id
   ‡
29 │ export type Badge = {
   │             ───── this item's heading has it
   │
   ╰ help: give the heading in the doc comment another id: an item's heading has the item's name as its id

"#
    );
}

#[test]
fn a_heading_cannot_have_a_sections_id() {
    assert_eq!(
        refuse("## In colour {#in-colour}", "## In colour {#types}"),
        r#"error[E0771]: `types` is the id of two headings on `@skate.qr`'s page
   ╭▸ tests/fixtures/badges.sk8:14:5
   │
14 │ //! ## In colour {#types}
   │     ━━━━━━━━━━━━━━━━━━━━━ a second heading with this id
   │
   ├ note: `types` is the id of the page's Types section.
   ╰ help: give the heading in the doc comment another id

"#
    );
}
