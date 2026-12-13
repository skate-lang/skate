//! Markup templates: `` html`<li>{user.name}</li>` `` and
//! `` xml`<loc>{url}</loc>` ``.
//!
//! The compiler parses each template's markup with [`parse`]: a strict
//! parser that never repairs markup the way browsers do. One engine reads
//! both [`Grammar`]s: XML's is the core, and HTML's is that core plus void
//! elements, attributes without a value, raw-text elements, and the places
//! where HTML reads a URL or runs a script. It decides every
//! interpolation's context (element text, an attribute value, a part of a
//! URL) or reports why the interpolation can't be there. The renderer
//! escapes each interpolation with [`escape`] for its context, so the
//! tables here are the only ones, and [`check_document`] checks a whole
//! XML document before it's sent.
//!
//! This crate knows nothing else about Skate: a template is a list of
//! [`Segment`]s, and errors point into them by [`Loc`].

mod attrs;
mod document;
mod entities;
mod escape;
mod names;
mod parse;
mod references;
mod url;

pub use attrs::{is_library_attribute, to_data_attribute, to_dataset_key};
pub use document::check_document;
pub use escape::{BLOCKED_URL, escape, escape_text};
pub use parse::parse;
pub use url::{is_safe_url, names_other_site, scheme as url_scheme};

use std::ops::Range;

/// A template's parts in order: literal text (already unescaped from
/// Skate's `` \` ``, `\{`, `\\`), interpolations, and placeholders. An
/// interpolation or placeholder always has a text segment on each side,
/// empty if need be. Both are placed and escaped alike; errors name each
/// as written, so the reader sees which one they wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment<'a> {
    Text(&'a str),
    /// An interpolation as written, braces included: `{user.name}`.
    Interpolation(&'a str),
    /// A placeholder as written, braces included: `{$name}`.
    Placeholder(&'a str),
}

/// The language a template is written in. XML's grammar is the core
/// both share; HTML adds its own forms to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grammar {
    Html,
    Xml,
}

/// A place in a template: a byte range in a text segment, or (with an
/// empty range) a whole interpolation segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loc {
    pub segment: usize,
    pub range: Range<usize>,
}

/// Where an interpolation sits, which decides how its value is escaped.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    /// Element content: text is escaped; `Html` is inserted as markup.
    Text,
    /// The content of `<textarea>` or `<title>`: text only.
    EscapableText,
    /// Part of a quoted attribute value, or all of it.
    Attribute,
    /// The start of a URL attribute's value: scheme-checked.
    UrlWhole,
    /// After a `/` or `:` in a URL: percent-encoded as one path
    /// segment, `/` included.
    UrlPath,
    /// After a `?` or `#` in a URL: percent-encoded as a component.
    UrlQuery,
    /// The whole body of a `<script>` whose `type` is
    /// `application/json` or `application/ld+json`: JSON text, written
    /// from the value before it gets here, with what could end the
    /// script or confuse a browser written as `\uXXXX`.
    JsonScript,
    /// XML element content: text is escaped, with a carriage return as
    /// a reference; `Xml` is inserted as markup.
    XmlText,
    /// Part of a quoted XML attribute value, or all of it: escaped, with
    /// a tab, line feed, and carriage return as references.
    XmlAttribute,
}

impl Context {
    /// Whether the interpolation is in element content, where its own
    /// language's markup goes in as markup.
    pub fn is_content(self) -> bool {
        matches!(self, Context::Text | Context::XmlText)
    }

    /// Whether it's XML's: a `boolean` is written as `true` or `false`
    /// there, since XML has no attribute without a value.
    pub fn is_xml(self) -> bool {
        matches!(self, Context::XmlText | Context::XmlAttribute)
    }
}

/// An interpolation or placeholder, and how its value is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interpolation {
    /// The interpolation's segment index.
    pub segment: usize,
    pub context: Context,
    /// The element the interpolation is in (lowercase), for messages.
    pub element: String,
    /// The attribute it's in, as written.
    pub attribute: Option<String>,
    /// Whether a value starting this URL is loaded as the page's own, so
    /// must be a `ResourceUrl`.
    pub resource: Resource,
    /// Set when the interpolation is an attribute's whole quoted value: the
    /// attribute's text is then the interpolation's to write (a `boolean`
    /// or `null` value can leave it out), not the surrounding text's.
    pub whole: Option<WholeAttribute>,
}

impl Interpolation {
    /// What writing its value needs to know.
    pub fn slot(&self) -> Slot {
        Slot {
            context: self.context,
            whole: self.whole.clone(),
            attribute: self.attribute.clone(),
        }
    }
}

