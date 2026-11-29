//! Names that look the same and aren't.
//!
//! A name may use letters from any script, and some letters of one
//! script look exactly like another's: Cyrillic `а` and Latin `a`,
//! Greek `ο` and Latin `o`. Two such names are different names that
//! nobody reading a line can tell apart, so declaring both in one
//! program is an error (E0228), and the standard library's names count,
//! so a look-alike `Rеsponse` is caught. Looking the same is having the
//! same skeleton (UTS #39): each character replaced by the one it's
//! mistaken for. Two ASCII names are never a pair: the skeleton folds
//! `l` and `1` together, which is a font's problem, not an attack.
//!
//! One name that mixes Latin letters with look-alike letters of
//! another script (`аdmin`, with a Cyrillic `а`) is a warning (L0019),
//! even with no Latin twin declared: it reads as a word it isn't. A
//! name wholly in one script never is, whatever it resembles: the
//! Russian `хорошо` has an all-Latin skeleton and is just Russian.
//!
//! Emoji names pair the same way, with one addition: the skeleton
//! leaves out skin tones, so `👍` and `👍🏽` are different names that
//! one program may not both declare. The skeleton already leaves out
//! the joiner, so a joined `👨‍👩‍👧` pairs with the three emoji `👨👩👧`.

use std::collections::HashMap;
use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};
use skate_syntax::{Parse, SyntaxKind::*, names};
use unicode_script::{Script, UnicodeScript};

use crate::collect::{name_range, name_text, sigil_name};
use crate::{Analysis, Program};

/// What a name looks like: its UTS #39 skeleton, without skin tones.
/// Two names with one skeleton read the same.
pub(crate) fn skeleton(name: &str) -> String {
    let toneless: String = name.chars().filter(|&c| !names::is_skin_tone(c)).collect();
    unicode_security::skeleton(&toneless).collect()
}

/// The skin tones in `name`.
fn tones(name: &str) -> Vec<char> {
    name.chars().filter(|&c| names::is_skin_tone(c)).collect()
}

/// How many emoji `name` is made of, when it's an emoji name.
fn emoji_count(name: &str) -> Option<usize> {
    names::emoji_in(name).map(|emoji| emoji.len())
}

/// The labels for two emoji names that look the same, when what sets
/// them apart is a skin tone or a joiner, and whether it's a skin tone.
fn emoji_labels(here: &str, there: &str) -> Option<(String, String, bool)> {
    let (mine, theirs) = (emoji_count(here)?, emoji_count(there)?);
    let toneless =
        |name: &str| -> String { name.chars().filter(|&c| !names::is_skin_tone(c)).collect() };
    if toneless(here) == toneless(there) {
        let label = |name: &str, end: &str| match tones(name).as_slice() {
            [] => format!("`{name}` has no skin tone{end}"),
            tones => format!(
                "`{name}` has {} ({}){end}",
                if tones.len() == 1 {
                    "a skin tone"
                } else {
                    "skin tones"
                },
                code_points(tones)
            ),
        };
        return Some((
            label(here, ""),
            label(there, ", and is declared here"),
            true,
        ));
    }
    if mine == theirs {
        return None;
    }
    let label = |name: &str, count: usize, end: &str| match count {
        1 => format!("`{name}` is one emoji, joined with U+200D{end}"),
        count => {
            let words = [
                "two", "three", "four", "five", "six", "seven", "eight", "nine",
            ];
            let count = words
                .get(count - 2)
                .map_or_else(|| count.to_string(), |word| word.to_string());
            format!("`{name}` is {count} emoji side by side{end}")
        }
    };
    Some((
        label(here, mine, ""),
        label(there, theirs, ", and is declared here"),
        false,
    ))
}

/// A letter's script, or `None` for characters every script shares
/// (digits, `_`) and marks that take the script of the letter before.
fn script(c: char) -> Option<Script> {
    match c.script() {
        Script::Common | Script::Inherited | Script::Unknown => None,
        script => Some(script),
    }
}

/// The one script every letter of `name` is in, if there is one.
fn only_script(name: &str) -> Option<Script> {
    let mut scripts = name.chars().filter_map(script);
    let first = scripts.next()?;
    scripts.all(|s| s == first).then_some(first)
}

/// The characters of `name` that `other` doesn't have, each once.
fn differing(name: &str, other: &str) -> Vec<char> {
    let mut found: Vec<char> = Vec::new();
    for c in name.chars() {
        if !other.contains(c) && !found.contains(&c) {
            found.push(c);
        }
    }
    found
}

