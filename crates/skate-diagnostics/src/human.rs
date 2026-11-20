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
        out.push_str(&renderer.render(&report(&diagnostic, files)));
        out.push_str("\n\n");
    }
    out
}

/// One mistake reported at each place it shows: the same error at
/// several places, with the same explanation and advice (`unknown name
/// `Entry`` at each use of a renamed type), read as one, with a label
/// at each place. Only for the human form: the JSON keeps one
/// diagnostic per place, which is what an editor marks.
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
