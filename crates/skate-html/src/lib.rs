//! HTML templates: `` html`<li>{user.name}</li>` ``.
//!
//! The compiler parses each template's HTML with [`parse`]: a strict
//! parser that follows HTML's writing rules and never repairs markup the
//! way browsers do. It decides every hole's context (element text, an
//! attribute value, a part of a URL) or reports why the hole can't be
//! there. The renderer escapes each hole with [`escape`] for its
//! context, so the tables here are the only ones.
//!
//! This crate knows nothing else about Skate: a template is a list of
//! [`Segment`]s, and errors point into them by [`Loc`].

mod attrs;
mod escape;
mod parse;
mod url;

pub use escape::{BLOCKED_URL, escape, escape_text};
pub use parse::parse;
pub use url::is_safe_url;

use std::ops::Range;

/// A template's parts in order: literal text (already unescaped from
/// Skate's `` \` ``, `\{`, `\\`) and holes (holes and placeholders alike).
/// A hole always has a text segment on each side, empty if need be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment<'a> {
    Text(&'a str),
    Hole,
}

/// A place in a template: a byte range in a text segment, or (with an
/// empty range) a whole hole segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loc {
    pub segment: usize,
    pub range: Range<usize>,
}

/// Where a hole sits, which decides how its value is escaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    /// Element content: text is escaped; `Html` is inserted as markup.
    Text,
    /// The content of `<textarea>` or `<title>`: text only.
    EscapableText,
    /// Part of a quoted attribute value, or all of it.
    Attribute,
    /// The start of a URL attribute's value: scheme-checked.
    UrlWhole,
    /// After a `/` or `:` in a URL: percent-encoded as a path.
    UrlPath,
    /// After a `?` or `#` in a URL: percent-encoded as a component.
    UrlQuery,
}

/// A hole and how to fill it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hole {
    /// The hole's segment index.
    pub segment: usize,
    pub context: Context,
    /// The element the hole is in (lowercase), for messages.
    pub element: String,
    /// The attribute it's in, as written.
    pub attribute: Option<String>,
    /// Set when the hole is an attribute's whole quoted value: the
    /// attribute's text is then the hole's to write (a `boolean` or
    /// `null` value can leave it out), not the surrounding text's.
    pub whole: Option<WholeAttribute>,
}

/// An attribute whose quoted value is one hole: `·disabled="{x}"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholeAttribute {
    /// Up to the value: the space before the name, the name, `=` and the
    /// opening quote.
    pub open: String,
    /// The attribute without a value: the space and the name.
    pub bare: String,
    /// The closing quote.
    pub close: String,
}

/// The output in order: literal markup, written as is, and holes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Markup(String),
    Hole(Hole),
}

#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub items: Vec<Item>,
    pub errors: Vec<HtmlError>,
}

/// One error, in the shape of a Skate diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlError {
    pub code: &'static str,
    pub message: String,
    pub primary: Loc,
    pub label: String,
    pub secondary: Vec<(Loc, String)>,
    pub notes: Vec<String>,
    pub helps: Vec<String>,
    pub fix: Option<Fix>,
}

/// A mechanical fix: text to put in place of each range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub message: String,
    pub edits: Vec<(Loc, String)>,
}

/// The elements written as a start tag only.
pub const VOID_ELEMENTS: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];
