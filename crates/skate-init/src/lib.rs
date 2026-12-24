//! `skate init`: starts a project, a web app or a library, in a
//! directory it creates when it isn't there.
//!
//! The starters are real projects in `starters/`, embedded here as they
//! are, so `tools/release.sh` moves their `skate = 'X.Y'` with every
//! other `skate.toml` in the repository and the release's own test run
//! proves them on the new version. Two things are filled in: the
//! directory's name, as the README's title, and a library's name, which
//! the library starter spells `@scope.name`.
//!
//! [`plan`] makes every check before anything is written, so a refusal
//! leaves nothing behind; [`write`] then writes, and removes what it
//! created if a write fails. Neither ever replaces a file or runs
//! another program.

use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use skate_diagnostics::Diagnostic;

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A web app: an HTML page, a JSON endpoint and a stylesheet.
    Web,
    /// A library other projects add, named `@scope.name` as typed: not
    /// yet checked, which [`plan`] does first.
    Library(String),
}

impl Kind {
    /// The word `--kind` takes, and the JSON's `kind`.
    pub fn word(&self) -> &'static str {
        match self {
            Kind::Web => "web",
            Kind::Library(_) => "library",
        }
    }

    /// The library's name, if it is one.
    pub fn name(&self) -> Option<&str> {
        match self {
            Kind::Web => None,
            Kind::Library(name) => Some(name),
        }
    }

    /// What it is, for a sentence: `a web app`, `the library @acme.billing`.
    pub fn describe(&self) -> String {
        match self {
            Kind::Web => "a web app".to_string(),
            Kind::Library(name) => format!("the library {name}"),
        }
    }

    fn starter(&self) -> &'static [(&'static str, &'static str)] {
        match self {
            Kind::Web => &WEB,
            Kind::Library(_) => &LIBRARY,
        }
    }
}

/// The web app starter, in the order the output lists it.
const WEB: [(&str, &str); 6] = [
    ("skate.toml", include_str!("../starters/web/skate.toml")),
    ("README.md", include_str!("../starters/web/README.md")),
    (".gitignore", include_str!("../starters/web/.gitignore")),
    (
        "src/index.sk8",
        include_str!("../starters/web/src/index.sk8"),
    ),
    (
        "src/index.test.sk8",
        include_str!("../starters/web/src/index.test.sk8"),
    ),
    (
        "assets/site.css",
        include_str!("../starters/web/assets/site.css"),
    ),
];

/// The library starter.
const LIBRARY: [(&str, &str); 5] = [
    ("skate.toml", include_str!("../starters/library/skate.toml")),
    ("README.md", include_str!("../starters/library/README.md")),
    (".gitignore", include_str!("../starters/library/.gitignore")),
    (
        "src/index.sk8",
        include_str!("../starters/library/src/index.sk8"),
    ),
    (
        "src/index.test.sk8",
        include_str!("../starters/library/src/index.test.sk8"),
    ),
];

/// The library starter's name for itself, replaced by the one given.
/// A valid name, so the starter is a project `skate check` passes as it
/// stands in the repository.
pub const NAME_PLACEHOLDER: &str = "@scope.name";

/// The README's title, replaced by the directory's name.
pub const DIRECTORY_PLACEHOLDER: &str = "{directory}";

/// Files a project often has already, from a repository cloned with
/// them: left as they are, and reported, rather than refused.
const KEPT: [&str; 2] = ["README.md", ".gitignore"];

/// One file to write: its path in the project (`/` between the parts)
/// and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: &'static str,
    pub text: String,
}

/// A file that was there already and is left as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub path: &'static str,
    /// For `.gitignore`: the starter's lines it doesn't have, to add by
    /// hand. Empty for anything else.
    pub missing: Vec<String>,
}

/// What `skate init` was asked.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The directory, as typed.
    pub directory: &'a Path,
    pub kind: &'a Kind,
    /// Where a relative `directory` starts.
    pub cwd: &'a Path,
}

/// What [`write`] will do: checked, and nothing written yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The project's directory, absolute.
    pub directory: PathBuf,
    pub files: Vec<File>,
    pub left: Vec<Left>,
    /// When the directory is inside another project's source folder,
    /// what to tell the reader: the new project is separate from it, and
    /// how to use the new one there. Lines, without the `note: `.
    pub separate: Option<String>,
}

