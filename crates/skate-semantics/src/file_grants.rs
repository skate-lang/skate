//! Every file the program opens whose path is written as a literal, read
//! against `skate.toml`'s `[files]`: a `Database.configure('sqlite:…')`,
//! refused when the program loads, and a `FileReader.open`,
//! `FileWriter.open` or a `File` function on a path, refused
//! when it runs. Either refusal is certain once the path is in the code,
//! so it's found on the laptop rather than in production.
//!
//! `skate check` runs it. A file must be allowed under every profile,
//! since any of them may run the program (E0719). The fix adds the line,
//! but needs review: a new grant is a decision, so `skate check --write`
//! never makes one.

use std::path::Path;

use crate::destinations::addition;
use crate::{Analysis, FileUse};
use skate_config::Config;
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};

/// What opens a literal path, for what it needs and the words saying so.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opener {
    /// A SQLite database: allowed under `read` too, and opened read-only.
    Database,
    Reader,
    /// `FileWriter.open`, `File.write` or `File.remove`, which need `write`.
    Writer,
    /// `File.list`, which needs a folder entry.
    Lister,
    /// `File.inspect`, which needs a file entry, or a folder entry that
    /// is the folder or holds it, under `read` or `write`.
    Inspector,
}

/// Each literal file path against each profile's `[files]`. `file` is
/// `skate.toml`'s id among the diagnostics' files and `text` its text,
/// where the fix adds the line.
pub fn check(analysis: &Analysis, config: &Config, file: FileId, text: &str) -> Vec<Diagnostic> {
    let databases = analysis.database_urls.iter().filter_map(|database| {
        let path = database.text.strip_prefix("sqlite:")?;
        // In memory needs no entry.
        (path != ":memory:").then_some((database, path, Opener::Database))
    });
    let files = analysis.file_paths.iter().map(|(opened, used)| {
        let opener = match used {
            FileUse::Read => Opener::Reader,
            FileUse::Write => Opener::Writer,
            FileUse::List => Opener::Lister,
            FileUse::Inspect => Opener::Inspector,
        };
        (opened, opened.text.as_str(), opener)
    });
    let mut found = Vec::new();
    for (at, path, opener) in databases.chain(files) {
        // A `..` is the runtime's to refuse, in its own words.
        if path.is_empty() || path.split('/').any(|p| p == "..") {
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
                if opener == Opener::Inspector {
                    return profile.files.allows(&directory, path).is_none()
                        && !profile.files.allows_listing(&directory, path);
                }
                if opener == Opener::Lister {
                    return !profile.files.allows_listing(&directory, path);
                }
                match profile.files.allows(&directory, path) {
                    None => true,
                    Some(writable) => opener == Opener::Writer && !writable,
                }
            })
            .map(|profile| profile.name.as_str())
            .collect();
        if refusing.is_empty() {
            continue;
        }
        let key = if matches!(opener, Opener::Reader | Opener::Lister | Opener::Inspector) {
            "read"
        } else {
            "write"
        };
        let bare = path.strip_prefix("./").unwrap_or(path);
        // A folder's entry ends in `/`, as `[files]` requires.
        let folder = format!("{}/", bare.trim_end_matches('/'));
        let listed = if opener == Opener::Lister {
            folder.as_str()
        } else {
            bare
        };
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
        let span = Span {
            file: at.file,
            start: at.range.start,
            end: at.range.end,
        };
        let refused = match opener {
            Opener::Database => {
                "A database whose file isn't listed is refused when the program loads."
            }
            Opener::Reader | Opener::Writer => {
                "A file that isn't listed is refused when the program opens or removes it, with a `FileError`."
            }
            Opener::Lister => {
                "A folder that isn't listed is refused when the program lists it, with a `FileError`."
            }
            Opener::Inspector => {
                "A path that isn't listed is refused when the program inspects it, with a `FileError`, before anything on the disk is looked at."
            }
        };
        let (headline, label) = if opener == Opener::Lister {
            (
                format!(
                    "`{listed}` isn't a folder in `skate.toml`'s `[files] {key}` for {profiles}"
                ),
                "the program may not list this folder",
            )
        } else {
            (
                format!("`{listed}` isn't in `skate.toml`'s `[files] {key}` for {profiles}"),
                if opener == Opener::Inspector {
                    "the program may not inspect this path"
                } else {
                    "the program may not open this file"
                },
            )
        };
        let diagnostic = Diagnostic::error("E0719", headline)
            .primary(span, label)
        .note(format!("`skate.toml` lists every file the program may open while it runs, so a path built from a request can't reach anything else. {refused}"));
        found.push(match addition(text, "files", key, listed) {
            Some((range, written)) => diagnostic.suggest(
                format!("add `'{listed}'` to `[files] {key}`"),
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
                "add `'{listed}'` to `[files] {key}` in `skate.toml`, or to `[profiles.<name>.files] {key}` for one profile"
            )),
        });
    }
    found
}
