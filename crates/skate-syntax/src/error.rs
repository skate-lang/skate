//! Errors found while lexing and parsing, before they're tied to a file.

use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};

/// A syntax error with byte offsets into the source text. Converted to a
/// [`Diagnostic`] once the caller knows which file the text came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    /// Stable diagnostic code, e.g. `E0003`.
    pub code: &'static str,
    pub message: String,
    pub range: Range<usize>,
    /// Short text shown at the range.
    pub label: String,
    /// Other places that explain the error, each with its own label.
    pub secondary: Vec<(Range<usize>, String)>,
    pub notes: Vec<String>,
    /// How to fix it, when that's said in words rather than as edits.
    pub helps: Vec<String>,
    pub fixes: Vec<Fix>,
}

/// A suggested change to the source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub message: String,
    /// `(range, replacement)` pairs.
    pub edits: Vec<(Range<usize>, String)>,
    /// Meaning-preserving and unambiguous, so `skate check --write` may apply it.
    pub mechanical: bool,
}

impl SyntaxError {
    pub fn new(
        code: &'static str,
        message: impl Into<String>,
        range: Range<usize>,
        label: impl Into<String>,
    ) -> Self {
        SyntaxError {
            code,
            message: message.into(),
            range,
            label: label.into(),
            secondary: Vec::new(),
            notes: Vec::new(),
            helps: Vec::new(),
            fixes: Vec::new(),
        }
    }

    pub fn secondary(mut self, range: Range<usize>, label: impl Into<String>) -> Self {
        self.secondary.push((range, label.into()));
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.helps.push(help.into());
        self
    }

    /// Adds a single-edit fix.
    pub fn fix(
        mut self,
        message: impl Into<String>,
        range: Range<usize>,
        replacement: impl Into<String>,
        mechanical: bool,
    ) -> Self {
        self.fixes.push(Fix {
            message: message.into(),
            edits: vec![(range, replacement.into())],
            mechanical,
        });
        self
    }

    pub fn to_diagnostic(&self, file: FileId) -> Diagnostic {
        let span = |range: &Range<usize>| Span {
            file,
            start: range.start,
            end: range.end,
        };
        let mut diagnostic =
            Diagnostic::error(self.code, &self.message).primary(span(&self.range), &self.label);
        for (range, label) in &self.secondary {
            diagnostic = diagnostic.secondary(span(range), label);
        }
        for note in &self.notes {
            diagnostic = diagnostic.note(note);
        }
        for help in &self.helps {
            diagnostic = diagnostic.help(help);
        }
        for fix in &self.fixes {
            let edits = fix
                .edits
                .iter()
                .map(|(range, replacement)| Edit::replace(span(range), replacement));
            let applicability = if fix.mechanical {
                Applicability::Mechanical
            } else {
                Applicability::NeedsReview
            };
            diagnostic = diagnostic.suggest(&fix.message, edits, applicability);
        }
        diagnostic
    }
}
