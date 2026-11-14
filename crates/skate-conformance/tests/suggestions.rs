//! Every suggested fix is applied, because a suggestion is only as good
//! as the code it produces.
//!
//! `skate check --write` applies the `Mechanical` suggestions and deliberately
//! leaves the `NeedsReview` ones alone -- they change behaviour or need
//! a decision -- so nothing ever exercised 41 of the 64 suggestions in
//! the codebase: they were rendered to a person and that was all. One of
//! them was rendering `tasks.sort(null(a, b) => a.label.compare(b.label))`,
//! which doesn't parse, and it took someone reading the output to see it.
//!
//! Three things are asserted per suggestion, none of which needs a
//! hand-written expected value, which is why this scales to the whole
//! catalogue:
//!
//! 1. its edits land inside the file they name, on character
//!    boundaries, and don't overlap each other;
//! 2. the result **parses no worse than before** -- not that it parses,
//!    because half of these cases are files the corpus keeps precisely
//!    because they don't: the question is whether the fix *adds* a
//!    parse error;
//! 3. the diagnostic it answers is **gone** -- its code is reported
//!    fewer times than before.
//!
//! A suggestion that spells out a placeholder (`(x: …)`) gets the same
//! three, with the placeholder filled in first: `…` is not a token, so
//! applying one verbatim could never parse, but filling it and *then*
//! parsing asserts the rest of the edit is right -- which is what a
//! reader who fills it in needs. That is what makes
//! `Applicability::HasPlaceholders` fully covered rather than
//! span-checked, and the reason for adding it.
//!
//! Applying a `NeedsReview` fix here is not a claim that `skate check --write`
//! should apply it: the assertion is that the edit is well formed, not
//! that it is safe to apply unasked.
//!
//! A suggestion that can't satisfy (3) honestly is waived in
//! `corpus/features/suggestions-not-applied.txt` with a reason, the way
//! `coverage.rs` waives an uncovered element.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rayon::prelude::*;

use skate_diagnostics::{Applicability, Diagnostic, FileId, Level, PLACEHOLDER};

/// What a placeholder is filled with before the result is parsed.
///
/// A bare identifier is the one thing that parses everywhere a
/// placeholder appears -- a type (`(x: …)`, `Result<integer, …>`), a
/// field value (`{ name: … }`), a match arm's body (`Transfer => …`) --
/// because an unknown name is a *checker* error, and what is asserted
/// here is that the text parses.
const FILLER: &str = "placeholder";
use skate_semantics::{Analysis, Program, Project, analyze};

/// Every project in the corpora, the ones that are turned down
/// included: a rejection is where the suggestions are.
fn projects() -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![skate_conformance::root().join("corpus")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().is_some_and(|name| name == "skate.toml") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// One line per waiver: `<code> -- <reason>`.
fn waived() -> BTreeMap<String, String> {
    let path = skate_conformance::root().join("corpus/features/suggestions-not-applied.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut waived = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((code, reason)) = line.split_once("--") {
            waived.insert(code.trim().to_string(), reason.trim().to_string());
        }
    }
    waived
}

/// The project's own problems, gathered the way `skate check` gathers
/// them: the parser's, the checker's, and
/// the lints when the program is valid enough to lint.
fn problems(program: &Program, analysis: &Analysis, own: &BTreeSet<FileId>) -> Vec<Diagnostic> {
    let mut found: Vec<Diagnostic> = Vec::new();
    let mut parses = true;
    for &id in own {
        let parsed = skate_syntax::parse(&program.files.get(id).text);
        parses &= parsed.errors().is_empty();
        found.extend(parsed.to_diagnostics(id));
    }
    found.extend(analysis.diagnostics.iter().cloned());
    // Lints read a valid program, as `skate check` does.
    if parses && !found.iter().any(|d| d.level == Level::Error) {
        found.extend(skate_lint::lint(program, analysis));
    }
    found.retain(|d| d.level != Level::Notice);
    found
}

/// How many times each code is reported against the project's own files.
fn counts(found: &[Diagnostic], own: &BTreeSet<FileId>) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for diagnostic in found {
        let ours = diagnostic
            .primary_span()
            .is_none_or(|span| own.contains(&span.file));
        if ours {
            *counts.entry(diagnostic.code.clone()).or_default() += 1;
        }
    }
    counts
}

