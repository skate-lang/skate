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
//! A name may instead be made of emoji, and only of emoji (`🚀`,
//! `👍🏽`, `🇫🇷🇩🇪`): never letters and emoji together, or `price➖discount`
//! would be one name that reads as a subtraction. Each emoji is one of
//! Unicode's recommended (RGI) emoji sequences (UTS #51), but for the
//! keycaps, which begin with a digit, `#` or `*`, and a skin-tone
//! modifier on its own. One written without a variation selector its
//! full form has (`❤` for `❤` plus U+FE0F) is the same emoji, compared
//! in the full form.
//!
//! Every place that reads a name from outside the code (a route's
//! `:placeholder`, a regex group, a message key, a command-line option)
//! uses the same rule through [`is_name`] and [`problem`].

use std::borrow::Cow;

use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

use crate::lexer::is_hidden;

mod emoji;

/// The Unicode version of the emoji table.
pub const EMOJI_VERSION: &str = emoji::VERSION;

/// Every emoji a name may be made of, for the lexer's tests.
#[cfg(test)]
pub(crate) const EMOJI_FOR_TESTS: &[&str] = emoji::EMOJI;

/// The emoji `text` starts with, when it starts with one: its length in
/// bytes as written, and its full form. The longest one, so `👍🏽` is one
/// emoji and not `👍` with a stray skin tone.
pub fn emoji_at(text: &str) -> Option<(usize, &'static str)> {
    if text.as_bytes().first().is_none_or(u8::is_ascii) {
        return None;
    }
    let mut ends = [0; emoji::LONGEST];
    let mut count = 0;
    for (index, c) in text.char_indices().take(emoji::LONGEST) {
        ends[count] = index + c.len_utf8();
        count += 1;
    }
    for &end in ends[..count].iter().rev() {
        let written = &text[..end];
        if let Ok(found) = emoji::EMOJI.binary_search(&written) {
            return Some((end, emoji::EMOJI[found]));
        }
        if let Ok(found) = emoji::SHORT_FORMS.binary_search_by(|(short, _)| short.cmp(&written)) {
            return Some((end, emoji::SHORT_FORMS[found].1));
        }
    }
    None
}

/// The emoji `text` is made of, each as written, or `None` when it
/// isn't wholly emoji.
pub fn emoji_in(text: &str) -> Option<Vec<&str>> {
    let mut found = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (length, _) = emoji_at(rest)?;
        found.push(&rest[..length]);
        rest = &rest[length..];
    }
    (!found.is_empty()).then_some(found)
}

/// Whether `text` is a name made of emoji.
pub fn is_emoji_name(text: &str) -> bool {
    emoji_in(text).is_some()
}

/// Whether `c` is a skin-tone modifier, U+1F3FB to U+1F3FF.
pub fn is_skin_tone(c: char) -> bool {
    matches!(c, '\u{1F3FB}'..='\u{1F3FF}')
}

/// Whether `c` is a regional indicator, one of the letters two of which
/// write a flag (`🇫` and `🇷` for `🇫🇷`).
pub fn is_flag_letter(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}

/// Whether `text` holds an emoji, or a piece of one: a skin-tone
/// modifier or a flag letter on its own.
fn has_emoji(text: &str) -> bool {
    text.char_indices()
        .any(|(at, c)| is_skin_tone(c) || is_flag_letter(c) || emoji_at(&text[at..]).is_some())
}

/// `text` with each emoji in its full form: `❤` gains its U+FE0F.
fn qualified(text: &str) -> Cow<'_, str> {
    // A letter name has no emoji; `ℹ` is a letter without its U+FE0F.
    if text
        .chars()
        .all(|c| c.is_ascii() || unicode_ident::is_xid_continue(c))
    {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut rest = text;
    let mut changed = false;
    while let Some(c) = rest.chars().next() {
        let length = match emoji_at(rest) {
            Some((length, full)) => {
                changed |= full != &rest[..length];
                out.push_str(full);
                length
            }
            None => {
                out.push(c);
                c.len_utf8()
            }
        };
        rest = &rest[length..];
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}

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
/// continue characters, or emoji only. It may still be in a decomposed
/// spelling, or have an emoji in a short form, which [`normalized`]
/// writes in full.
pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    (chars.next().is_some_and(is_name_start) && chars.all(is_name_continue)) || is_emoji_name(text)
}

