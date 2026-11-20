//! What a name may hold, and the one spelling it's compared in.
//!
//! A name is a letter or `_`, then letters, marks, digits and `_`, from
//! any script: Unicode's `XID_Start` and `XID_Continue` (UAX #31). Two
//! kinds of character are left out although Unicode counts them as
//! letters, because they would let two different names look the same:
//!
//! - characters that show as nothing (the zero-width joiner, variation
//!   selectors, Hangul fillers), refused with E0018;
//! - compatibility forms of an ordinary letter (full-width `ｕ`, the
//!   ligature `ﬁ`, mathematical `𝐱`), refused with E0019.
//!
//! What's left is compared in Unicode's composed form (NFC): `café`
//! typed with a single `é` and with `e` plus an accent is one name.
//! The syntax tree keeps the text as written, so every reader of a name
//! goes through [`normalized`].
//!
//! Every place that reads a name from outside the code (a route's
//! `:placeholder`, a regex group, a message key, a command-line option)
//! uses the same rule through [`is_name`] and [`problem`].

use std::borrow::Cow;

use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

use crate::lexer::is_hidden;

/// Whether `c` may start a name.
pub fn is_name_start(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphabetic() || c == '_';
    }
    unicode_ident::is_xid_start(c) && !is_hidden(c) && compatibility(c).is_none()
}

/// Whether `c` may follow the first character of a name.
pub fn is_name_continue(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    unicode_ident::is_xid_continue(c) && !is_hidden(c) && compatibility(c).is_none()
}

/// Whether `text` is a name as written: a start character, then
/// continue characters. It may still be in a decomposed spelling, which
/// [`normalized`] composes.
pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(is_name_start) && chars.all(is_name_continue)
}

/// The spelling a name is compared, stored and printed in: its NFC
/// form. Borrowed when it's already in that form, as every ASCII name
/// is.
pub fn normalized(text: &str) -> Cow<'_, str> {
    if text.is_ascii() || is_nfc_quick(text.chars()) == IsNormalized::Yes {
        return Cow::Borrowed(text);
    }
    let composed: String = text.nfc().collect();
    if composed == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(composed)
    }
}

/// The letters of `text` written as a letter and separate marks, each
/// with the characters it's written as: `('é', "e\u{301}")` for `cafe`
/// plus U+0301. For a message about text that composes differently.
pub fn decomposed_letters(text: &str) -> Vec<(char, String)> {
    let mut found = Vec::new();
    for letter in normalized(text).chars().filter(|c| !c.is_ascii()) {
        let parts: String = std::iter::once(letter).nfd().collect();
        if parts.chars().count() > 1
            && text.contains(&parts)
            && !found.iter().any(|(l, _)| *l == letter)
        {
            found.push((letter, parts));
        }
    }
    found
}

/// The ordinary spelling of a compatibility character (`u` for the
/// full-width `ｕ`, `fi` for the ligature `ﬁ`), or `None` when `c`
/// isn't one: its NFKC form differs from its NFC form.
pub fn compatibility(c: char) -> Option<String> {
    if c.is_ascii() {
        return None;
    }
    let compatible: String = std::iter::once(c).nfkc().collect();
    let canonical: String = std::iter::once(c).nfc().collect();
    (compatible != canonical).then_some(compatible)
}

/// `text` with each compatibility character written in its ordinary
/// spelling, composed: `café` for `ｃａｆé`.
pub fn plain(text: &str) -> String {
    let written: String = text
        .chars()
        .map(|c| compatibility(c).unwrap_or_else(|| c.to_string()))
        .collect();
    normalized(&written).into_owned()
}