/// `text` with `edits` applied, or why they can't be.
///
/// Rejecting rather than panicking is the point: a span past the end of
/// the file, or inside a character, is a defect in the suggestion, and
/// the report should name it rather than take the test process down.
fn apply(text: &str, edits: &[(usize, usize, String)]) -> Result<String, String> {
    let mut sorted = edits.to_vec();
    sorted.sort_by_key(|edit| (edit.0, edit.1));
    for pair in sorted.windows(2) {
        let ((_, first_end, _), (second_start, _, _)) = (&pair[0], &pair[1]);
        if first_end > second_start {
            return Err(format!(
                "two of its edits overlap: one ends at {first_end}, the next starts at {second_start}"
            ));
        }
    }
    let mut out = text.to_string();
    for (start, end, replacement) in sorted.into_iter().rev() {
        if start > end {
            return Err(format!("the span {start}..{end} runs backwards"));
        }
        if end > out.len() {
            return Err(format!(
                "the span {start}..{end} runs past the end of the file ({} bytes)",
                out.len()
            ));
        }
        if !out.is_char_boundary(start) || !out.is_char_boundary(end) {
            return Err(format!(
                "the span {start}..{end} doesn't fall on character boundaries"
            ));
        }
        out.replace_range(start..end, &replacement);
    }
    Ok(out)
}

/// What one project's suggestions turned up.
#[derive(Default)]
struct Found {
    failures: Vec<String>,
    reached: BTreeSet<String>,
    advisory: BTreeMap<String, usize>,
}