/// Whether an attribute's URL is loaded as the page's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    /// A link, or not a URL: `<a href>`, `<link rel="canonical" href>`.
    No,
    /// Loaded: `<script src>`, `<link rel="stylesheet" href>`.
    Loaded,
    /// A `<link href>` whose `rel` is missing, has an interpolation, or
    /// holds a token neither loading nor naming an address: treated as
    /// loading, since the checker can't tell.
    Assumed,
}

/// Where a value goes in a template, which decides how it's written.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
pub struct Slot {
    pub context: Context,
    pub whole: Option<WholeAttribute>,
    /// The attribute it's in, as written, for messages.
    pub attribute: Option<String>,
}

/// A value to write in a slot: text, or (for an attribute that is there
/// or not) a `boolean` or `null`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill<'a> {
    Text(&'a str),
    Bool(bool),
    Null,
}

impl Slot {
    /// Writes `value`, escaped for the slot's context. A whole attribute
    /// is written with its name: in HTML bare for `true`, left out for
    /// `false` and `null`; in XML left out for `null`, and with `true`
    /// or `false` as its value. Returns `false` when a URL was blocked
    /// (it's written as [`BLOCKED_URL`]).
    pub fn write(&self, value: Fill<'_>, out: &mut String) -> bool {
        let value = match value {
            Fill::Bool(value) if self.context.is_xml() => {
                Fill::Text(if value { "true" } else { "false" })
            }
            value => value,
        };
        let text = match (&self.whole, value) {
            (Some(attribute), Fill::Bool(true)) => {
                out.push_str(&attribute.bare);
                return true;
            }
            (Some(_), Fill::Bool(false) | Fill::Null) | (None, Fill::Null) => return true,
            (None, Fill::Bool(value)) => {
                if value {
                    "true"
                } else {
                    "false"
                }
            }
            (_, Fill::Text(text)) => text,
        };
        if let Some(attribute) = &self.whole {
            out.push_str(&attribute.open);
        }
        let allowed = escape(self.context, text, out).is_some();
        if let Some(attribute) = &self.whole {
            out.push_str(&attribute.close);
        }
        allowed
    }
}

/// An attribute whose quoted value is one interpolation: `·disabled="{x}"`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WholeAttribute {
    /// Up to the value: the space before the name, the name, `=` and the
    /// opening quote.
    pub open: String,
    /// The attribute without a value: the space and the name.
    pub bare: String,
    /// The closing quote.
    pub close: String,
}

/// The output in order: literal markup, written as is, and interpolations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Markup(String),
    Interpolation(Interpolation),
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
    /// A help the caller can write in place of the last of `helps`:
    /// the start tag rewritten to pass the interpolations' values through
    /// `data-*` attributes. Only the caller knows each interpolation's
    /// expression, which names its attribute.
    pub data_help: Option<DataHelp>,
    /// A help the caller can write in place of the last of `helps`:
    /// the start tag as written, twice, with its `hx-trigger` value
    /// replaced by fixed text. Only the caller has the tag's text.
    pub trigger_help: Option<TriggerHelp>,
}

/// A start tag whose `hx-trigger` value the help replaces with fixed
/// text, choosing between two whole templates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerHelp {
    /// The start of the `<` that opens the tag, and the end of the `>`
    /// that closes it.
    pub tag: (Loc, Loc),
    /// The start of the value's first character and the end of its last.
    pub value: (Loc, Loc),
    /// What follows the start tag in the help: `…</div>`, or nothing
    /// for a void element.
    pub rest: String,
}

/// A start tag rewritten to read the values of the interpolations a client
/// library would run from `data-*` attributes instead:
/// ``<button data-name="{name}" x-on:click="greet($el.dataset.name)">``.
/// A place is a [`Loc`] whose start or end is meant, as each field says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataHelp {
    /// The start of the `<` that opens the tag, and the end of the `>`
    /// that closes it.
    pub tag: (Loc, Loc),
    /// Where the `data-*` attributes go (its start): straight after
    /// the element's name.
    pub insert: Loc,
    /// Every interpolation in the tag a library would run, in order.
    pub reads: Vec<DataRead>,
    /// Where `js:` goes (their starts) to make a JSON value code, which
    /// can then read the element (`hx-vals`, `hx-headers`).
    pub script_prefixes: Vec<Loc>,
    /// The tag's attribute names, lowercase, so a `data-*` name already
    /// taken isn't chosen again.
    pub attributes: Vec<String>,
}

/// One interpolation whose value the rewritten tag reads from a `data-*`
/// attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRead {
    /// The interpolation's segment.
    pub interpolation: usize,
    /// What the read replaces, from the start of the first to the end
    /// of the second: the interpolation, or a string literal that is just
    /// the interpolation (`'{name}'`). `None` when the interpolation is
    /// part of a longer string or text the tag can't be rewritten around.
    pub replace: Option<(Loc, Loc)>,
    /// What reads the element's data attributes in that code:
    /// `$el.dataset` or `this.dataset`.
    pub dataset: &'static str,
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
