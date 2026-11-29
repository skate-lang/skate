//! A small pretty-printing document language and its printer, in the
//! style of Wadler's "prettier printer" (as used by Prettier, Ruff and
//! Biome).
//!
//! A [`Doc`] describes text with optional line breaks. A [`Doc::Group`] is
//! printed on one line if it fits in the remaining width, otherwise its
//! line breaks become newlines. A hard line always breaks, and so forces
//! every group around it to break too.

/// Maximum line width the printer aims for.
pub const WIDTH: usize = 100;

/// Spaces per indentation level.
pub const INDENT: usize = 4;

#[derive(Debug, Clone)]
pub enum Doc {
    Text(String),
    /// A space when the enclosing group is flat, a newline when it breaks.
    Line,
    /// Nothing when flat, a newline when broken.
    SoftLine,
    /// Always a newline.
    HardLine,
    /// A newline unless the line so far is only indentation: what a
    /// comment on its own line starts with, wherever the layout has got
    /// to. A `//` comment runs to the end of its line, so one printed
    /// after other text, a trailing comment waiting there included,
    /// would take that text into it.
    FreshLine,
    /// Printed flat if it fits, broken otherwise.
    Group(Vec<Doc>),
    /// A lambda's expression body after `=>`, as `[space, line, body]`:
    /// on the `=>` line if it fits there, else on the next line, indented.
    /// With `hug`, a body that doesn't fit on the next line either stays
    /// on the `=>` line and breaks inside (`=> Request({`). When it comes
    /// after the group being measured, the line can end here, so that
    /// group (the parameter list) isn't split for the body's sake.
    ArrowBody {
        parts: Vec<Doc>,
        hug: bool,
    },
    /// Contents indented one level (applies after line breaks inside).
    Indent(Vec<Doc>),
    /// Text that appears only when the enclosing group breaks (trailing
    /// commas).
    IfBreak(&'static str),
    /// Text printed at the end of the current line, just before the next
    /// newline: trailing comments. Forces the enclosing group to break, so
    /// the comment really ends its line.
    LineSuffix(String),
    /// Prints nothing. When it comes after the group being measured, the
    /// rest of the line isn't counted against that group: what follows
    /// can break on its own. `type Routes<$Context> = {` keeps its short
    /// parameter list on one line however long the record after it is.
    MayEndLine,
    /// A call whose last argument is a record or array: `before` (the
    /// callee's `(` and the other arguments) printed flat and `last`
    /// breaking inside, `send(url, {`, when `before` and `opener` fit on
    /// the line; otherwise `fallback`, one argument per line.
    HugLast {
        before: Vec<Doc>,
        opener: &'static str,
        last: Box<Doc>,
        fallback: Box<Doc>,
    },
    Concat(Vec<Doc>),
}

pub fn text(text: impl Into<String>) -> Doc {
    Doc::Text(text.into())
}

pub fn group(docs: Vec<Doc>) -> Doc {
    Doc::Group(docs)
}

pub fn arrow_body(body: Doc, hug: bool) -> Doc {
    Doc::ArrowBody {
        parts: vec![text(" "), Doc::Line, body],
        hug,
    }
}

pub fn indent(docs: Vec<Doc>) -> Doc {
    Doc::Indent(docs)
}

pub fn concat(docs: Vec<Doc>) -> Doc {
    Doc::Concat(docs)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Flat,
    Break,
}

/// Prints a document to a string. Trailing spaces at line ends are
/// removed.
pub fn print(doc: &Doc) -> String {
    let mut out = String::new();
    let mut column = 0;
    let mut suffixes: Vec<String> = Vec::new();
    // A stack of (indent, mode, doc) still to print, last on top.
    let mut stack: Vec<(usize, Mode, &Doc)> = vec![(0, Mode::Break, doc)];
    while let Some((indent_level, mode, doc)) = stack.pop() {
        match doc {
            Doc::Text(text) => {
                out.push_str(text);
                column = match text.rfind('\n') {
                    Some(newline) => columns(&text[newline + 1..]),
                    None => column + columns(text),
                };
            }
            Doc::Line | Doc::SoftLine if mode == Mode::Flat => {
                if matches!(doc, Doc::Line) {
                    out.push(' ');
                    column += 1;
                }
            }
            Doc::FreshLine
                if suffixes.is_empty()
                    && out
                        .rsplit('\n')
                        .next()
                        .is_some_and(|line| line.bytes().all(|b| b == b' ')) => {}
            Doc::Line | Doc::SoftLine | Doc::HardLine | Doc::FreshLine => {
                // A trailing comment follows the text before it with one
                // space, its own, whatever that text ended with.
                if !suffixes.is_empty() {
                    trim_trailing_spaces(&mut out);
                }
                for suffix in suffixes.drain(..) {
                    out.push_str(&suffix);
                }
                trim_trailing_spaces(&mut out);
                out.push('\n');
                out.push_str(&" ".repeat(indent_level));
                column = indent_level;
            }
            Doc::IfBreak(text) => {
                if mode == Mode::Break {
                    out.push_str(text);
                    column += columns(text);
                }
            }
            Doc::LineSuffix(text) => suffixes.push(text.clone()),
            Doc::MayEndLine => {}
            Doc::HugLast {
                before,
                opener,
                last,
                fallback,
            } => {
                let mut head = before.clone();
                head.push(text(*opener));
                if mode == Mode::Flat {
                    stack.push((indent_level, Mode::Flat, last));
                    for doc in before.iter().rev() {
                        stack.push((indent_level, Mode::Flat, doc));
                    }
                } else if fits(&head, WIDTH.saturating_sub(column), &[]) {
                    stack.push((indent_level, Mode::Break, last));
                    for doc in before.iter().rev() {
                        stack.push((indent_level, Mode::Flat, doc));
                    }
                } else {
                    stack.push((indent_level, Mode::Break, fallback));
                }
            }
            Doc::Concat(docs) => {
                for doc in docs.iter().rev() {
                    stack.push((indent_level, mode, doc));
                }
            }
            Doc::Indent(docs) => {
                for doc in docs.iter().rev() {
                    stack.push((indent_level + INDENT, mode, doc));
                }
            }
            Doc::ArrowBody { parts, hug } => {
                let [space, line, body] = parts.as_slice() else {
                    continue;
                };
                let on_this_line = [space.clone(), body.clone()];
                let next = indent_level + INDENT;
                if mode == Mode::Flat || fits(&on_this_line, WIDTH.saturating_sub(column), &stack) {
                    stack.push((indent_level, Mode::Flat, body));
                    stack.push((indent_level, Mode::Flat, space));
                } else if !hug
                    || fits(
                        std::slice::from_ref(body),
                        WIDTH.saturating_sub(next),
                        &stack,
                    )
                {
                    stack.push((next, Mode::Break, body));
                    stack.push((next, Mode::Break, line));
                } else {
                    stack.push((indent_level, Mode::Break, body));
                    stack.push((indent_level, Mode::Break, space));
                }
            }
            Doc::Group(docs) => {
                let flat = mode == Mode::Flat || fits(docs, WIDTH.saturating_sub(column), &stack);
                let mode = if flat { Mode::Flat } else { Mode::Break };
                for doc in docs.iter().rev() {
                    stack.push((indent_level, mode, doc));
                }
            }
        }
    }
    if !suffixes.is_empty() {
        trim_trailing_spaces(&mut out);
    }
    for suffix in suffixes {
        out.push_str(&suffix);
    }
    trim_trailing_spaces(&mut out);
    out
}

/// How wide a doc prints flat (a newline counts as the rest of a line).
fn flat_width(doc: &Doc) -> usize {
    match doc {
        Doc::Text(text) => columns(text),
        Doc::Line => 1,
        Doc::SoftLine
        | Doc::HardLine
        | Doc::FreshLine
        | Doc::IfBreak(_)
        | Doc::LineSuffix(_)
        | Doc::MayEndLine => 0,
        Doc::Group(docs) | Doc::Concat(docs) | Doc::Indent(docs) => {
            docs.iter().map(flat_width).sum()
        }
        Doc::ArrowBody { parts, .. } => parts.iter().map(flat_width).sum(),
        Doc::HugLast { before, last, .. } => {
            before.iter().map(flat_width).sum::<usize>() + flat_width(last)
        }
    }
}

fn trim_trailing_spaces(out: &mut String) {
    let trimmed = out.trim_end_matches(' ').len();
    out.truncate(trimmed);
}

/// Whether `docs`, printed flat, fit in `width` columns, followed by the
/// rest of the current line from `rest` (in its own modes).
fn fits(docs: &[Doc], width: usize, rest: &[(usize, Mode, &Doc)]) -> bool {
    let mut remaining = width as isize;
    // Entries carry whether they come from the rest of the line (after the
    // group being measured): a trailing comment there doesn't force this
    // group to break.
    let mut stack: Vec<(Mode, &Doc, bool)> = docs
        .iter()
        .rev()
        .map(|doc| (Mode::Flat, doc, false))
        .collect();
    let mut rest = rest.iter().rev();
    loop {
        let (mode, doc, in_rest) = match stack.pop() {
            Some(entry) => entry,
            None => match rest.next() {
                // Only the rest of the current line matters.
                Some(&(_, mode, doc)) => (mode, doc, true),
                None => return true,
            },
        };
        match doc {
            Doc::Text(text) => {
                if text.contains('\n') {
                    return in_rest && remaining >= 0;
                }
                remaining -= columns(text) as isize;
            }
            Doc::Line if mode == Mode::Flat => remaining -= 1,
            Doc::SoftLine if mode == Mode::Flat => {}
            Doc::HardLine | Doc::FreshLine => {
                return (in_rest || mode == Mode::Break) && remaining >= 0;
            }
            Doc::Line | Doc::SoftLine => return remaining >= 0,
            Doc::IfBreak(text) => {
                if mode == Mode::Break {
                    remaining -= columns(text) as isize;
                }
            }
            Doc::LineSuffix(_) => {
                if !in_rest {
                    return false;
                }
            }
            Doc::MayEndLine if in_rest => return remaining >= 0,
            // After the group being measured, the line ends at the last
            // argument's opener; measured itself, it's all flat.
            Doc::HugLast { before, opener, .. } if in_rest => {
                let width: usize = before.iter().map(flat_width).sum::<usize>() + opener.len();
                return remaining >= width as isize;
            }
            Doc::HugLast { before, last, .. } => {
                stack.push((Mode::Flat, last, in_rest));
                for doc in before.iter().rev() {
                    stack.push((Mode::Flat, doc, in_rest));
                }
            }
            Doc::MayEndLine => {}
            Doc::Concat(docs) | Doc::Indent(docs) => {
                for doc in docs.iter().rev() {
                    stack.push((mode, doc, in_rest));
                }
            }
            // After the group being measured, a place it may break is
            // where the line can end.
            Doc::ArrowBody { .. } if in_rest => return remaining >= 0,
            // Measured as it prints flat: a space and the body.
            Doc::ArrowBody { parts, .. } => {
                if let [space, _, body] = parts.as_slice() {
                    stack.push((Mode::Flat, body, in_rest));
                    stack.push((Mode::Flat, space, in_rest));
                }
            }
            // A group still to be decided is measured flat.
            Doc::Group(docs) => {
                for doc in docs.iter().rev() {
                    stack.push((Mode::Flat, doc, in_rest));
                }
            }
        }
        if remaining < 0 {
            return false;
        }
    }
}

/// How many columns `text` takes on screen: a Han character or a wide
/// emoji takes two, a combining accent none, so a line of Japanese
/// breaks where it reaches the margin rather than at half of it.
pub(crate) fn columns(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Doc {
        let mut inner = vec![Doc::SoftLine];
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                inner.push(text(","));
                inner.push(Doc::Line);
            }
            inner.push(text(*item));
        }
        inner.push(Doc::IfBreak(","));
        group(vec![text("["), indent(inner), Doc::SoftLine, text("]")])
    }

    #[test]
    fn short_group_stays_flat() {
        assert_eq!(print(&list(&["a", "b", "c"])), "[a, b, c]");
    }

    #[test]
    fn long_group_breaks_with_trailing_comma() {
        let long = "x".repeat(60);
        let printed = print(&list(&[&long, &long]));
        assert_eq!(printed, format!("[\n    {long},\n    {long},\n]"));
    }

    #[test]
    fn hard_line_forces_the_group_to_break() {
        let doc = group(vec![
            text("{"),
            indent(vec![Doc::Line, text("a"), Doc::HardLine, text("b")]),
            Doc::Line,
            text("}"),
        ]);
        assert_eq!(print(&doc), "{\n    a\n    b\n}");
    }

    #[test]
    fn trailing_spaces_are_trimmed() {
        let doc = concat(vec![text("a "), Doc::HardLine, text("b")]);
        assert_eq!(print(&doc), "a\nb");
    }
}