/// The starter's files for a project in a directory called
/// `directory_name`, with both names filled in.
pub fn files(kind: &Kind, directory_name: &str) -> Vec<File> {
    kind.starter()
        .iter()
        .map(|(path, text)| {
            let mut text = text.replacen(DIRECTORY_PLACEHOLDER, directory_name, 1);
            if let Some(name) = kind.name() {
                text = text.replace(NAME_PLACEHOLDER, name);
            }
            File { path, text }
        })
        .collect()
}

/// Checks the request against what's on disk, reading and never
/// writing: the files to write, or the one diagnostic refusing them.
pub fn plan(request: Request) -> Result<Plan, Box<Diagnostic>> {
    let said = Said::new(request);
    if let Kind::Library(name) = request.kind {
        check_name(name, &said)?;
    }
    let target = absolute(request.cwd, request.directory);

    // The nearest part of the path that exists: it has to be a
    // directory, since everything below it is to be created.
    let mut existing = target.as_path();
    while std::fs::symlink_metadata(existing).is_err() {
        existing = existing.parent().unwrap_or(Path::new("/"));
    }
    if !existing.is_dir() {
        return Err(Box::new(said.not_a_directory(existing, existing == target)));
    }
    // Followed through any symbolic links, so a parent project is found
    // wherever the path really leads.
    let real = std::fs::canonicalize(existing)
        .unwrap_or_else(|_| existing.to_path_buf())
        .join(target.strip_prefix(existing).unwrap_or(Path::new("")));

    if real.join(skate_config::FILE_NAME).exists() {
        return Err(Box::new(said.already_a_project()));
    }
    // Another project's source folder itself can't be a project too:
    // the two would both claim its files, and the outer one would have
    // none of its own left.
    if let Some(outer) = source_folder_of(&real) {
        return Err(Box::new(said.a_source_folder(&outer)));
    }
    // Inside another project's source folder, the new project is that
    // project's no longer: a folder holding a `skate.toml` of its own is
    // left out of it. A `skate.toml` that can't be read says nothing.
    let separate = skate_config::find_claiming_config(&real)
        .ok()
        .flatten()
        .and_then(|config| said.separate(&real, &config));

    let directory_name = real
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_string());
    let mut files = files(request.kind, &directory_name);
    let mut left = Vec::new();
    let mut taken = Vec::new();
    files.retain(|file| {
        let at = real.join(file.path);
        if KEPT.contains(&file.path) && std::fs::symlink_metadata(&at).is_ok() {
            let had = std::fs::read_to_string(&at).unwrap_or_default();
            let missing = if file.path == ".gitignore" {
                file.text
                    .lines()
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .filter(|line| !had.lines().any(|kept| kept.trim() == *line))
                    .map(str::to_string)
                    .collect()
            } else {
                Vec::new()
            };
            left.push(Left {
                path: file.path,
                missing,
            });
            return false;
        }
        // The file itself (a link to nowhere counts), or a folder on its
        // way that isn't one.
        let mut on_the_way = String::new();
        for part in file.path.split('/') {
            if !on_the_way.is_empty() {
                on_the_way.push('/');
            }
            on_the_way.push_str(part);
            let is_last = on_the_way.len() == file.path.len();
            let metadata = if is_last {
                std::fs::symlink_metadata(real.join(&on_the_way))
            } else {
                std::fs::metadata(real.join(&on_the_way))
            };
            match metadata {
                Ok(metadata) if is_last || !metadata.is_dir() => {
                    if !taken.contains(&on_the_way) {
                        taken.push(on_the_way.clone());
                    }
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        true
    });
    if !taken.is_empty() {
        return Err(Box::new(said.files_exist(&taken, &files)));
    }
    Ok(Plan {
        directory: real,
        files,
        left,
        separate,
    })
}

/// Why writing stopped.
#[derive(Debug)]
pub struct WriteError {
    /// The file or folder that couldn't be written, relative to the
    /// project's directory (empty for the directory itself).
    pub path: PathBuf,
    pub error: std::io::Error,
    /// Whether what this run had written was all removed again.
    pub undone: bool,
}

/// Writes the plan: the directory and its missing parents, then each
/// file, never replacing one. If a write fails, what this run created is
/// removed again, and the error says whether that worked.
pub fn write(plan: &Plan) -> Result<(), WriteError> {
    let mut created: Vec<PathBuf> = Vec::new();
    let mut written: Vec<PathBuf> = Vec::new();
    let result = write_all(plan, &mut created, &mut written);
    let Err((path, error)) = result else {
        return Ok(());
    };
    let mut undone = true;
    for file in written.iter().rev() {
        undone &= std::fs::remove_file(file).is_ok();
    }
    for dir in created.iter().rev() {
        undone &= std::fs::remove_dir(dir).is_ok();
    }
    Err(WriteError {
        path: path
            .strip_prefix(&plan.directory)
            .map(Path::to_path_buf)
            .unwrap_or(path),
        error,
        undone,
    })
}

fn write_all(
    plan: &Plan,
    created: &mut Vec<PathBuf>,
    written: &mut Vec<PathBuf>,
) -> Result<(), (PathBuf, std::io::Error)> {
    let create = |dir: &Path, created: &mut Vec<PathBuf>| {
        let missing: Vec<&Path> = dir.ancestors().take_while(|d| !d.exists()).collect();
        for dir in missing.into_iter().rev() {
            std::fs::create_dir(dir).map_err(|error| (dir.to_path_buf(), error))?;
            created.push(dir.to_path_buf());
        }
        Ok(())
    };
    create(&plan.directory, created)?;
    for file in &plan.files {
        let at = plan.directory.join(file.path);
        if let Some(parent) = at.parent() {
            create(parent, created)?;
        }
        let mut handle = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&at)
            .map_err(|error| (at.clone(), error))?;
        written.push(at.clone());
        handle
            .write_all(file.text.as_bytes())
            .map_err(|error| (at.clone(), error))?;
    }
    Ok(())
}

/// The folder of a project above `folder` whose `source` folder is
/// `folder` itself, if any. A `skate.toml` that can't be read says
/// nothing; one with mistakes still says where its `source` is.
fn source_folder_of(folder: &Path) -> Option<PathBuf> {
    folder.ancestors().skip(1).find_map(|outer| {
        let config = outer.join(skate_config::FILE_NAME);
        if !config.is_file() {
            return None;
        }
        let source = outer.join(skate_config::read(&config).ok()?.config.project.source);
        let source = std::fs::canonicalize(&source).unwrap_or(source);
        (source == folder).then(|| outer.to_path_buf())
    })
}

/// `cwd` joined with `path`, with `.` and `..` worked out from the
/// text, so the path names the same place before anything exists.
fn absolute(cwd: &Path, path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in cwd.join(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// A command-line word for `text`, quoted when the shell would split or
/// expand it.
pub fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/@%+=:,-".contains(c));
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The request in the words the user typed, for messages: the
/// directory as given, and the command that would run it again.
struct Said<'a> {
    request: Request<'a>,
    /// The directory as typed, without a trailing `/`.
    directory: String,
}

impl<'a> Said<'a> {
    fn new(request: Request<'a>) -> Self {
        let typed = request.directory.to_string_lossy();
        let directory = match typed.trim_end_matches('/') {
            "" if typed.starts_with('/') => "/".to_string(),
            "" => ".".to_string(),
            trimmed => trimmed.to_string(),
        };
        Said { request, directory }
    }

    fn is_here(&self) -> bool {
        self.directory == "."
    }

    /// The directory, for a sentence: `` `guestbook` `` or "this directory".
    fn the_directory(&self) -> String {
        if self.is_here() {
            "this directory".to_string()
        } else {
            format!("`{}`", self.directory)
        }
    }

    /// A path inside the directory, as the user would type it.
    fn inside(&self, path: &str) -> String {
        if self.is_here() {
            path.to_string()
        } else {
            format!("{}/{path}", self.directory)
        }
    }

    /// `skate init <directory>` with the flags this run was given.
    fn command(&self, directory: &str) -> String {
        command(directory, self.request.kind)
    }

    /// Another directory, beside this one: `guestbook-2`.
    fn another(&self) -> String {
        if self.is_here() {
            let name = self
                .request
                .cwd
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".to_string());
            format!("../{name}-2")
        } else {
            format!("{}-2", self.directory)
        }
    }

    fn already_a_project(&self) -> Diagnostic {
        let toml = self.inside(skate_config::FILE_NAME);
        let check = if self.is_here() {
            "skate check".to_string()
        } else {
            format!("skate check {}", shell_word(&self.directory))
        };
        let subject = if self.is_here() {
            "This directory".to_string()
        } else {
            self.the_directory()
        };
        Diagnostic::error("E0730", format!("{subject} is already a Skate project"))
            .note(format!(
                "`{toml}` exists, and `skate init` never changes a file that's there."
            ))
            .help(format!(
                "check the project that's there with `{check}`, or start the new one in a directory of its own: `{}`",
                self.command(&self.another())
            ))
    }

    fn files_exist(&self, taken: &[String], files: &[File]) -> Diagnostic {
        let shown: Vec<String> = taken
            .iter()
            .map(|path| format!("`{}`", self.inside(path)))
            .collect();
        let (subject, verb) = match shown.as_slice() {
            [one] => (one.clone(), "already exists"),
            _ => (list(&shown), "already exist"),
        };
        let writes: Vec<String> = files.iter().map(|f| format!("`{}`", f.path)).collect();
        let them = if shown.len() == 1 {
            shown[0].clone()
        } else {
            "them".to_string()
        };
        Diagnostic::error("E0731", format!("{subject} {verb}"))
            .note(format!(
                "`skate init` would write {} there, and never replaces a file.",
                list(&writes)
            ))
            .help(format!(
                "move or rename {them}, then run `{}` again",
                self.command(&self.directory)
            ))
    }

    /// `path`, which exists, as a path from the current directory.
    fn shown_from_cwd(&self, path: &Path) -> String {
        let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        relative(&real(self.request.cwd), &real(path))
    }

    /// The project in `outer`, for a sentence: "the project in this
    /// directory", "the project in `..`".
    fn the_project_in(&self, outer: &Path) -> String {
        match self.shown_from_cwd(outer).as_str() {
            "." => "the project in this directory".to_string(),
            shown => format!("the project in `{shown}`"),
        }
    }

    /// The directory is the source folder of the project in `outer`.
    fn a_source_folder(&self, outer: &Path) -> Diagnostic {
        // A folder inside it named for what's started there: a library's
        // name (checked already), or `app`.
        let inner = match self.request.kind {
            Kind::Library(name) => name.split_once('.').map_or(name.as_str(), |(_, n)| n),
            Kind::Web => "app",
        };
        let subject = if self.is_here() {
            "This directory".to_string()
        } else {
            self.the_directory()
        };
        Diagnostic::error(
            "E0777",
            format!(
                "{subject} is the source folder of {}",
                self.the_project_in(outer)
            ),
        )
        .note("A project's source folder holds that project's `.sk8` files, so it can't be another project's folder too: both would claim every file in it.")
        .help(format!(
            "start the new project in a folder inside it, `{}`, or beside it, `{}`",
            self.command(&self.inside(inner)),
            self.command(&self.another())
        ))
    }

    /// The note for a project started inside the source folder of the
    /// one whose `skate.toml` is `config`: that one leaves it out, and a
    /// library is used there as a path dependency. (The source folder
    /// itself is refused before this.)
    fn separate(&self, target: &Path, config: &Path) -> Option<String> {
        let outer = config.parent().unwrap_or(Path::new("/"));
        let outer_shown = self.shown_from_cwd(outer);
        let project = if outer_shown == "." {
            "this directory".to_string()
        } else {
            outer_shown.clone()
        };
        let mut note = format!(
            "{} is a separate project: the project in {project} doesn't include its files",
            self.directory
        );
        if let Kind::Library(name) = self.request.kind {
            let toml = if outer_shown == "." {
                skate_config::FILE_NAME.to_string()
            } else {
                format!("{outer_shown}/{}", skate_config::FILE_NAME)
            };
            note.push_str(&format!(
                "\n  to use the library in that project, add it under `[dependencies]` in {toml} as a path dependency, which reads it from its folder:\n    '{name}' = {{ path = {} }}",
                toml_string(&relative(outer, target))
            ));
        }
        Some(note)
    }

    /// `file` is in the way: the directory named, or a folder on the way
    /// to it.
    fn not_a_directory(&self, file: &Path, is_target: bool) -> Diagnostic {
        let shown = self.shown_from_cwd(file);
        // The file's name without its extension, or with `-project`
        // when it has none: `notes.txt` to `notes`.
        let file_name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = file
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|stem| *stem != file_name)
            .unwrap_or_else(|| format!("{file_name}-project"));
        let instead = match shown.rsplit_once('/') {
            Some((parent, _)) => format!("{parent}/{stem}"),
            None => stem,
        };
        let suggested = match self.directory.strip_prefix(&shown) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{instead}{rest}"),
            _ => instead,
        };
        if is_target {
            Diagnostic::error(
                "E0733",
                format!("`{}` is a file, not a directory", self.directory),
            )
            .note("`skate init` starts a project in a directory, and creates the directory when it isn't there.")
            .help(format!(
                "name a directory instead, such as one that isn't there yet: `{}`",
                self.command(&suggested)
            ))
        } else {
            Diagnostic::error(
                "E0733",
                format!("`{shown}` is a file, so `{}` can't be a directory", self.directory),
            )
            .note("`skate init` creates the missing directories in the path, and never replaces a file.")
            .help(format!(
                "name a path that doesn't go through `{shown}`, such as `{}`",
                self.command(&suggested)
            ))
        }
    }
}

