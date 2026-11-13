//! Every `Database.configure('sqlite:…')` whose file is written as a
//! literal, read against `skate.toml`'s `[files]`: a database the list
//! doesn't allow is refused when the program loads, so it's found on the
//! laptop rather than when production boots.
//!
//! `skate check` runs it. A file must be allowed under every profile,
//! since any of them may run the program (E0719). The fix adds the line,
//! but needs review: a new grant is a decision, so `skate check --write`
//! never makes one.

use std::path::Path;

use crate::Analysis;
use crate::destinations::addition;
use skate_config::Config;
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};

/// Each literal database file against each profile's `[files]`. `file`
/// is `skate.toml`'s id among the diagnostics' files and `text` its text,
/// where the fix adds the line.
pub fn check(analysis: &Analysis, config: &Config, file: FileId, text: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for database in &analysis.database_urls {
        let Some(path) = database.text.strip_prefix("sqlite:") else {
            continue;
        };
        // In memory needs no entry; a `..` is the runtime's to refuse.
        if path.is_empty() || path == ":memory:" || path.split('/').any(|p| p == "..") {
            continue;
        }
        // Relative entries and a relative path start at the same working
        // directory, whichever it is, so any folder stands in for it.
        let base = Path::new("/working-directory");
        let refusing: Vec<&str> = config
            .profiles
            .iter()
            .filter(|profile| {
                let directory = profile.working_directory(base);
                profile.files.allows(&directory, path).is_none()
            })
            .map(|profile| profile.name.as_str())
            .collect();
        if refusing.is_empty() {
            continue;
        }
        let listed = path.strip_prefix("./").unwrap_or(path);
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
        let at = Span {
            file: database.file,
            start: database.range.start,
            end: database.range.end,
        };
        let diagnostic = Diagnostic::error(
            "E0719",
            format!("`{listed}` isn't in `skate.toml`'s `[files] write` for {profiles}"),
        )
        .primary(at, "the program may not open this file")
        .note("`skate.toml` lists every file the program may open while it runs, so a path built from a request can't reach anything else. A database whose file isn't listed is refused when the program loads.");
        found.push(match addition(text, "files", "write", listed) {
            Some((range, written)) => diagnostic.suggest(
                format!("add `'{listed}'` to `[files] write`"),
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
                "add `'{listed}'` to `[files] write` in `skate.toml`, or to `[profiles.<name>.files] write` for one profile"
            )),
        });
    }
    found
}
