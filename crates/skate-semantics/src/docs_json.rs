//! The documentation of a program's files as JSON, for tools that build
//! pages from it.
//!
//! The JSON is a public interface, versioned by [`SCHEMA_VERSION`] as the
//! diagnostics JSON is: additive changes (new fields, new `kind` values)
//! keep the version, anything else bumps it. A reader that meets a
//! `kind` it doesn't know should show the item as it would any other.
//!
//! ```json
//! {
//!   "schemaVersion": 3,
//!   "files": [
//!     {
//!       "id": "@skate.timestamp.sk8",
//!       "doc": { "markdown": "Points and spans of time.", "links": [] },
//!       "items": [
//!         {
//!           "id": "@skate.timestamp.Duration.toIso",
//!           "path": ["Duration", "toIso"],
//!           "kind": "selfFunction",
//!           "exported": true,
//!           "signature": "constant toIso = (self: Duration): string",
//!           "doc": {
//!             "markdown": "The span as ISO 8601, such as `PT1H30M`. See [Duration.parse].",
//!             "links": [
//!               { "text": "Duration.parse", "start": 48, "end": 64,
//!                 "target": "@skate.timestamp.Duration.parse" }
//!             ]
//!           }
//!         }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! - **`id`** names a file or an item the same way in every version of
//!   the program, which is what a page and a link find it by; the scheme
//!   is in [`crate::docs`]. A file's ends in `.sk8`, so it is never an
//!   item's. `path` is the item's part of it, split, so a reader never
//!   has to split an id (a file's id has dots of its own).
//! - **`kind`** is `type`, `constant`, `function`, `selfFunction`,
//!   `property`, `associated`, `hook`, `field`, `getter`, `setter` or
//!   `member` (of a union).
//! - **`exported`** says whether other files can use the item: an
//!   exported declaration, or a member of an exported type that isn't
//!   `private`.
//! - **`signature`** is the declaration on one line, without a body or
//!   a value: a reference for the reader, not something to parse.
//! - **`doc`** is `null` when the item has no doc comment. `markdown` is
//!   CommonMark, without raw HTML. Each link is a `[Name]` in it: `start`
//!   and `end` are byte offsets of the brackets in `markdown`, and
//!   `target` is the id it names, or `null` when it names nothing.
//!
//! Every item that can be documented is listed, documented or not, in
//! the order the file declares them.

use serde::Serialize;
use skate_diagnostics::FileId;

use crate::Analysis;
use crate::docs::{DocText, FileDocs, Item};

/// Version of the JSON shape produced by [`render`]. 2: a file's `id`,
/// and a link's `target` that names a whole file, end in `.sk8`
/// (`@skate.http.sk8`). 3: the `kind` of a union's member is `member`,
/// where it was `alternative`.
pub const SCHEMA_VERSION: u32 = 3;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    schema_version: u32,
    files: Vec<JsonFile<'a>>,
}

#[derive(Serialize)]
struct JsonFile<'a> {
    id: String,
    doc: Option<JsonDoc<'a>>,
    items: Vec<JsonItem<'a>>,
}

#[derive(Serialize)]
struct JsonItem<'a> {
    id: &'a str,
    path: &'a [String],
    kind: &'static str,
    exported: bool,
    signature: &'a str,
    doc: Option<JsonDoc<'a>>,
}

#[derive(Serialize)]
struct JsonDoc<'a> {
    markdown: &'a str,
    links: Vec<JsonLink<'a>>,
}

#[derive(Serialize)]
struct JsonLink<'a> {
    text: &'a str,
    start: usize,
    end: usize,
    target: Option<&'a str>,
}

/// The documentation of `files`, in the order given, as one
/// pretty-printed JSON document.
pub fn render(analysis: &Analysis, files: &[FileId]) -> String {
    let files = files
        .iter()
        .filter_map(|file| analysis.docs.file(*file))
        .map(file)
        .collect();
    let document = Document {
        schema_version: SCHEMA_VERSION,
        files,
    };
    serde_json::to_string_pretty(&document).expect("documentation serialises")
}

fn file(docs: &FileDocs) -> JsonFile<'_> {
    JsonFile {
        id: crate::docs::file_id(&docs.module),
        doc: docs.doc.as_ref().map(doc),
        items: docs.items.iter().map(item).collect(),
    }
}

fn item(item: &Item) -> JsonItem<'_> {
    JsonItem {
        id: &item.id,
        path: &item.path,
        kind: item.kind.as_str(),
        exported: item.exported,
        signature: &item.signature,
        doc: item.doc.as_ref().map(doc),
    }
}

fn doc(text: &DocText) -> JsonDoc<'_> {
    JsonDoc {
        markdown: &text.markdown,
        links: text
            .links
            .iter()
            .map(|link| JsonLink {
                text: &link.text,
                start: link.range.start,
                end: link.range.end,
                target: link.target.as_deref(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Program;

    /// The whole shape, written out by hand for a small file: a file doc,
    /// a documented type with a link, a link to the file itself (its id
    /// ending in `.sk8`, never an item's), an undocumented member, an
    /// unresolved link (`null`), offsets of the brackets in the Markdown.
    #[test]
    fn the_shape_is_as_documented() {
        let mut program = Program::new();
        let file = program.add_file(
            "lib.money",
            "src/lib/money.sk8",
            "//! Money. See [lib.money.sk8].

/// An amount; see [Money.cents] and [Nope].
export type Money = {
    cents: integer,
};
"
            .to_string(),
        );
        let analysis = crate::analyze(&program);
        let json: serde_json::Value = serde_json::from_str(&render(&analysis, &[file])).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "schemaVersion": 3,
                "files": [{
                    "id": "lib.money.sk8",
                    "doc": {
                        "markdown": "Money. See [lib.money.sk8].",
                        "links": [
                            { "text": "lib.money.sk8", "start": 11, "end": 26, "target": "lib.money.sk8" },
                        ],
                    },
                    "items": [
                        {
                            "id": "lib.money.Money",
                            "path": ["Money"],
                            "kind": "type",
                            "exported": true,
                            "signature": "type Money = { … }",
                            "doc": {
                                "markdown": "An amount; see [Money.cents] and [Nope].",
                                "links": [
                                    { "text": "Money.cents", "start": 15, "end": 28, "target": "lib.money.Money.cents" },
                                    { "text": "Nope", "start": 33, "end": 39, "target": null },
                                ],
                            },
                        },
                        {
                            "id": "lib.money.Money.cents",
                            "path": ["Money", "cents"],
                            "kind": "field",
                            "exported": true,
                            "signature": "cents: integer",
                            "doc": null,
                        },
                    ],
                }],
            })
        );
    }
}
