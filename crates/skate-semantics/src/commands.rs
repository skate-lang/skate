//! Every `Command.configure('…')` whose program is written as a literal,
//! read against `skate.toml`'s `[commands] run`: one the list doesn't
//! hold is refused when the program loads, so it's found on the laptop
//! rather than when production starts (E0769).
//!
//! `skate check` runs it. A program must be listed under every profile,
//! since any of them may run the program; a script's own list counts,
//! since the code may be the script's. The fix adds the line, but needs
//! review: a new grant is a decision, so `skate check --write` never
//! makes one.

use crate::Analysis;
use crate::destinations::addition;
use skate_config::Config;
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};

/// What every message about a program says: the grant is of which
/// program, never of what it does.
pub const OUTSIDE: &str = "A program, once started, is outside every check Skate makes: it reads any file its user can and connects anywhere. The list governs which program runs, never what it does.";

/// Each literal program against each profile's list, and each entry
/// that's a shell. `file` is `skate.toml`'s id among the diagnostics'
/// files and `text` its text, where the fix adds the line.
pub fn check(analysis: &Analysis, config: &Config, file: FileId, text: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for configured in &analysis.command_programs {
        let program = configured.text.as_str();
        let at = Span {
            file: configured.file,
            start: configured.range.start,
            end: configured.range.end,
        };
        if let Some((problem, help)) = skate_config::command_entry_problem(program) {
            found.push(
                Diagnostic::error(
                    "E0769",
                    format!("`{program}` can't be run: {}", problem_reason(&problem)),
                )
                .primary(at, "no `[commands] run` entry can be this")
                .note("`Command.configure` is given a program exactly as `skate.toml`'s `[commands] run` lists it.")
                .help(help),
            );
            continue;
        }
        let by_script = config
            .scripts
            .iter()
            .any(|script| script.commands.iter().any(|e| e.program == program));
        let refusing: Vec<&str> = config
            .profiles
            .iter()
            .filter(|profile| !profile.commands.lists(program) && !by_script)
            .map(|profile| profile.name.as_str())
            .collect();
        if refusing.is_empty() {
            continue;
        }
        let profiles = match refusing.as_slice() {
            [one] => format!("the `{one}` profile"),
            many if many.len() == config.profiles.len() => "any profile".to_string(),
            many => format!(
                "the {} profiles",
                many.iter()
                    .map(|p| format!("`{p}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        let diagnostic = Diagnostic::error(
            "E0769",
            format!("`{program}` isn't in `skate.toml`'s `[commands] run` for {profiles}"),
        )
        .primary(at, "the program may not run this")
        .note("`skate.toml` lists every program the project may run, and a `Command` for one that isn't listed is refused when the program loads.")
        .note(OUTSIDE);
        found.push(match addition(text, "commands", "run", program) {
            Some((range, written)) => diagnostic.suggest(
                format!("add `'{program}'` to `[commands] run`, if this project should run it"),
                [Edit::replace(
                    Span {
                        file,
                        start: range.start,
                        end: range.end,
                    },
                    written,
                )],
                Applicability::NeedsReview,
            ),
            None => diagnostic.help(format!(
                "add `'{program}'` to `[commands] run` in `skate.toml`, or to `[profiles.<name>.commands] run` for one profile"
            )),
        });
    }
    found
}

/// The reason in an entry's problem, after its `…: `.
fn problem_reason(problem: &str) -> &str {
    problem
        .split_once("entry: ")
        .map_or(problem, |(_, reason)| reason)
}
