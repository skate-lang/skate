//! Rendering diagnostics as JSON for tools (`--format=json`).
//!
//! The JSON is a public interface used by `skate check --write`, the language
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
//! `code` takes one of three forms. Skate's own is a letter and four
//! digits (`E0001`), which `skate explain` explains. A check written in
//! Skate that refuses the program (`refuse` in `@skate.diagnostics`)
//! gives its own name, prefixed with who refused: a package's name
//! (`@acme.table/duplicateRoute`), or `app` for the app's own code
//! (`app/unknownRole`). Such a diagnostic is otherwise shaped as the
//! checker's are, its help with no `edits`.
//!
//! Spans give byte offsets (`start` inclusive, `end` exclusive) and
//! 1-based line/column positions; columns count Unicode scalar values.
//! `level` is `error`, `warning` or `notice`; `applicability` is
//! `mechanical` (safe to apply automatically), `needsReview` (offer it,
//! but a person decides) or `hasPlaceholders` (the replacement spells
//! out `…` where the reader supplies something, so it can't be applied
//! as it stands -- show it, and don't put it in the file unchanged).
//! A reader that doesn't know a value should treat it as `needsReview`
//! rather than `mechanical`: new values will only ever be added here,
//! and the safe reading of an unknown one is "don't apply it".
//!
//! `skate check app.sk8r` adds a `program` object beside the
//! diagnostics, saying what the built file is:
//!
//! ```json
//! "program": {
//!   "file": "app.sk8r",
//!   "summary": "bytecode from Skate 0.5.0, serves `app`, 1 file, 3 functions",
//!   "skateToml": "[project]\nskate = '0.5'\n"
//! }
//! ```
//!
//! `summary` is the line the human form prints, and `skateToml` the
//! settings built into the file, as written. Other runs have no
//! `program`; more fields may be added to it.
//!
//! `skate check --translations` adds a `translations` object beside
//! the diagnostics: the view (`missing` or `all`), each locale reported
//! with the messages it lacks or has, each message with where its text
//! comes from (`from`, `file` and `line`), and the `--match` patterns
//! and `--locale` tags that found nothing:
//!
//! ```json
//! "translations": {
//!   "view": "missing",
//!   "locales": [{
//!     "locale": "pl", "language": "Polish", "complete": false, "messages": [{
//!       "prefix": "i18n/pages", "key": "welcome", "own": false, "from": "en",
//!       "text": "Welcome, {$name}!", "file": "i18n/pages.en.mf2", "line": 7,
//!       "sourceText": "Welcome, {$name}!"
//!     }]
//!   }],
//!   "unmatchedPatterns": [], "unservedLocales": []
//! }
//! ```
//!
//! `skate init` adds a `project` object beside the diagnostics when it
//! started one, saying what it wrote:
//!
//! ```json
//! "project": {
//!   "directory": "guestbook",
//!   "kind": "web",
//!   "skate": "0.3",
//!   "files": ["skate.toml", "src/index.sk8", "src/index.test.sk8"],
//!   "left": ["README.md", ".gitignore"]
//! }
//! ```
//!
//! `directory` is as it was named; `kind` is `web` or `library`, and a
//! library adds its `name`; `files` lists the files written and `left`
//! those that were there already and weren't touched, each relative to
//! `directory`. A refused run has no `project`.

use serde::Serialize;

use crate::{Applicability, Diagnostic, Files, Span};

/// Version of the JSON shape produced by [`render_json`].
pub const SCHEMA_VERSION: u32 = 1;

/// Renders diagnostics as one pretty-printed JSON document.
pub fn render_json(diagnostics: &[Diagnostic], files: &Files) -> String {
    render_document(diagnostics, files, None, None)
}

/// What a built program is, for [`render_json_program`].
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltProgram<'a> {
    /// The file, as it was named.
    pub file: &'a str,
    /// The line the human form prints about it.
    pub summary: &'a str,
    /// The `skate.toml` built into it, as written.
    pub skate_toml: &'a str,
    /// What it is and may do, beside those: `builtBy`, `runs`, `files`,
    /// `destinations`, `packages`, `embedded` and `profiles`, each as
    /// `skate check app.sk8r` prints them. An object, its keys merged
    /// into this one's.
    #[serde(flatten)]
    pub report: serde_json::Value,
}

/// [`render_json`] with a `program` object beside the diagnostics.
pub fn render_json_program(
    diagnostics: &[Diagnostic],
    files: &Files,
    program: &BuiltProgram,
) -> String {
    render_document(diagnostics, files, Some(program), None)
}

/// A project `skate init` started, for [`render_json_project`].
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedProject<'a> {
    /// The directory, as it was named.
    pub directory: &'a str,
    /// `web` or `library`.
    pub kind: &'a str,
    /// A library's `@scope.name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<&'a str>,
    /// The Skate version its `skate.toml` names.
    pub skate: &'a str,
    /// The files written, relative to the directory.
    pub files: Vec<&'a str>,
    /// The files that were there already and were left as they are.
    pub left: Vec<&'a str>,
}

/// [`render_json`] with a `project` object beside the diagnostics.
pub fn render_json_project(
    diagnostics: &[Diagnostic],
    files: &Files,
    project: &StartedProject,
) -> String {
    render_document_with(diagnostics, files, None, Some(project), None)
}

/// [`render_json`] with a `translations` object beside the diagnostics:
/// `skate check --translations`'s report.
pub fn render_json_translations(
    diagnostics: &[Diagnostic],
    files: &Files,
    translations: &serde_json::Value,
) -> String {
    render_document_with(diagnostics, files, None, None, Some(translations))
}

fn render_document(
    diagnostics: &[Diagnostic],
    files: &Files,
    program: Option<&BuiltProgram>,
    project: Option<&StartedProject>,
) -> String {
    render_document_with(diagnostics, files, program, project, None)
}

fn render_document_with(
    diagnostics: &[Diagnostic],
    files: &Files,
    program: Option<&BuiltProgram>,
    project: Option<&StartedProject>,
    translations: Option<&serde_json::Value>,
) -> String {
    let document = Document {
        schema_version: SCHEMA_VERSION,
        diagnostics: diagnostics
            .iter()
            .map(|diagnostic| JsonDiagnostic::new(diagnostic, files))
            .collect(),
        program,
        project,
        translations,
    };
    serde_json::to_string_pretty(&document).expect("diagnostics always serialize")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    schema_version: u32,
    diagnostics: Vec<JsonDiagnostic<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    program: Option<&'a BuiltProgram<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a StartedProject<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translations: Option<&'a serde_json::Value>,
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
                        Applicability::HasPlaceholders => "hasPlaceholders",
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