/// The spelling a name is compared, stored and printed in: its NFC
/// form, with each emoji in its full form. Borrowed when it's already
/// in that form, as every ASCII name is.
pub fn normalized(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    if is_nfc_quick(text.chars()) == IsNormalized::Yes {
        return qualified(text);
    }
    let composed: String = text.nfc().collect();
    match qualified(&composed) {
        Cow::Owned(full) => Cow::Owned(full),
        Cow::Borrowed(_) if composed == text => Cow::Borrowed(text),
        Cow::Borrowed(_) => Cow::Owned(composed),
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
    if is_emoji_name(text) {
        return None;
    }
    if has_emoji(text) {
        return Some(if text.chars().any(is_name_continue) {
            "joins letters and emoji, and a name is one or the other".to_string()
        } else {
            "holds a piece of an emoji, not a whole one".to_string()
        });
    }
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
    fn emoji_are_names_and_never_beside_letters() {
        // A ZWJ sequence (man, woman, girl), a skin tone, two flags, a
        // subdivision flag (England, a tag sequence), and three emoji.
        for name in [
            "👨\u{200D}👩\u{200D}👧",
            "👍🏽",
            "🇫🇷🇩🇪",
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            "🚀🚀🚀",
        ] {
            assert!(is_name(name), "{name} should be a name");
        }
        assert_eq!(emoji_in("🇫🇷🇩🇪"), Some(vec!["🇫🇷", "🇩🇪"]));
        assert_eq!(emoji_in("👨\u{200D}👩\u{200D}👧").map(|e| e.len()), Some(1));
        for name in [
            "deploy🚀",
            "🚀deploy",
            "price➖discount",
            "🚀_1",
            // A skin tone or a flag letter alone, and an odd flag letter.
            "🏽",
            "🇫",
            "🇫🇷🇩",
            // A keycap, with and without its U+FE0F.
            "1\u{FE0F}\u{20E3}",
            "#\u{20E3}",
        ] {
            assert!(!is_name(name), "{name} shouldn't be a name");
        }
        assert_eq!(
            problem("deploy🚀").as_deref(),
            Some("joins letters and emoji, and a name is one or the other")
        );
        assert_eq!(
            problem("🇫").as_deref(),
            Some("holds a piece of an emoji, not a whole one")
        );
        assert_eq!(problem("🚀"), None);
    }

    #[test]
    fn an_emoji_is_compared_in_its_full_form() {
        // `❤` and `☺` are text by default: their emoji forms add U+FE0F.
        assert_eq!(normalized("❤"), "❤\u{FE0F}");
        assert_eq!(normalized("❤☺"), "❤\u{FE0F}☺\u{FE0F}");
        assert!(matches!(normalized("❤\u{FE0F}"), Cow::Borrowed(_)));
        // Heart on fire is a ZWJ sequence whose heart takes U+FE0F.
        assert_eq!(normalized("❤\u{200D}🔥"), "❤\u{FE0F}\u{200D}🔥");
        // An emoji that has no U+FE0F gains none, and a skin tone stays.
        assert_eq!(normalized("👍🏽"), "👍🏽");
        // `ℹ` without U+FE0F is a letter, and not made an emoji.
        assert_eq!(normalized("ℹ"), "ℹ");
        assert_eq!(emoji_at("ℹ"), None);
        assert_eq!(emoji_at("ℹ\u{FE0F}"), Some((6, "ℹ\u{FE0F}")));
    }

    #[test]
    fn the_emoji_table_is_whole_and_sorted() {
        // Binary search needs both tables sorted.
        assert!(emoji::EMOJI.windows(2).all(|w| w[0] < w[1]));
        assert!(emoji::SHORT_FORMS.windows(2).all(|w| w[0].0 < w[1].0));
        // Unicode's recommended emoji (3,953 in 17.0), without the 12
        // keycaps and the 5 skin tones on their own.
        assert_eq!(emoji::EMOJI.len(), 3953 - 12 - 5);
        for &full in emoji::EMOJI {
            assert_eq!(emoji_at(full), Some((full.len(), full)), "{full:?}");
            assert_eq!(normalized(full), full);
        }
        for &(short, full) in emoji::SHORT_FORMS {
            assert_eq!(emoji_at(short), Some((short.len(), full)), "{short:?}");
            assert_eq!(normalized(short), full);
            assert_eq!(short.replace('\u{FE0F}', ""), full.replace('\u{FE0F}', ""));
        }
    }

    #[test]
    fn the_emoji_table_has_the_unicode_version_of_the_lexer_table() {
        let lexer = include_str!("lexer/unicode.rs");
        assert!(
            lexer.contains(&format!("from Unicode {EMOJI_VERSION}.")),
            "the two generated tables come from different Unicode versions; run tools/unicode-tables.py for both"
        );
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