/// `skate init <directory>` with the flags `kind` needs.
pub fn command(directory: &str, kind: &Kind) -> String {
    let mut command = format!("skate init {}", shell_word(directory));
    if let Kind::Library(name) = kind {
        command.push_str(&format!(" --kind library --name {}", shell_word(name)));
    }
    command
}

/// `text` as a TOML string, single-quoted as `skate.toml` writes them
/// unless it holds a quote of its own.
fn toml_string(text: &str) -> String {
    if text.contains('\'') {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        format!("'{text}'")
    }
}

/// `a`, `a and b`, `a, b, and c`.
fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [one, other] => format!("{one} and {other}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// `to` as a path from `from`: `.`, `admin`, `..`, `../shop-admin`.
fn relative(from: &Path, to: &Path) -> String {
    let from: Vec<Component> = from.components().collect();
    let to_parts: Vec<Component> = to.components().collect();
    let common = from
        .iter()
        .zip(&to_parts)
        .take_while(|(a, b)| a == b)
        .count();
    // Nothing in common but the root: the absolute path says it best.
    if common <= 1 && from.len() > 1 {
        return to.display().to_string();
    }
    let mut parts: Vec<String> = vec!["..".to_string(); from.len() - common];
    parts.extend(
        to_parts[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// Refuses a library name that isn't `@scope.name` (E0734), suggesting
/// one built from what was typed.
fn check_name(name: &str, said: &Said) -> Result<(), Box<Diagnostic>> {
    let standard = name.starts_with("@skate.") || name == "@skate";
    if skate_config::is_package_name(name) && !standard {
        return Ok(());
    }
    let directory_name = Path::new(&said.directory)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| {
            said.request
                .cwd
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    let (suggested, stand_in) = suggested_name(name, &directory_name);
    let kind = Kind::Library(suggested.clone());
    let again = command(&said.directory, &kind);
    let (headline, note) = if standard {
        (
            format!("`{name}` is in the standard library's scope"),
            "Only the standard library uses the scope `@skate`. Name a library `@scope.name`, with your own scope or your organisation's.",
        )
    } else {
        (
            format!("`{name}` isn't a package name"),
            "A library is named `@scope.name`, and the scope says whose it is: yours or your organisation's. Each part starts with a letter and holds only lowercase letters, digits, and dashes.",
        )
    };
    let help = if stand_in {
        format!("with your own scope in place of `acme`: `{again}`")
    } else {
        format!("name it `{suggested}`: `{again}`")
    };
    Err(Box::new(
        Diagnostic::error("E0734", headline).note(note).help(help),
    ))
}

/// A valid name close to `typed`: lowercased, other characters made
/// dashes, the scope `acme` (a stand-in, so `true`) when none was typed
/// or it was `@skate`, and the directory's name when no name was.
pub fn suggested_name(typed: &str, directory_name: &str) -> (String, bool) {
    let (scope, name) = match typed.strip_prefix('@') {
        Some(rest) => match rest.split_once('.') {
            Some((scope, name)) => (Some(scope), Some(name)),
            None => (Some(rest), None),
        },
        None => match typed.split_once('.') {
            Some((scope, name)) => (Some(scope), Some(name)),
            None => (None, Some(typed)),
        },
    };
    let scope = scope.and_then(part).filter(|scope| scope != "skate");
    let stand_in = scope.is_none();
    let scope = scope.unwrap_or_else(|| "acme".to_string());
    let name = name
        .and_then(part)
        .or_else(|| part(directory_name))
        .unwrap_or_else(|| "library".to_string());
    (format!("@{scope}.{name}"), stand_in)
}

/// One part of a package name made from `text`: lowercase letters,
/// digits and dashes, a letter first; `None` if nothing is left.
fn part(text: &str) -> Option<String> {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() {
            c
        } else {
            '-'
        };
        if c == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        if out.is_empty() && !c.is_ascii_lowercase() {
            continue;
        }
        out.push(c);
    }
    let out = out.trim_end_matches('-').to_string();
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests;