fn quoted_list(chars: &[char]) -> String {
    let quoted: Vec<String> = chars.iter().map(|c| format!("`{c}`")).collect();
    match quoted.as_slice() {
        [one] => one.clone(),
        [rest @ .., last] => format!("{}, {last}", rest.join(", ")),
        [] => String::new(),
    }
}

fn code_points(chars: &[char]) -> String {
    chars
        .iter()
        .map(|&c| format!("U+{:04X}", c as u32))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What sets `name` apart from `other`, which looks the same: "`р`,
/// `а`, `у` here are Cyrillic (U+0440, U+0430, U+0443)".
pub(crate) fn what_differs(name: &str, other: &str) -> String {
    if let Some((_, _, tone)) = emoji_labels(name, other) {
        return if tone {
            format!("`{name}` and `{other}` differ only in skin tone")
        } else {
            format!("`{name}` and `{other}` differ only in the joiner (U+200D) between emoji")
        };
    }
    let mine = differing(name, other);
    if mine.is_empty() {
        return format!("spelled differently from `{other}`");
    }
    let is = if mine.len() == 1 { "is" } else { "are" };
    let shared = mine
        .iter()
        .map(|&c| script(c))
        .reduce(|a, b| if a == b { a } else { None })
        .flatten();
    let theirs = differing(other, name);
    match shared {
        Some(script) if !other.chars().any(|c| c.script() == script) => format!(
            "{} here {is} {} ({})",
            quoted_list(&mine),
            script.full_name(),
            code_points(&mine)
        ),
        _ if theirs.is_empty() => {
            format!("{} here {is} {}", quoted_list(&mine), code_points(&mine))
        }
        _ => format!(
            "{} here {is} {}, where `{other}` has {} ({})",
            quoted_list(&mine),
            code_points(&mine),
            quoted_list(&theirs),
            code_points(&theirs)
        ),
    }
}

/// How the other name of a pair is labelled: "`paypal`, in Latin
/// letters", when that's what sets it apart from `here`.
fn other_label(name: &str, here: &str) -> String {
    match only_script(name) {
        Some(script) if only_script(here) != Some(script) => {
            format!("`{name}`, in {} letters", script.full_name())
        }
        _ => format!("`{name}` is declared here"),
    }
}

/// A declared name: the first place it's declared.
#[derive(Debug, Clone)]
pub(crate) struct Declared {
    name: String,
    file: FileId,
    range: Range<usize>,
    is_std: bool,
    /// What it looks like: [`skeleton`] of the name, worked out once.
    looks: String,
}

/// Every name the files of `parsed` declare, in order: bindings,
/// parameters, fields, types and type variables. The standard
/// library's are worked out once and kept with its analysis (see
/// [`crate::analyze`]), as finding a name's skeleton is most of what
/// this check costs.
pub(crate) fn declared(program: &Program, parsed: &[(FileId, Parse)]) -> Vec<Declared> {
    let mut found = Vec::new();
    for (file, parse) in parsed {
        let is_std = program.info(*file).is_std;
        for element in parse.syntax_node().descendants_with_tokens() {
            let (name, range) = match &element {
                rowan::NodeOrToken::Node(node) if node.kind() == NAME => {
                    (name_text(node), name_range(node))
                }
                rowan::NodeOrToken::Token(token) if token.kind() == TYPE_VAR => {
                    let name = sigil_name(token.text());
                    let range: Range<usize> = skate_syntax::byte_range(token.text_range());
                    (
                        name.trim_start_matches('$').to_string(),
                        range.start + 1..range.end,
                    )
                }
                _ => continue,
            };
            // A name the lexer refused (E0019, E0018) has been reported.
            if !names::is_name(&name) {
                continue;
            }
            let looks = skeleton(&name);
            found.push(Declared {
                name,
                file: *file,
                range,
                is_std,
                looks,
            });
        }
    }
    found
}

fn span(file: FileId, range: Range<usize>) -> Span {
    Span {
        file,
        start: range.start,
        end: range.end,
    }
}

/// E0228 for each name that looks the same as another declared in the
/// program, and L0019 for each of the program's own names that mixes
/// Latin with look-alike letters of another script.
///
/// `std` is what [`declared`] found in the standard library, and
/// `parsed` the files after it. The names are taken in the program's
/// own files first, then the standard library's.
pub(crate) fn check(
    program: &Program,
    parsed: &[(FileId, Parse)],
    std: &[Declared],
    analysis: &mut Analysis,
) {
    let rest = declared(program, parsed);
    let declared: Vec<&Declared> = rest
        .iter()
        .filter(|d| !d.is_std)
        .chain(std)
        .chain(rest.iter().filter(|d| d.is_std))
        .collect();
    // The first declaration of each name, then the names by skeleton.
    let mut first: HashMap<&str, &Declared> = HashMap::new();
    let mut by_skeleton: HashMap<String, Vec<&Declared>> = HashMap::new();
    for declaration in declared {
        if first.contains_key(declaration.name.as_str()) {
            continue;
        }
        first.insert(&declaration.name, declaration);
        by_skeleton
            .entry(declaration.looks.clone())
            .or_default()
            .push(declaration);
    }
    let mut groups: Vec<&Vec<&Declared>> = by_skeleton.values().filter(|g| g.len() > 1).collect();
    groups.sort_by_key(|group| (group[0].file, group[0].range.start));
    for group in groups {
        for (index, name) in group.iter().enumerate().skip(1) {
            // Paired with the first name it looks like that isn't ASCII
            // alongside it: two ASCII names are never a pair.
            let Some(other) = group[..index]
                .iter()
                .find(|other| !(other.name.is_ascii() && name.name.is_ascii()))
            else {
                continue;
            };
            // Reported where the program can change it: at its own
            // name, unless the standard library's is the later one.
            let (here, there) = if name.is_std && !other.is_std {
                (*other, *name)
            } else {
                (*name, *other)
            };
            analysis.diagnostics.push(pair(here, there));
        }
    }
    for declaration in first.values().filter(|d| !d.is_std) {
        if let Some(lint) = mixed_script(declaration) {
            analysis.lints.push(lint);
        }
    }
}

fn pair(here: &Declared, there: &Declared) -> Diagnostic {
    let rename = format!(
        "rename `{}` or `{}` so the two read differently",
        here.name, there.name
    );
    let (headline, primary, secondary, note, help) = match emoji_labels(&here.name, &there.name) {
        Some((primary, secondary, true)) => (
            format!(
                "`{}` and `{}` differ only in skin tone, so they look alike but are different names",
                here.name, there.name
            ),
            primary,
            secondary,
            "A skin tone is hard to see on many screens, so nobody reading a line could be sure which of the two it uses.",
            rename,
        ),
        Some((primary, secondary, false)) => {
            // The joined one prints as its parts, so the message
            // says which is which.
            let (joined, apart) = if emoji_count(&here.name) < emoji_count(&there.name) {
                (&here.name, &there.name)
            } else {
                (&there.name, &here.name)
            };
            (
                format!(
                    "`{joined}`, joined with U+200D, and `{apart}`, side by side, look the same but are different names"
                ),
                primary,
                secondary,
                "Where a device has no picture for a joined emoji it shows the emoji it joins side by side, as Skate's own messages do, so nobody reading a line could be sure which of the two it uses.",
                format!(
                    "rename the joined emoji or the side-by-side `{apart}` so the two read differently"
                ),
            )
        }
        None => (
            format!(
                "`{}` and `{}` look the same but are different names",
                here.name, there.name
            ),
            what_differs(&here.name, &there.name),
            other_label(&there.name, &here.name),
            "Skate tells names apart by their characters, so these are two names, and nobody reading a line can tell which one it uses.",
            rename,
        ),
    };
    Diagnostic::error("E0228", headline)
        .primary(span(here.file, here.range.clone()), primary)
        .secondary(span(there.file, there.range.clone()), secondary)
        .note(note)
        .help(help)
}

/// The Latin spelling a mixed-script name reads as, when every one of
/// its letters outside Latin has a Latin look-alike: `admin` for `аdmin`
/// with a Cyrillic `а`. `None` for a name wholly in one script, or one
/// with a letter that looks like no Latin one (`setИмя`).
pub(crate) fn reads_as_latin(name: &str) -> Option<String> {
    let latin = name.chars().any(|c| script(c) == Some(Script::Latin));
    let other = name
        .chars()
        .any(|c| script(c).is_some_and(|s| s != Script::Latin));
    if !latin || !other {
        return None;
    }
    let mut read = String::new();
    for c in name.chars() {
        match script(c) {
            Some(Script::Latin) | None => read.push(c),
            Some(_) => {
                let looks = skeleton(&c.to_string());
                let is_latin =
                    !looks.is_empty() && looks.chars().all(|l| script(l) == Some(Script::Latin));
                if !is_latin {
                    return None;
                }
                read.push_str(&looks);
            }
        }
    }
    Some(names::normalized(&read).into_owned())
}

/// L0019, for a name that mixes Latin with look-alike letters.
fn mixed_script(declaration: &Declared) -> Option<Diagnostic> {
    let name = &declaration.name;
    let latin = reads_as_latin(name)?;
    let foreign: Vec<char> = name
        .chars()
        .filter(|&c| script(c).is_some_and(|s| s != Script::Latin))
        .collect();
    let script_name = foreign
        .iter()
        .filter_map(|&c| script(c))
        .reduce(|a, b| if a == b { a } else { Script::Unknown })
        .filter(|s| *s != Script::Unknown)
        .map_or("another script", |s| s.full_name());
    let foreign = dedup(&foreign);
    let (headline, is) = if foreign.len() == 1 {
        (
            format!("`{name}` mixes a {script_name} letter into a Latin name"),
            "is",
        )
    } else {
        (
            format!("`{name}` mixes {script_name} letters into a Latin name"),
            "are",
        )
    };
    let label = format!(
        "{} {is} {script_name} ({}); the rest is Latin",
        quoted_list(&foreign),
        code_points(&foreign)
    );
    let mut lint = Diagnostic::warning("L0019", headline)
        .primary(span(declaration.file, declaration.range.clone()), label)
        .note(format!(
            "It reads as `{latin}` but is a different name, so code or JSON that spells it `{latin}` won't find it."
        ));
    if names::is_name(&latin) {
        lint = lint.suggest(
            format!("type it with Latin letters, here and where it's used: `{latin}`"),
            [Edit::replace(
                span(declaration.file, declaration.range.clone()),
                latin.clone(),
            )],
            Applicability::NeedsReview,
        );
    }
    Some(lint)
}

fn dedup(chars: &[char]) -> Vec<char> {
    let mut found = Vec::new();
    for &c in chars {
        if !found.contains(&c) {
            found.push(c);
        }
    }
    found
}

/// For S6: the name among `candidates` that looks like `name` (the same
/// skeleton) without being it.
pub(crate) fn lookalike<'a>(
    name: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let wanted = skeleton(name);
    candidates
        .into_iter()
        .find(|candidate| *candidate != name && skeleton(candidate) == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_alikes_share_a_skeleton() {
        // Cyrillic `а`, `р`, `у` and `о`; Greek omicron.
        assert_eq!(skeleton("раураl"), skeleton("paypal"));
        assert_eq!(skeleton("ѕсоре"), skeleton("scope"));
        assert_eq!(skeleton("ο"), skeleton("o"));
        assert_eq!(skeleton("ß"), skeleton("ẞ"));
        // Merely similar isn't the same: `ss` doesn't look like `ß`.
        assert_ne!(skeleton("ss"), skeleton("ß"));
        assert_ne!(skeleton("admin"), skeleton("adrnin2"));
    }

    #[test]
    fn emoji_that_differ_in_skin_tone_or_a_joiner_share_a_skeleton() {
        assert_eq!(skeleton("👍"), skeleton("👍🏽"));
        assert_eq!(skeleton("👍🏻"), skeleton("👍🏿"));
        assert_eq!(skeleton("👨\u{200D}👩\u{200D}👧"), skeleton("👨👩👧"));
        // A different emoji is a different skeleton.
        assert_ne!(skeleton("👍"), skeleton("👎"));
        assert_ne!(skeleton("🇫🇷"), skeleton("🇩🇪"));
    }

    #[test]
    fn an_emoji_pair_says_what_sets_it_apart() {
        assert_eq!(
            emoji_labels("👍🏽", "👍"),
            Some((
                "`👍🏽` has a skin tone (U+1F3FD)".to_string(),
                "`👍` has no skin tone, and is declared here".to_string(),
                true
            ))
        );
        assert_eq!(
            emoji_labels("👨👩👧", "👨\u{200D}👩\u{200D}👧"),
            Some((
                "`👨👩👧` is three emoji side by side".to_string(),
                "`👨\u{200D}👩\u{200D}👧` is one emoji, joined with U+200D, and is declared here"
                    .to_string(),
                false
            ))
        );
    }

    #[test]
    fn a_mixed_name_reads_as_latin_only_when_every_other_letter_has_a_twin() {
        assert_eq!(reads_as_latin("аdmin").as_deref(), Some("admin"));
        assert_eq!(reads_as_latin("setИмя"), None);
        assert_eq!(reads_as_latin("хорошо"), None);
        assert_eq!(reads_as_latin("admin"), None);
    }

    #[test]
    fn what_differs_names_the_letters_and_their_script() {
        assert_eq!(
            what_differs("раураl", "paypal"),
            "`р`, `а`, `у` here are Cyrillic (U+0440, U+0430, U+0443)"
        );
        assert_eq!(
            what_differs("ẞ", "ß"),
            "`ẞ` here is U+1E9E, where `ß` has `ß` (U+00DF)"
        );
    }
}
