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
    for diagnostic in diagnostics {
        out.push_str(&renderer.render(&report(diagnostic, files)));
        out.push_str("\n\n");
    }
    out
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
