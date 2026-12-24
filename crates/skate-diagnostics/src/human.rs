//! Rendering diagnostics for people, in the style of rustc.

use std::collections::BTreeMap;

use annotate_snippets::renderer::DecorStyle;
use annotate_snippets::{AnnotationKind, Group, Level as Snippets, Patch, Renderer, Snippet};

use crate::{Applicability, Diagnostic, FileId, Files, Level};

/// Renders diagnostics as human-readable text, with or without colour.
/// Each diagnostic ends with a blank line.
pub fn render_human(diagnostics: &[Diagnostic], files: &Files, color: bool) -> String {
    let renderer = if color {
        Renderer::styled()
    } else {
        Renderer::plain()
    }
    .decor_style(DecorStyle::Unicode);

    let mut out = String::new();
    for diagnostic in merge_repeats(diagnostics) {
        out.push_str(&emoji_aligned(
            &renderer.render(&report(&diagnostic, files)),
        ));
        out.push_str("\n\n");
    }
    out
}

/// A character that joins the one before it into one emoji, which the
/// renderer measures on its own: U+FE0F (which makes `❤` two columns
/// wide), a skin tone, a keycap's U+20E3, a tag letter, and U+200D.
fn joins_emoji(c: char) -> bool {
    matches!(
        c,
        '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{20E3}' | '\u{E0020}'..='\u{E007F}' | '\u{200D}'
    )
}

/// The renderer's width for a character: its own, character by
/// character, as `annotate-snippets` measures.
fn char_width(c: char) -> usize {
    unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)
}

/// A rendered line, as its text and the colour codes in it.
enum Piece<'a> {
    Code(&'a str),
    Char(char),
}

fn pieces(line: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if c == '\u{1b}' {
            let end = rest
                .char_indices()
                .skip(1)
                .find(|&(_, c)| c.is_ascii_alphabetic())
                .map_or(rest.len(), |(at, c)| at + c.len_utf8());
            out.push(Piece::Code(&rest[..end]));
            rest = &rest[end..];
        } else {
            out.push(Piece::Char(c));
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Where an emoji sits in a source line: its first column and its width
/// as the renderer measured it, then its width as it shows.
type Columns = (usize, usize, usize);

/// Where each emoji written with more than one character sits in a
/// source line, when the renderer measured it wrong.
fn emoji_columns(source: &str) -> Vec<Columns> {
    let chars: Vec<char> = source.chars().collect();
    let mut found = Vec::new();
    let mut column = 0;
    let mut index = 0;
    while index < chars.len() {
        let start = index;
        index += 1;
        // A pair of flag letters is one flag.
        if matches!(chars[start], '\u{1F1E6}'..='\u{1F1FF}')
            && chars
                .get(index)
                .is_some_and(|c| matches!(c, '\u{1F1E6}'..='\u{1F1FF}'))
        {
            index += 1;
        }
        while index < chars.len() && joins_emoji(chars[index]) {
            // A joiner takes the emoji after it into this one.
            index += if chars[index] == '\u{200D}' { 2 } else { 1 };
        }
        let index_end = index.min(chars.len());
        index = index_end;
        let cluster: String = chars[start..index_end].iter().collect();
        let shown: usize = cluster.chars().map(char_width).sum();
        if index_end - start > 1 {
            let width = unicode_width::UnicodeWidthStr::width(cluster.as_str());
            if width != shown {
                found.push((column, shown, width));
            }
        }
        column += shown;
    }
    found
}

/// The rest of a run of underline marks, where an emoji shows wider or
/// narrower than the renderer measured it.
fn fill(c: char) -> char {
    match c {
        '━' | '┯' | '┷' | '┳' | '┻' | '┿' => '━',
        '─' | '┬' | '┴' | '┼' => '─',
        _ => ' ',
    }
}

/// The renderer measures a line character by character, so an emoji
/// written with several (`👍🏽` with its skin tone, `❤️` with U+FE0F) is
/// measured wider or narrower than it shows, and every mark under it
/// and after it on the line slides. This redraws the marks under each
/// such line by the width the line shows at, measured as the formatter
/// measures it. A joined emoji needs nothing: the renderer prints it
/// without its joiners, as the emoji it joins, which it measures right.
fn emoji_aligned(rendered: &str) -> String {
    if !rendered.chars().any(joins_emoji) {
        return rendered.to_string();
    }
    let mut out: Vec<String> = Vec::new();
    // The gutter's width and the emoji in the source line above.
    let mut above: Option<(usize, Vec<Columns>)> = None;
    for line in rendered.split('\n') {
        let pieces = pieces(line);
        let text: Vec<char> = pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Char(c) => Some(*c),
                Piece::Code(_) => None,
            })
            .collect();
        // The bar after the gutter, or the corner that closes it.
        let bar = text.iter().position(|&c| c == '│' || c == '╰');
        let gutter: String = bar.map_or(String::new(), |bar| text[..bar].iter().collect());
        // `12 │ source`: a source line.
        if let Some(bar) = bar
            && gutter.trim().chars().all(|c| c.is_ascii_digit())
            && !gutter.trim().is_empty()
            && gutter.ends_with(' ')
        {
            let source: String = text.iter().skip(bar + 2).collect();
            let columns = emoji_columns(&source);
            above = (!columns.is_empty()).then_some((bar, columns));
            out.push(line.to_string());
            continue;
        }
        // `   │   ━━━━ label`: marks under it.
        let Some((width, columns)) = &above else {
            out.push(line.to_string());
            continue;
        };
        if bar != Some(*width) || !gutter.chars().all(|c| c == ' ') {
            above = None;
            out.push(line.to_string());
            continue;
        }
        out.push(redraw(&pieces, width + 2, columns));
    }
    out.join("\n")
}

