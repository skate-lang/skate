//! Lints: warnings about valid Skate that is probably wrong, and notices.
//!
//! The lint stage of `skate check`. Validation answers "is this valid
//! Skate?" (errors); lints answer "is this good Skate?". [`lint`] gathers the warnings the type
//! checker found on the way (`Analysis::lints`) and adds its own, from
//! the syntax, the name resolutions and the IR, then applies the file's
//! `// allow L0001: reason` comments.
//!
//! Codes: `L0001…` for warnings, `N0001…` for notices.

mod positions;
mod purity;
mod recursion;
mod suppress;
mod templates;
mod unused;

use skate_diagnostics::{Diagnostic, FileId, Span};
use skate_semantics::{Analysis, Program};
use skate_syntax::SyntaxNode;

/// The lint warnings and notices for the project's own files (not the
/// standard library's), suppressions applied, in source order.
///
/// Lints read the analysis of a valid program: run them only when it
/// has no errors.
pub fn lint(program: &Program, analysis: &Analysis) -> Vec<Diagnostic> {
    let files: Vec<(FileId, SyntaxNode)> = program
        .infos
        .iter()
        .filter(|info| !info.is_std)
        .map(|info| {
            let text = &program.files.get(info.id).text;
            (info.id, skate_syntax::parse(text).syntax_node())
        })
        .collect();
    // The project's files, and the message files they read.
    let project = |diagnostic: &Diagnostic| {
        diagnostic.primary_span().is_some_and(|span| {
            files.iter().any(|(file, _)| *file == span.file)
                || program.message_files.iter().any(|c| c.id == span.file)
        })
    };
    let mut found: Vec<Diagnostic> = analysis
        .lints
        .iter()
        .filter(|d| project(d))
        .cloned()
        .collect();
    for (file, root) in &files {
        found.extend(unused::imports(program, analysis, *file, root));
        found.extend(unused::locals(analysis, *file, root));
        found.extend(unused::loop_variables(analysis, *file, root));
        found.extend(templates::find_dollar_before_interpolation(*file, root));
        found.extend(positions::counters(analysis, *file, root));
    }
    found.extend(unused::top_level(program, analysis));
    found.extend(recursion::unconditional(program, analysis));
    found.extend(
        purity::unused_results(program, analysis)
            .into_iter()
            .filter(project),
    );
    let mut found = suppress::apply(program, &files, found);
    found.sort_by_key(|d| d.primary_span().map(|s| (s.file, s.start)));
    found
}

pub(crate) fn span(file: FileId, range: std::ops::Range<usize>) -> Span {
    Span {
        file,
        start: range.start,
        end: range.end,
    }
}
