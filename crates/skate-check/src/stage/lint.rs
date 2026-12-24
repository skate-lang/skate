//! Lint: is this good Skate? Warnings about valid code that is probably
//! wrong, and notices (from `skate-lint`). Needs validate's analysis of a
//! program with no errors.

use skate_diagnostics::Diagnostic;

use super::validate::Validated;

pub enum Linted {
    Ran(Vec<Diagnostic>),
    /// Why lints couldn't run.
    NotRun(&'static str),
}

pub fn run(validated: &Validated) -> Linted {
    let Some((program, analysis)) = &validated.program else {
        return Linted::NotRun("lints need a project, and there's no skate.toml");
    };
    if !validated.valid {
        return Linted::NotRun("lints need a program with no errors");
    }
    // A message file's warnings are reported with the files that
    // read it.
    let message_files: Vec<skate_diagnostics::FileId> = validated
        .ids
        .values()
        .flat_map(|id| program.message_files_read_by(*id))
        .collect();
    let wanted = |d: &Diagnostic| {
        d.primary_span().is_some_and(|span| {
            validated.ids.values().any(|id| *id == span.file) || message_files.contains(&span.file)
        })
    };
    Linted::Ran(
        skate_lint::lint(program, analysis)
            .into_iter()
            .filter(wanted)
            .collect(),
    )
}