/// A line of marks with each emoji's columns redrawn at the width it
/// shows. The marks start after `skip` characters; a label's text after
/// them is kept as it is.
fn redraw(pieces: &[Piece<'_>], skip: usize, columns: &[Columns]) -> String {
    let mut out = String::new();
    let mut seen = 0;
    let mut marks = true;
    // The renderer's column of each character after the gutter.
    let mut column = 0;
    // Inside an emoji's columns: its end, its width as shown, and
    // whether its first mark has been drawn.
    let mut inside: Option<(usize, usize, bool)> = None;
    for piece in pieces {
        let c = match piece {
            Piece::Code(code) => {
                out.push_str(code);
                continue;
            }
            Piece::Char(c) => *c,
        };
        seen += 1;
        if seen <= skip {
            out.push(c);
            continue;
        }
        marks &= c == ' ' || ('\u{2500}'..='\u{257F}').contains(&c);
        if !marks {
            out.push(c);
            continue;
        }
        if inside.is_some_and(|(end, _, _)| column >= end) {
            inside = None;
        }
        if inside.is_none()
            && let Some(&(start, shown, width)) = columns.iter().find(|(s, _, _)| *s == column)
        {
            inside = Some((start + shown, width, false));
        }
        match &mut inside {
            Some((_, width, drawn)) if !*drawn => {
                out.push(c);
                for _ in 1..*width {
                    out.push(fill(c));
                }
                *drawn = true;
            }
            Some(_) => {}
            None => out.push(c),
        }
        column += 1;
    }
    out
}

/// Merges the errors that one mistake causes at several places into one
/// error with a label at each place. They have the same explanation and
/// advice, such as ``unknown name `Entry` `` at each use of a renamed
/// type. Only the human form does this: the JSON keeps one diagnostic
/// per place, which is what an editor marks.
///
/// Only errors about a name the program doesn't have: there the same
/// headline means one cause, a name misspelt or renamed, wherever it's
/// used. Two `break`s outside a loop look alike but are two mistakes.
/// And only when nothing would be lost: one label each, and help
/// without edits (a fix's edits belong to its place).
const ONE_CAUSE: &[&str] = &[
    // An unknown name.
    "E0206", // A member the type doesn't have.
    "E0325",
];

fn merge_repeats(diagnostics: &[Diagnostic]) -> Vec<Diagnostic> {
    let mergeable = |d: &Diagnostic| {
        ONE_CAUSE.contains(&d.code.as_str())
            && d.labels.len() == 1
            && d.labels[0].primary
            && d.help.iter().all(|h| h.edits.is_empty())
    };
    let same = |a: &Diagnostic, b: &Diagnostic| {
        a.level == b.level
            && a.code == b.code
            && a.message == b.message
            && a.notes == b.notes
            && a.labels[0].message == b.labels[0].message
            && a.help == b.help
    };
    let mut merged: Vec<(Diagnostic, usize)> = Vec::new();
    for diagnostic in diagnostics {
        // An entry already merged has several labels; its first is the
        // one compared.
        if mergeable(diagnostic)
            && let Some((first, count)) = merged.iter_mut().find(|(first, _)| {
                first.help.iter().all(|h| h.edits.is_empty())
                    && first.labels.iter().all(|l| l.primary)
                    && same(first, diagnostic)
            })
        {
            first.labels.extend(diagnostic.labels.iter().cloned());
            *count += 1;
            continue;
        }
        merged.push((diagnostic.clone(), 1));
    }
    merged
        .into_iter()
        .map(|(mut diagnostic, count)| {
            if count > 1 {
                diagnostic.message = format!("{}, in {count} places", diagnostic.message);
            }
            diagnostic
        })
        .collect()
}

fn level(level: Level) -> Snippets<'static> {
    match level {
        Level::Error => Snippets::ERROR,
        Level::Warning => Snippets::WARNING,
        Level::Notice => Snippets::NOTE.with_name("notice"),
    }
}

