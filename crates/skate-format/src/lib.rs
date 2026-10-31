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