/// What kind of compatibility form `c` is, for a message: "full-width
/// letters", "a ligature", and so on.
pub fn compatibility_kind(c: char) -> &'static str {
    match c as u32 {
        0xFF01..=0xFF5E => "full-width letters",
        0xFF61..=0xFFDC => "half-width letters",
        0xFB00..=0xFB4F => "a ligature",
        0x1D400..=0x1D7FF => "mathematical letters",
        0x2460..=0x24FF | 0x1F100..=0x1F1FF | 0x3200..=0x32FF => "circled or enclosed letters",
        0x2070..=0x209F | 0x00B2 | 0x00B3 | 0x00B9 | 0x00AA | 0x00BA | 0x1D2C..=0x1D6A => {
            "a superscript or subscript"
        }
        0x2160..=0x2188 => "Roman numeral characters",
        _ => "a compatibility form of a letter",
    }
}

/// Why `text` can't be a name, in a phrase that follows "it" or the
/// name in a message, or `None` when it can. For a name read from
/// outside the code: a route's placeholder, a regex group, a message
/// key, a command-line option.
pub fn problem(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return Some("is empty".to_string());
    };
    for (index, c) in text.chars().enumerate() {
        let ok = if index == 0 {
            is_name_start(c)
        } else {
            is_name_continue(c)
        };
        if ok {
            continue;
        }
        if is_hidden(c) {
            return Some(format!(
                "has an invisible character in it (U+{:04X})",
                c as u32
            ));
        }
        if let Some(plain) = compatibility(c) {
            return Some(format!(
                "is written with {} (`{c}` for `{plain}`)",
                compatibility_kind(c)
            ));
        }
        if index == 0 {
            return Some(if first.is_ascii_digit() || first.is_numeric() {
                "starts with a digit".to_string()
            } else {
                format!("starts with `{first}`, which a name can't start with")
            });
        }
        return Some(format!("holds `{c}`, which can't be part of a name"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_from_any_script_are_names() {
        for name in [
            "café",
            "Élève",
            "名前",
            "नाम",
            "x٣",
            "_1",
            "хорошо",
            "setИмя",
        ] {
            assert!(is_name(name), "{name} should be a name");
        }
    }

    #[test]
    fn a_mark_or_a_digit_cannot_start_a_name() {
        // An accent on its own, and an Arabic-Indic digit: both may
        // follow the first character, neither may be it.
        assert!(!is_name("\u{301}tat"));
        assert!(!is_name("٣x"));
        assert!(is_name("e\u{301}tat"));
    }

    #[test]
    fn invisible_and_compatibility_characters_are_not_name_characters() {
        assert!(!is_name("a\u{200D}b"));
        assert!(!is_name("ab\u{FE0F}"));
        // A Hangul filler is a letter that shows as nothing.
        assert!(!is_name("\u{3164}"));
        assert!(!is_name("ｕｓｅｒ"));
        assert!(!is_name("ﬁle"));
        assert!(!is_name("𝐱"));
        assert_eq!(compatibility('ﬁ').as_deref(), Some("fi"));
        assert_eq!(compatibility('é'), None);
    }

    #[test]
    fn names_are_compared_composed() {
        assert_eq!(normalized("cafe\u{301}"), "café");
        assert_eq!(normalized("café").as_bytes(), b"caf\xc3\xa9");
        assert!(matches!(normalized("plain"), Cow::Borrowed(_)));
        // The Kelvin sign is the one character outside ASCII whose
        // composed form is ASCII.
        assert_eq!(normalized("\u{212A}"), "K");
    }

    #[test]
    fn a_problem_is_named() {
        assert_eq!(problem("名前"), None);
        assert_eq!(
            problem("ｕｓｅｒ").as_deref(),
            Some("is written with full-width letters (`ｕ` for `u`)")
        );
        assert_eq!(problem("2fa").as_deref(), Some("starts with a digit"));
        assert_eq!(
            problem("a\u{200B}b").as_deref(),
            Some("has an invisible character in it (U+200B)")
        );
        assert_eq!(
            problem("a-b").as_deref(),
            Some("holds `-`, which can't be part of a name")
        );
    }
}
