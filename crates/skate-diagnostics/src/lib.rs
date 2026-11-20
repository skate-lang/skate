//! Diagnostic type shared by every stage and tool, with human and JSON
//! rendering.
//!
//! Every error, warning and notice in Skate is a [`Diagnostic`]: a level,
//! a stable code, a message, labelled source spans, notes, and `help`
//! entries that may carry suggested edits. The same value is rendered for
//! people ([`render_human`]) and for tools ([`render_json`]).
//!
//! The principle behind every diagnostic: say what is wrong, where and
//! why, and suggest a concrete fix — with code where possible.
//!
//! ```
//! use skate_diagnostics::{Applicability, Diagnostic, Edit, Files, render_human};
//!
//! let mut files = Files::new();
//! let file = files.add("src/index.sk8", "constant answer = 42\n");
//! let end = files.span(file, 20..20);
//!
//! let diagnostic = Diagnostic::error("E0001", "missing `;` after the declaration")
//!     .primary(end, "expected `;` here")
//!     .note("every statement in Skate ends with `;`")
//!     .suggest("add a semicolon", [Edit::insert(end, ";")], Applicability::Mechanical);
//!
//! let text = render_human(&[diagnostic], &files, false);
//! assert!(text.contains("error[E0001]: missing `;` after the declaration"));
//! ```

pub mod catalogue;
mod human;
mod json;
mod source;

pub use human::render_human;
pub use json::{
    BuiltProgram, SCHEMA_VERSION, StartedProject, render_json, render_json_program,
    render_json_project, render_json_translations,
};
pub use source::{FileId, Files, Position, SourceFile, Span};

/// How serious a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Informational only (editor hints, `--notices`). Never fails a build.
    Notice,
    /// A lint. The build still passes.
    Warning,
    /// The program is invalid. The build fails.
    Error,
}

impl Level {
    /// The lowercase name used in output: `error`, `warning`, `notice`.
    pub fn name(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Notice => "notice",
        }
    }
}

/// One problem found in the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub level: Level,
    /// Stable code such as `E0001`, documented by `skate explain`.
    pub code: String,
    /// One line saying what is wrong.
    pub message: String,
    /// Source locations, primary first. May be empty for problems that
    /// aren't tied to a place in the code.
    pub labels: Vec<Label>,
    /// Extra explanation: why the rule exists, related facts.
    pub notes: Vec<String>,
    /// Suggested fixes, with or without concrete edits.
    pub help: Vec<Help>,
}

/// A labelled source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub span: Span,
    /// Short text shown at the span; may be empty.
    pub message: String,
    /// The primary label marks where the problem is; secondary labels give
    /// context (for example, an earlier declaration).
    pub primary: bool,
}

/// A suggested fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Help {
    pub message: String,
    /// The concrete edits, if the fix can be written out. Empty means the
    /// help is advice only.
    pub edits: Vec<Edit>,
    pub applicability: Applicability,
}

/// Whether a suggested fix may be applied without a person checking it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applicability {
    /// Meaning-preserving and unambiguous: `skate check --write` applies it.
    Mechanical,
    /// Changes behaviour or needs a decision: shown, never applied
    /// automatically.
    NeedsReview,
    /// Spells out a [`PLACEHOLDER`] where the reader has to supply
    /// something (`(x: …)`, `Result<integer, …>`): shown, and **cannot**
    /// be applied as it stands, because the placeholder isn't part of
    /// the language. The edits are still concrete, so the rendered
    /// suggestion shows where the missing piece goes -- which is the
    /// whole reason to offer them rather than prose.
    ///
    /// Distinct from `NeedsReview` because the two ask different things
    /// of whoever reads them: a decision, or some typing. A tool can
    /// offer a `NeedsReview` edit for confirmation; offering one of
    /// these unchanged would put text in the file that doesn't parse.
    /// Rust draws the same line with `MaybeIncorrect` against
    /// `HasPlaceholders`.
    HasPlaceholders,
}

/// What a suggestion writes where the reader has to supply something.
/// It is deliberately not a token: a placeholder has to be replaced, not
/// compiled.
pub const PLACEHOLDER: char = '…';

/// Replace the text at `span` with `replacement`. An empty span inserts;
/// an empty replacement deletes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub span: Span,
    pub replacement: String,
}

impl Edit {
    pub fn replace(span: Span, replacement: impl Into<String>) -> Self {
        Edit {
            span,
            replacement: replacement.into(),
        }
    }

    /// Insert text at the start of `span`.
    pub fn insert(span: Span, text: impl Into<String>) -> Self {
        Edit::replace(span.start_point(), text)
    }

    pub fn delete(span: Span) -> Self {
        Edit::replace(span, "")
    }
}

impl Diagnostic {
    pub fn new(level: Level, code: impl Into<String>, message: impl Into<String>) -> Self {
        Diagnostic {
            level,
            code: code.into(),
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
            help: Vec::new(),
        }
    }

    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Diagnostic::new(Level::Error, code, message)
    }

    pub fn warning(code: impl Into<String>, message: impl Into<String>) -> Self {
        Diagnostic::new(Level::Warning, code, message)
    }

    pub fn notice(code: impl Into<String>, message: impl Into<String>) -> Self {
        Diagnostic::new(Level::Notice, code, message)
    }

    /// Adds the label marking where the problem is.
    pub fn primary(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: true,
        });
        self
    }

    /// Adds a label giving context.
    pub fn secondary(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: false,
        });
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Adds advice without concrete edits.
    pub fn help(mut self, message: impl Into<String>) -> Self {
        self.help.push(Help {
            message: message.into(),
            edits: Vec::new(),
            applicability: Applicability::NeedsReview,
        });
        self
    }

    /// Adds a fix with concrete edits.
    ///
    /// A fix whose replacement spells out a [`PLACEHOLDER`] is recorded
    /// as [`Applicability::HasPlaceholders`] whatever the caller passed,
    /// because that is a fact about the edit rather than a judgement
    /// about it: text containing `…` cannot be applied as it stands, and
    /// no caller can make it so. Deriving it here means a suggestion
    /// written later can't be mislabelled by someone who hasn't read
    /// this, which is the kind of staleness worth designing out.
    pub fn suggest(
        mut self,
        message: impl Into<String>,
        edits: impl IntoIterator<Item = Edit>,
        applicability: Applicability,
    ) -> Self {
        let edits: Vec<Edit> = edits.into_iter().collect();
        let placeholders = edits
            .iter()
            .any(|edit| edit.replacement.contains(PLACEHOLDER));
        // Passing `Mechanical` for one of these is a mistake worth
        // learning about: `skate check --write` filters on `Mechanical`, so it
        // would write `…` into someone's file. Derived either way, so a
        // release build is safe regardless.
        debug_assert!(
            !(placeholders && applicability == Applicability::Mechanical),
            "a suggestion with a `{PLACEHOLDER}` placeholder can't be mechanical: {:?}",
            edits
        );
        let applicability = if placeholders {
            Applicability::HasPlaceholders
        } else {
            applicability
        };
        self.help.push(Help {
            message: message.into(),
            edits,
            applicability,
        });
        self
    }

    /// The span of the first primary label, if any.
    pub fn primary_span(&self) -> Option<Span> {
        self.labels
            .iter()
            .find(|label| label.primary)
            .map(|label| label.span)
    }
}

#[cfg(test)]
mod tests;
