//! The canonical Skate formatter: one style, no settings (like gofmt).
//!
//! Files with syntax errors aren't formatted; the caller reports the
//! errors instead. Template literals are kept exactly as written.

pub mod doc;
mod format;
mod meaning;

pub use meaning::meaning;

use skate_syntax::SyntaxError;

/// Formats a whole file, or returns its syntax errors.
pub fn format(text: &str) -> Result<String, Vec<SyntaxError>> {
    let parse = skate_syntax::parse(text);
    if !parse.errors().is_empty() {
        return Err(parse.errors().to_vec());
    }
    let root = parse.syntax_node();
    let mut formatter = format::Formatter::new(&root);
    let document = formatter.node(&root);
    assert!(
        formatter.all_comments_emitted(),
        "the formatter must print every comment exactly once"
    );
    let mut printed = doc::print(&document);
    let trimmed = printed.trim_end().len();
    printed.truncate(trimmed);
    if !printed.is_empty() {
        printed.push('\n');
    }
    Ok(printed)
}

#[cfg(test)]
mod tests;

/// F0001 when `text`, the file `file` called `name`, parses but isn't laid
/// out canonically: the format stage's report, pointing at the first line
/// that differs. `None` when it's formatted, or doesn't parse (the syntax
/// error is its own report).
pub fn unformatted(
    file: skate_diagnostics::FileId,
    name: &str,
    text: &str,
) -> Option<skate_diagnostics::Diagnostic> {
    let formatted = format(text).ok()?;
    if formatted == text {
        return None;
    }
    let at = first_difference(text, &formatted);
    Some(
        skate_diagnostics::Diagnostic::warning("F0001", format!("`{name}` isn't formatted"))
            .primary(
                skate_diagnostics::Span {
                    file,
                    start: at.start,
                    end: at.end,
                },
                "the formatting differs from here",
            )
            .note("Skate has one format, so every file reads the same way and a change never comes with reformatting.")
            .help("run `skate check --write` to format it"),
    )
}

/// The first line of `text` that `formatted` lays out differently.
fn first_difference(text: &str, formatted: &str) -> std::ops::Range<usize> {
    let mut start = 0;
    let mut theirs = formatted.split_inclusive('\n');
    for line in text.split_inclusive('\n') {
        if theirs.next() != Some(line) {
            let end = start + line.trim_end_matches('\n').len();
            return start..end.max(start + 1).min(text.len());
        }
        start += line.len();
    }
    start.saturating_sub(1)..start
}
