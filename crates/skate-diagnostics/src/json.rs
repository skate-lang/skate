//! Rendering diagnostics as JSON for tools (`--format=json`).
//!
//! The JSON is a public interface used by `skate fix`, the language
//! server, the MCP server and third-party tools, so its shape is versioned
//! by [`SCHEMA_VERSION`]. Additive changes (new optional fields) keep the
//! version; anything else bumps it.
//!
//! ```json
//! {
//!   "schemaVersion": 1,
//!   "diagnostics": [
//!     {
//!       "level": "error",
//!       "code": "E0001",
//!       "message": "missing `;` after the declaration",
//!       "labels": [
//!         {
//!           "primary": true,
//!           "message": "expected `;` here",
//!           "span": {
//!             "file": "src/index.sk8",
//!             "start": 20, "end": 20,
//!             "startLine": 1, "startColumn": 21,
//!             "endLine": 1, "endColumn": 21
//!           }
//!         }
//!       ],
//!       "notes": ["every statement in Skate ends with `;`"],
//!       "help": [
//!         {
//!           "message": "add a semicolon",
//!           "applicability": "mechanical",
//!           "edits": [{ "span": { "file": "src/index.sk8", "start": 20, "...": "..." },
//!                       "replacement": ";" }]
//!         }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! Spans give byte offsets (`start` inclusive, `end` exclusive) and
//! 1-based line/column positions; columns count Unicode scalar values.
//! `level` is `error`, `warning` or `notice`; `applicability` is
//! `mechanical` (safe to apply automatically) or `needsReview`.

use serde::Serialize;

use crate::{Applicability, Diagnostic, Files, Span};

/// Version of the JSON shape produced by [`render_json`].
pub const SCHEMA_VERSION: u32 = 1;

/// Renders diagnostics as one pretty-printed JSON document.
pub fn render_json(diagnostics: &[Diagnostic], files: &Files) -> String {
    let document = Document {
        schema_version: SCHEMA_VERSION,
        diagnostics: diagnostics
            .iter()
            .map(|diagnostic| JsonDiagnostic::new(diagnostic, files))
            .collect(),
    };
    serde_json::to_string_pretty(&document).expect("diagnostics always serialize")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    schema_version: u32,
    diagnostics: Vec<JsonDiagnostic<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsonDiagnostic<'a> {
    level: &'static str,
    code: &'a str,
    message: &'a str,
    labels: Vec<JsonLabel<'a>>,
    notes: &'a [String],
    help: Vec<JsonHelp<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsonLabel<'a> {
    primary: bool,
    message: &'a str,
    span: JsonSpan<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsonHelp<'a> {
    message: &'a str,
    applicability: &'static str,
    edits: Vec<JsonEdit<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsonEdit<'a> {
    span: JsonSpan<'a>,
    replacement: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsonSpan<'a> {
    file: &'a str,
    start: usize,
    end: usize,
    start_line: usize,
    start_column: usize,
    end_line: usize,
    end_column: usize,
}

impl<'a> JsonSpan<'a> {
    fn new(span: Span, files: &'a Files) -> Self {
        let source = files.get(span.file);
        let start = source.position(span.start);
        let end = source.position(span.end);
        JsonSpan {
            file: &source.name,
            start: span.start,
            end: span.end,
            start_line: start.line,
            start_column: start.column,
            end_line: end.line,
            end_column: end.column,
        }
    }
}

impl<'a> JsonDiagnostic<'a> {
    fn new(diagnostic: &'a Diagnostic, files: &'a Files) -> Self {
        JsonDiagnostic {
            level: diagnostic.level.name(),
            code: &diagnostic.code,
            message: &diagnostic.message,
            labels: diagnostic
                .labels
                .iter()
                .map(|label| JsonLabel {
                    primary: label.primary,
                    message: &label.message,
                    span: JsonSpan::new(label.span, files),
                })
                .collect(),
            notes: &diagnostic.notes,
            help: diagnostic
                .help
                .iter()
                .map(|help| JsonHelp {
                    message: &help.message,
                    applicability: match help.applicability {
                        Applicability::Mechanical => "mechanical",
                        Applicability::NeedsReview => "needsReview",
                    },
                    edits: help
                        .edits
                        .iter()
                        .map(|edit| JsonEdit {
                            span: JsonSpan::new(edit.span, files),
                            replacement: &edit.replacement,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}