fn report<'a>(diagnostic: &'a Diagnostic, files: &'a Files) -> Vec<Group<'a>> {
    let mut group = Group::with_title(
        level(diagnostic.level)
            .primary_title(diagnostic.message.as_str())
            .id(diagnostic.code.as_str()),
    );

    // One snippet per file, in the order the files first appear.
    let mut by_file: BTreeMap<FileId, Vec<_>> = BTreeMap::new();
    let mut order = Vec::new();
    for label in &diagnostic.labels {
        let kind = if label.primary {
            AnnotationKind::Primary
        } else {
            AnnotationKind::Context
        };
        let mut annotation = kind.span(label.span.range());
        if !label.message.is_empty() {
            annotation = annotation.label(label.message.as_str());
        }
        if !by_file.contains_key(&label.span.file) {
            order.push(label.span.file);
        }
        by_file.entry(label.span.file).or_default().push(annotation);
    }
    for file in order {
        let source = files.get(file);
        group = group.element(
            Snippet::source(source.text.as_str())
                .path(source.name.as_str())
                .annotations(by_file.remove(&file).unwrap_or_default()),
        );
    }

    for note in &diagnostic.notes {
        group = group.element(Snippets::NOTE.message(note.as_str()));
    }
    for help in diagnostic.help.iter().filter(|help| help.edits.is_empty()) {
        group = group.element(Snippets::HELP.message(help.message.as_str()));
    }

    let mut groups = vec![group];
    for help in diagnostic.help.iter().filter(|help| !help.edits.is_empty()) {
        let title = match help.applicability {
            Applicability::Mechanical => {
                format!("{} (`skate check --write` can apply this)", help.message)
            }
            Applicability::NeedsReview => help.message.clone(),
            Applicability::HasPlaceholders => {
                format!("{} (fill in each `{}`)", help.message, crate::PLACEHOLDER)
            }
        };
        let mut suggestion = Group::with_title(Snippets::HELP.secondary_title(title));
        let mut by_file: BTreeMap<FileId, Vec<Patch>> = BTreeMap::new();
        for edit in &help.edits {
            by_file
                .entry(edit.span.file)
                .or_default()
                .push(Patch::new(edit.span.range(), edit.replacement.as_str()));
        }
        for (file, patches) in by_file {
            let source = files.get(file);
            suggestion = suggestion.element(
                Snippet::source(source.text.as_str())
                    .path(source.name.as_str())
                    .patches(patches),
            );
        }
        groups.push(suggestion);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Applicability, Edit, Span};

    fn unknown(file: FileId, at: usize) -> Diagnostic {
        Diagnostic::error("E0206", "unknown name `Entry`")
            .primary(
                Span {
                    file,
                    start: at,
                    end: at + 5,
                },
                "not declared or imported",
            )
            .note("Every name in a file is declared in it, imported by name, or built in.")
            .help("did you mean `Entri`?")
    }

    /// One renamed type, used three times: one error with three labels.
    /// The witness has a fourth, different error between them, which
    /// stays its own and keeps its place.
    #[test]
    fn the_same_error_at_several_places_is_shown_once() {
        let mut files = Files::new();
        let file = files.add("index.sk8", "Entry\nEntry\nother\nEntry\n");
        let other = Diagnostic::error("E0206", "unknown name `other`").primary(
            Span {
                file,
                start: 12,
                end: 17,
            },
            "not declared or imported",
        );
        let shown = merge_repeats(&[unknown(file, 0), unknown(file, 6), other, unknown(file, 18)]);
        let headlines: Vec<&str> = shown.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            headlines,
            ["unknown name `Entry`, in 3 places", "unknown name `other`"]
        );
        let starts: Vec<usize> = shown[0].labels.iter().map(|l| l.span.start).collect();
        assert_eq!(starts, [0, 6, 18]);
    }

    /// An underline is as wide as what it underlines looks: a Han
    /// character takes two columns, so `名前` gets four marks and the
    /// `=` after it is underlined where it shows, not two columns early.
    /// A letter written with a separate accent takes one.
    #[test]
    fn underlines_follow_display_width() {
        let mut files = Files::new();
        let text = "constant 名前 = cafe\u{301};\n";
        let file = files.add("index.sk8", text);
        let name = text.find('名').unwrap();
        let equals = text.find('=').unwrap();
        let cafe = text.find("cafe").unwrap();
        let at = |start: usize, end: usize| Span { file, start, end };
        let diagnostic = Diagnostic::error("E0206", "unknown name `名前`")
            .primary(at(name, name + "名前".len()), "name")
            .secondary(at(equals, equals + 1), "equals")
            .secondary(at(cafe, cafe + "cafe\u{301}".len()), "accent");
        let rendered = render_human(&[diagnostic], &files, false);
        let marks = rendered
            .lines()
            .find(|line| line.contains('━'))
            .expect("an underline");
        let marks = marks.split_once('│').unwrap().1;
        // `constant ` is nine columns, then four for `名前`, a space,
        // one for `=`, a space, and four for `café`.
        assert_eq!(marks, "          ┯━━━ ┬ ──── accent", "{rendered}");
    }

    /// An emoji written with several characters is underlined as wide as
    /// it shows, two columns, and what follows it on the line is marked
    /// where it shows: a skin tone (the renderer counts four columns) and
    /// U+FE0F after a heart (one). A family joined by U+200D is printed as
    /// its three emoji and marked six wide, and a flag two: both right.
    #[test]
    fn underlines_follow_the_width_an_emoji_shows() {
        let mut files = Files::new();
        let family = "👨\u{200D}👩\u{200D}👧";
        let text = format!("constant 👍🏽 = ❤\u{FE0F} + {family} + 🇫🇷;\n");
        let file = files.add("index.sk8", &text);
        let at = |found: &str| {
            let start = text.find(found).unwrap();
            Span {
                file,
                start,
                end: start + found.len(),
            }
        };
        let diagnostic = Diagnostic::error("E0228", "widths")
            .primary(at("👍🏽"), "")
            .secondary(at("="), "")
            .secondary(at("❤\u{FE0F}"), "")
            .secondary(at(family), "")
            .secondary(at("🇫🇷"), "flag");
        let rendered = render_human(&[diagnostic], &files, false);
        let marks = rendered
            .lines()
            .find(|line| line.contains('━'))
            .expect("an underline");
        let marks = marks
            .split_once(['│', '╴'])
            .unwrap_or_else(|| panic!("{rendered}"))
            .1;
        // `constant ` is nine columns, then two for each emoji, one for
        // `=` and `+`, and a space between each.
        assert_eq!(marks, "         ━━ ─ ──   ──────   ── flag", "{rendered}");
        // The same with colour: the codes stay, the marks move.
        let coloured = render_human(
            &[Diagnostic::error("E0228", "widths").primary(at("👍🏽"), "name")],
            &files,
            true,
        );
        assert!(coloured.contains("━━\u{1b}"), "{coloured:?}");
        assert!(!coloured.contains("━━━"), "{coloured:?}");
    }

    /// A fix's edits belong to its own place, so errors carrying them
    /// stay apart, as do errors whose advice differs.
    #[test]
    fn errors_with_their_own_fixes_stay_apart() {
        let mut files = Files::new();
        let file = files.add("index.sk8", "Entry\nEntry\n");
        let fixed = |at: usize| {
            unknown(file, at).suggest(
                "rename it",
                [Edit::replace(
                    Span {
                        file,
                        start: at,
                        end: at + 5,
                    },
                    "Entri",
                )],
                Applicability::Mechanical,
            )
        };
        assert_eq!(merge_repeats(&[fixed(0), fixed(6)]).len(), 2);
        let advised = unknown(file, 6).help("or declare it");
        assert_eq!(merge_repeats(&[unknown(file, 0), advised]).len(), 2);
    }

    /// Two `break`s outside a loop read alike, but each is its own
    /// mistake: only errors about a missing name are merged.
    #[test]
    fn alike_mistakes_of_other_kinds_stay_apart() {
        let mut files = Files::new();
        let file = files.add("index.sk8", "break;\nbreak;\n");
        let stray = |at: usize| {
            Diagnostic::error("E0519", "`break` can only appear inside a loop").primary(
                Span {
                    file,
                    start: at,
                    end: at + 5,
                },
                "not inside a loop",
            )
        };
        assert_eq!(merge_repeats(&[stray(0), stray(7)]).len(), 2);
    }
}
