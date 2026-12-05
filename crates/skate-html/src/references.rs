//! Character references in fixed text, as XML has them: a template is
//! UTF-8, so a character is written as itself, and the only names are
//! XML's five. Numeric references (`&#160;`, `&#xA0;`) stay, for a
//! character that's invisible or hard to type. HTML's other names are
//! refused with the character they stand for as the fix.

use crate::entities::{LEGACY, NAMED};

/// XML's named references, and the character each stands for.
pub(crate) const XML_ENTITIES: [(&str, char); 5] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
];

/// A named reference a template can't have, read from just after its
/// `&`.
pub(crate) struct Refused {
    /// The name as written, with its `;` if it has one.
    pub(crate) written: String,
    /// What a browser shows for it, or `None` for a name that stands for
    /// nothing.
    pub(crate) text: Option<&'static str>,
}

/// Reads the reference after an `&`; `at(i)` is the `i`th character
/// after the `&` (`None` at an interpolation or the end). Returns the
/// reference when it's one a template can't have: a name with `;` other
/// than XML's five, whether it names a character or not, or a name a
/// browser also reads without the `;` (`&copy 2024`) -- in an attribute
/// value only where a browser does, not before a letter, digit or `=`
/// (`?a=1&copy=2`).
pub(crate) fn find_refused(
    at: impl Fn(usize) -> Option<char>,
    in_attribute: bool,
) -> Option<Refused> {
    let name: String = (0..)
        .map_while(|i| at(i).filter(char::is_ascii_alphanumeric))
        .collect();
    if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let semicolon = at(name.len()) == Some(';');
    if semicolon && XML_ENTITIES.iter().any(|(xml, _)| *xml == name) {
        return None;
    }
    if semicolon && let Some(text) = find_named(&name) {
        return Some(Refused {
            written: format!("{name};"),
            text: Some(text),
        });
    }
    // The longest name a browser reads without `;`: `&notit;` is `¬it;`.
    let Some(legacy) = (1..=name.len())
        .rev()
        .map(|len| &name[..len])
        .find(|prefix| LEGACY.binary_search(prefix).is_ok())
    else {
        return semicolon.then(|| Refused {
            written: format!("{name};"),
            text: None,
        });
    };
    let next = at(legacy.len());
    if in_attribute && next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '=') {
        return None;
    }
    Some(Refused {
        written: legacy.to_string(),
        text: find_named(legacy),
    })
}

pub(crate) fn find_named(name: &str) -> Option<&'static str> {
    NAMED
        .binary_search_by(|(named, _)| (*named).cmp(name))
        .ok()
        .map(|i| NAMED[i].1)
}

/// What a template writes for `text`, which a named reference stood
/// for: XML's own name for one of its five, a numeric reference for each
/// character when one is invisible or combines with the one before it,
/// and otherwise the text itself.
pub(crate) fn write_replacement(text: &str) -> String {
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && let Some((name, _)) = XML_ENTITIES.iter().find(|(_, xml)| *xml == c)
    {
        return format!("&{name};");
    }
    if text.chars().any(is_invisible) {
        return text.chars().map(|c| format!("&#{};", c as u32)).collect();
    }
    text.to_string()
}

/// Whether `c` can't be seen as itself in a template: white space,
/// controls, formatting characters (the soft hyphen, zero-width joiners,
/// direction marks), and marks that combine with the character before.
pub(crate) fn is_invisible(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c,
            '\u{AD}'
            | '\u{300}'..='\u{36F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is the WHATWG one html5ever reads by, name for name.
    #[test]
    fn the_table_is_html5evers() {
        let theirs = &markup5ever::data::NAMED_ENTITIES;
        let mut count = 0;
        for (key, &(first, second)) in theirs.entries() {
            if first == 0 {
                // A prefix html5ever keeps for its own matching.
                continue;
            }
            let text: String = [first, second]
                .into_iter()
                .filter(|&c| c != 0)
                .map(|c| char::from_u32(c).unwrap())
                .collect();
            match key.strip_suffix(';') {
                Some(name) => {
                    assert_eq!(find_named(name), Some(text.as_str()), "&{key}");
                }
                None => {
                    assert!(LEGACY.binary_search(key).is_ok(), "&{key} without `;`");
                    assert_eq!(find_named(key), Some(text.as_str()), "&{key}");
                }
            }
            count += 1;
        }
        assert_eq!(count, NAMED.len() + LEGACY.len());
        assert!(NAMED.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(LEGACY.windows(2).all(|pair| pair[0] < pair[1]));
    }

    fn read(text: &str, in_attribute: bool) -> Option<(String, Option<&'static str>)> {
        let chars: Vec<char> = text.chars().collect();
        find_refused(|i| chars.get(i).copied(), in_attribute).map(|r| (r.written, r.text))
    }

    #[test]
    fn names_are_read_as_a_browser_reads_them() {
        assert_eq!(
            read("mdash; x", false),
            Some(("mdash;".into(), Some("\u{2014}")))
        );
        assert_eq!(read("amp; x", false), None);
        assert_eq!(read("apos;", true), None);
        // HTML's uppercase `&AMP;` isn't XML's `&amp;`.
        assert_eq!(read("AMP;", false), Some(("AMP;".into(), Some("&"))));
        // A name that stands for nothing.
        assert_eq!(read("bogus;", false), Some(("bogus;".into(), None)));
        // Without `;`, the longest name a browser reads so: in text
        // always, in an attribute not before a letter, digit or `=`.
        assert_eq!(
            read("copy 2024", false),
            Some(("copy".into(), Some("\u{a9}")))
        );
        assert_eq!(read("notit", false), Some(("not".into(), Some("\u{ac}"))));
        assert_eq!(read("notit;", false), Some(("not".into(), Some("\u{ac}"))));
        assert_eq!(read("copy=2", true), None);
        assert_eq!(read("copyx", true), None);
        assert_eq!(read("copy", true), Some(("copy".into(), Some("\u{a9}"))));
        assert_eq!(read("amp x", false), Some(("amp".into(), Some("&"))));
        // Text that is no name: a bare `&` stays text.
        assert_eq!(read(" and", false), None);
        assert_eq!(read("T", false), None);
        assert_eq!(read("#160;", false), None);
        assert_eq!(read("1;", false), None);
    }

    #[test]
    fn a_replacement_can_be_seen() {
        assert_eq!(write_replacement("\u{2014}"), "\u{2014}");
        assert_eq!(write_replacement("\u{a0}"), "&#160;");
        assert_eq!(write_replacement("\u{ad}"), "&#173;");
        assert_eq!(write_replacement("\u{223e}\u{333}"), "&#8766;&#819;");
        assert_eq!(write_replacement("<"), "&lt;");
        assert_eq!(write_replacement("\""), "&quot;");
    }
}
