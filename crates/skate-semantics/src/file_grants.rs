//! Every file the program opens whose path is written as a literal, read
//! against `skate.toml`'s `[files]`: a `Database.configure('sqlite:…')`,
//! refused when the program loads, and a `FileReader.open`,
//! `FileWriter.open` or a `File` function on a path, refused when it
//! runs. Either refusal is certain once the path is in the code, so it's
//! found on the laptop rather than in production.
//!
//! `skate check` runs it. A file must be allowed under every profile,
//! since any of them may run the program (E0719). The fix adds the line,
//! but needs review: a new grant is a decision, so `skate check --write`
//! never makes one.

use std::path::Path;

use crate::destinations::addition;
use crate::{Analysis, FileUse};
use skate_config::{Config, FileGrants};
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};

/// What opens a literal path, for what it needs and the words saying so.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opener {
    /// A SQLite database: allowed under `read` too, and opened read-only.
    Database,
    /// A `@skate.io` function, by what it does with the path.
    File(FileUse),
}

impl Opener {
    /// Whether `grants` allow this, for a program whose relative paths
    /// start at `directory`.
    fn allowed(self, grants: &FileGrants, directory: &Path, path: &str) -> bool {
        match self {
            Opener::Database | Opener::File(FileUse::Read) => {
                grants.allows(directory, path).is_some()
            }
            Opener::File(FileUse::Write | FileUse::Remove) => {
                grants.allows(directory, path) == Some(true)
            }
            Opener::File(FileUse::List) => grants.allows_listing(directory, path),
            Opener::File(FileUse::Inspect) => {
                grants.allows(directory, path).is_some() || grants.allows_listing(directory, path)
            }
            Opener::File(FileUse::CreateFolder) => grants.allows_creating_folder(directory, path),
        }
    }

    /// The list its line goes in.
    fn key(self) -> &'static str {
        match self {
            Opener::File(FileUse::Read | FileUse::List | FileUse::Inspect) => "read",
            Opener::Database
            | Opener::File(FileUse::Write | FileUse::Remove | FileUse::CreateFolder) => "write",
        }
    }

    /// Whether its entry is a folder's, ending in `/`.
    fn wants_folder(self) -> bool {
        matches!(self, Opener::File(FileUse::List | FileUse::CreateFolder))
    }

    /// What the label under the path says the program may not do.
    fn label(self) -> &'static str {
        match self {
            Opener::File(FileUse::List) => "the program may not list this folder",
            Opener::File(FileUse::Inspect) => "the program may not inspect this path",
            Opener::File(FileUse::CreateFolder) => "the program may not create this folder",
            Opener::File(FileUse::Remove) => "the program may not remove this",
            Opener::Database | Opener::File(FileUse::Read | FileUse::Write) => {
                "the program may not open this file"
            }
        }
    }

    /// When and how the refusal comes if the program runs anyway.
    fn refused(self) -> &'static str {
        match self {
            Opener::Database => {
                "A database whose file isn't listed is refused when the program loads."
            }
            Opener::File(FileUse::Read | FileUse::Write | FileUse::Remove) => {
                "A file that isn't listed is refused when the program opens, writes, or removes it, with a `FileError`."
            }
            Opener::File(FileUse::List) => {
                "A folder that isn't listed is refused when the program lists it, with a `FileError`."
            }
            Opener::File(FileUse::Inspect) => {
                "A path that isn't listed is refused when the program inspects it, with a `FileError`, before anything on the disk is looked at."
            }
            Opener::File(FileUse::CreateFolder) => {
                "A folder that isn't in a folder listed under `write` is refused when the program creates it, with a `FileError`."
            }
        }
    }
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
    let files = analysis
        .file_paths
        .iter()
        .map(|(opened, used)| (opened, opened.text.as_str(), Opener::File(*used)));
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
                !opener.allowed(&profile.files, &profile.working_directory(base), path)
            })
            .map(|profile| profile.name.as_str())
            .collect();
        if refusing.is_empty() {
            continue;
        }
        let span = Span {
            file: at.file,
            start: at.range.start,
            end: at.range.end,
        };
        let names_folder = config.profiles.iter().any(|profile| {
            profile
                .files
                .names_folder(&profile.working_directory(base), path)
        });
        if opener == Opener::File(FileUse::Remove) && names_folder {
            found.push(removes_listed_folder(span, path));
            continue;
        }
        let key = opener.key();
        let bare = path.strip_prefix("./").unwrap_or(path);
        // A folder's entry ends in `/`, as `[files]` requires.
        let folder = format!("{}/", bare.trim_end_matches('/'));
        let listed = if opener.wants_folder() {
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
        let headline = if opener.wants_folder() {
            format!("`{listed}` isn't a folder in `skate.toml`'s `[files] {key}` for {profiles}")
        } else {
            format!("`{listed}` isn't in `skate.toml`'s `[files] {key}` for {profiles}")
        };
        let mut diagnostic = Diagnostic::error("E0719", headline)
            .primary(span, opener.label())
            .note(format!(
                "`skate.toml` lists every file the program may open while it runs, so a path built from a request can't reach anything else. {}",
                opener.refused()
            ));
        let hiding = config.profiles.iter().find_map(|profile| {
            profile
                .files
                .find_hiding(&profile.working_directory(base), path)
        });
        if let Some((entry, part)) = hiding {
            diagnostic = diagnostic.note(format!(
                "`'{entry}'` doesn't reach `{part}`. A folder in `[files]` leaves out every name in it that starts with `.`, since names such as `.env` and `.git` are often deployed by accident. List such a name on its own."
            ));
        }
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

/// A `File.remove` of the folder a `[files]` entry names, which no line
/// would allow: the deployment made it, and the program may change only
/// what's in it.
fn removes_listed_folder(span: Span, path: &str) -> Diagnostic {
    let folder = path.trim_end_matches('/');
    Diagnostic::error(
        "E0719",
        format!("the program may never remove `{folder}`, a folder that `skate.toml`'s `[files]` lists"),
    )
    .primary(span, "the program may not remove this folder")
    .note("A folder that `[files]` lists belongs to the deployment. The program may change what's in it, but the folder itself stays, so the next run finds it there.")
    .help(format!(
        "to empty it, remove what's in it: `for (constant name in try File.list('{folder}')) {{ try File.remove(`{folder}/{{name}}`, recursive = true); }}`"
    ))
}
