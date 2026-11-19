//! Writing messages into a resource file: a value laid out so that
//! reading it back gives the same message, and one entry's message
//! replaced with the rest of the file left as it was.

use crate::resource::{Entry, Item, Resource};

/// `message` as a resource writes a value: on the line after `key =`,
/// indented by two spaces, when it has several lines, and with every
/// character the file would otherwise lose escaped (a space at the start
/// or end of a line, a carriage return, a control character). MF2's own
/// escapes (`\{`, `\\`) are part of the message and stay as they are.
///
/// What follows `=`, starting with the space after it, or with the line
/// break before an indented message.
pub fn write_value(message: &str) -> String {
    let lines: Vec<&str> = message.split('\n').collect();
    // Empty lines at the start or end would be trimmed: their line
    // breaks are written as escapes on the line beside them instead.
    let first = lines.iter().position(|l| !l.is_empty());
    let last = lines.iter().rposition(|l| !l.is_empty());
    let (Some(first), Some(last)) = (first, last) else {
        // Nothing but line breaks, or nothing at all.
        let breaks = lines.len() - 1;
        return if breaks == 0 {
            String::new()
        } else {
            format!(" {}", "\\n".repeat(breaks))
        };
    };
    let mut written: Vec<String> = lines[first..=last].iter().map(|l| escape_line(l)).collect();
    if first > 0 {
        written[0] = format!("{}{}", "\\n".repeat(first), written[0]);
    }
    let after = lines.len() - 1 - last;
    if after > 0 {
        let end = written.len() - 1;
        written[end].push_str(&"\\n".repeat(after));
    }
    if written.len() == 1 {
        format!(" {}", written[0])
    } else {
        let mut out = String::new();
        for line in written {
            out.push('\n');
            if !line.is_empty() {
                out.push_str("  ");
                out.push_str(&line);
            }
        }
        out
    }
}

/// One line of a message, with what trimming would lose escaped.
fn escape_line(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let leading = chars.iter().take_while(|c| matches!(c, ' ' | '\t')).count();
    let trailing = chars[leading..]
        .iter()
        .rev()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .count();
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        let at_edge = i < leading || i >= chars.len() - trailing;
        match c {
            ' ' if at_edge => out.push_str("\\ "),
            '\t' if at_edge => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if *c != '\t' && (c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) => {
                out.push_str(&format!("\\u{:04X}", *c as u32));
            }
            c => out.push(*c),
        }
    }
    out
}

impl Resource {
    /// The file's text with the entry whose key is `key` (as written,
    /// `button.save`) given `message`, and everything else as it was:
    /// its comment, its metadata and every other line. `None` when no
    /// entry has that key. Read the text back with
    /// [`crate::parse_resource`] to go on editing.
    pub fn replace_message(&self, key: &str, message: &str) -> Option<String> {
        let index = self
            .items
            .iter()
            .position(|item| matches!(item, Item::Entry(entry) if entry.show_key() == key))?;
        let Item::Entry(entry) = &self.items[index] else {
            unreachable!("found as an entry");
        };
        let mut out = self.head.source.clone();
        for (i, item) in self.items.iter().enumerate() {
            if i == index {
                out.push_str(&rewrite_entry(entry, message));
            } else {
                out.push_str(item.source());
            }
        }
        Some(out)
    }
}

/// The entry's text with its value replaced: what comes before the
/// value (comment, metadata, `key =`) and the line ending after it kept.
fn rewrite_entry(entry: &Entry, message: &str) -> String {
    let start = entry.range.start;
    let id_end = entry.id.range.end - start;
    let before = &entry.source[..id_end];
    let ending = if entry.source.ends_with("\r\n") {
        "\r\n"
    } else if entry.source.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let value = write_value(message);
    let value = if ending == "\r\n" {
        value.replace('\n', "\r\n")
    } else {
        value
    };
    format!("{before} ={value}{ending}")
}
