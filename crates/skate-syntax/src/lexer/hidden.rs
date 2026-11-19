//! Characters that make a file display differently from what it says:
//! direction controls, which reorder the text after them on screen;
//! control characters, which a terminal obeys instead of showing; and
//! characters that show as nothing at all.
//!
//! The first two are refused anywhere in a file (E0017). Invisible
//! characters are refused in code (E0018), but allowed in strings and
//! comments, where text in a right-to-left script needs the direction
//! marks and the joiners. A diagnostic never prints one of these: it
//! names it by code point and Unicode name instead.

use super::unicode::{INVISIBLE, NAMES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hidden {
    /// U+202A to U+202E and U+2066 to U+2069, which change the order
    /// the text after them is shown in. The direction *marks* (U+200E,
    /// U+200F and U+061C) can't reorder across a string's ends, so
    /// they're `Invisible`.
    Direction,
    /// A control character (category Cc) other than tab, line feed and
    /// carriage return.
    Control,
    /// A `Default_Ignorable_Code_Point` or a format character (Cf).
    Invisible,
}

pub(super) fn hidden(c: char) -> Option<Hidden> {
    match c {
        '\t' | '\n' | '\r' => None,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => Some(Hidden::Direction),
        c if c.is_control() => Some(Hidden::Control),
        c if c.is_ascii() => None,
        c => {
            let code = c as u32;
            INVISIBLE
                .binary_search_by(|&(first, last)| {
                    if last < code {
                        std::cmp::Ordering::Less
                    } else if first > code {
                        std::cmp::Ordering::Greater
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .is_ok()
                .then_some(Hidden::Invisible)
        }
    }
}

/// `U+202E RIGHT-TO-LEFT OVERRIDE`: the code point, and the name when
/// the character has one (an unassigned code point doesn't).
pub(super) fn describe(c: char) -> String {
    let code = c as u32;
    match NAMES.binary_search_by_key(&code, |&(point, _)| point) {
        Ok(index) => format!("U+{code:04X} {}", NAMES[index].1),
        Err(_) => format!("U+{code:04X}"),
    }
}

/// The character as a string escape, `\u{202E}`.
pub(super) fn escape(c: char) -> String {
    format!("\\u{{{:X}}}", c as u32)
}

/// `text` with every hidden character written as its escape, for a
/// message that quotes source text.
pub(crate) fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match hidden(c) {
            Some(_) => out.push_str(&escape(c)),
            None => out.push(c),
        }
    }
    out
}