#[test]
fn every_suggested_fix_can_be_applied() {
    let waived = waived();
    let mut failures: Vec<String> = Vec::new();
    // Which codes were reached, so the waiver file can't go stale.
    let mut reached: BTreeSet<String> = BTreeSet::new();
    // Codes whose suggestion spells out a hole, counted so the number is
    // visible rather than silently excused.
    let mut advisory: BTreeMap<String, usize> = BTreeMap::new();

    // Each project is checked, fixed and checked again on its own core,
    // then the findings are gathered in order, so they read the same
    // from run to run.
    let per_project: Vec<Found> = projects()
        .into_par_iter()
        .map(|config| {
            let mut found = Found::default();
            let Found {
                failures,
                reached,
                advisory,
            } = &mut found;
            let Ok(project) = Project::from_config(&config) else {
                return found;
            };
            let Ok(program) = Program::load(&project) else {
                return found;
            };
            let analysis = analyze(&program);
            let own: BTreeSet<FileId> = program
                .infos
                .iter()
                .filter(|info| !info.is_std)
                .map(|info| info.id)
                .collect();
            let paths: BTreeMap<FileId, PathBuf> = own
                .iter()
                .map(|&id| (id, project.root.join(&program.files.get(id).name)))
                .collect();
            // What each file's parse errors are to begin with. An error
            // corpus is full of files that don't parse on purpose, so only
            // an error the fix *adds* is the fix's fault.
            let baseline: BTreeMap<FileId, usize> = own
                .iter()
                .map(|&id| {
                    (
                        id,
                        skate_syntax::parse(&program.files.get(id).text)
                            .errors()
                            .len(),
                    )
                })
                .collect();
            let before = problems(&program, &analysis, &own);
            let counted = counts(&before, &own);
            let where_ = config
                .strip_prefix(skate_conformance::root())
                .unwrap_or(&config)
                .display()
                .to_string();

            for diagnostic in &before {
                for help in diagnostic.help.iter().filter(|help| !help.edits.is_empty()) {
                    let code = &diagnostic.code;
                    // A suggestion against the standard library can't be
                    // applied: nobody edits std to fix their own program.
                    if help.edits.iter().any(|edit| !own.contains(&edit.span.file)) {
                        continue;
                    }
                    reached.insert(code.clone());
                    if help.applicability == Applicability::HasPlaceholders {
                        *advisory.entry(code.clone()).or_insert(0usize) += 1;
                    }
                    let at = diagnostic
                        .primary_span()
                        .map(|span| format!("{}+{}", program.files.get(span.file).name, span.start))
                        .unwrap_or_else(|| "nowhere".to_string());
                    let what = format!("{code} ({}) in {where_} at {at}", help.message);

                    // Group the edits by the file each one names: one
                    // suggestion may touch more than one.
                    let mut by_file: BTreeMap<FileId, Vec<(usize, usize, String)>> =
                        BTreeMap::new();
                    for edit in &help.edits {
                        by_file.entry(edit.span.file).or_default().push((
                            edit.span.start,
                            edit.span.end,
                            edit.replacement.replace(PLACEHOLDER, FILLER),
                        ));
                    }

                    let mut overlays = std::collections::HashMap::new();
                    let mut broke = false;
                    for (id, edits) in &by_file {
                        let text = &program.files.get(*id).text;
                        match apply(text, edits) {
                            Err(why) => {
                                failures.push(format!("{what}\n    can't be applied: {why}"));
                                broke = true;
                            }
                            Ok(fixed) => {
                                let parsed = skate_syntax::parse(&fixed);
                                let errors = parsed.errors();
                                let was = baseline[id];
                                if errors.len() > was {
                                    // The added error is the last one: the
                                    // earlier ones were already there.
                                    let first = &errors[was.min(errors.len() - 1)];
                                    let line = fixed[..first.range.start.min(fixed.len())]
                                        .lines()
                                        .count()
                                        .max(1);
                                    let text = fixed.lines().nth(line - 1).unwrap_or("").trim();
                                    failures.push(format!(
                                        "{what}\n    applying it adds a parse error \
                                     ({was} before, {} after): {} [{}] at line {line}: {text}",
                                        errors.len(),
                                        first.message,
                                        first.code
                                    ));
                                    broke = true;
                                }
                                let path = paths[id]
                                    .canonicalize()
                                    .unwrap_or_else(|_| paths[id].clone());
                                overlays.insert(path, fixed);
                            }
                        }
                    }
                    if broke || waived.contains_key(code) {
                        continue;
                    }

                    // The diagnostic it answers should be gone.
                    let Ok(fixed_program) = Program::load_with_overlays(&project, &overlays) else {
                        failures.push(format!("{what}\n    the project no longer loads"));
                        continue;
                    };
                    let fixed_analysis = analyze(&fixed_program);
                    let fixed_own: BTreeSet<FileId> = fixed_program
                        .infos
                        .iter()
                        .filter(|info| !info.is_std)
                        .map(|info| info.id)
                        .collect();
                    let after = counts(
                        &problems(&fixed_program, &fixed_analysis, &fixed_own),
                        &fixed_own,
                    );
                    let was = counted.get(code).copied().unwrap_or(0);
                    let now = after.get(code).copied().unwrap_or(0);
                    if now >= was {
                        failures.push(format!(
                            "{what}\n    applying it leaves {code} reported {now} time(s), \
                         against {was} before -- the fix doesn't answer its own diagnostic"
                        ));
                    }
                }
            }
            found
        })
        .collect();
    for found in per_project {
        failures.extend(found.failures);
        reached.extend(found.reached);
        for (code, n) in found.advisory {
            *advisory.entry(code).or_insert(0) += n;
        }
    }

    let stale: Vec<&String> = waived
        .keys()
        .filter(|code| !reached.contains(*code))
        .collect();
    assert!(
        stale.is_empty(),
        "corpus/features/suggestions-not-applied.txt waives {stale:?}, which no case reaches \
         any more. Delete the line: a waiver for nothing hides the next real one."
    );
    if !advisory.is_empty() {
        let shown: Vec<String> = advisory
            .iter()
            .map(|(code, n)| format!("{code} x{n}"))
            .collect();
        println!(
            "{} suggestion(s) across {} code(s) spell out a placeholder ({PLACEHOLDER}), \
             checked with `{FILLER}` filled in: {}",
            advisory.values().sum::<usize>(),
            advisory.len(),
            shown.join(", ")
        );
    }
    assert!(
        failures.is_empty(),
        "{} suggested fix(es) can't be applied as offered.\n\n{}\n\n\
         A suggestion is part of the diagnostic: if applying it doesn't give working code, \
         it's wrong. Fix the suggestion, or waive the code in \
         corpus/features/suggestions-not-applied.txt with a reason.",
        failures.len(),
        failures.join("\n")
    );
}
