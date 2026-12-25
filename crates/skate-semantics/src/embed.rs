//! `embedFile('assets/site.css')`: a file made part of the program when
//! it's compiled. This is the one reader: `skate check`, `skate serve`
//! from source, `skate test` and `skate build` all reach the file
//! through [`read`], so they refuse the same paths with the same
//! diagnostics. A built `.sk8r` holds what was read here: compiling it
//! finds each file there ([`Source::Recorded`]) and never opens one.
//!
//! A path starts from the folder holding `skate.toml` (a package's own,
//! for a package's files) and is refused by its text before the disk is
//! touched: absolute, `..`, `.`, `\`, empty parts, a part starting with
//! `.`. On disk, each part must name its entry exactly, capitals
//! included, on every platform, and no part may be a symbolic link.
//!
//! A path may be a pattern: `*` stands for any characters within one
//! part, never `/`, and `**`, a whole part, for any number of folders.
//! Neither matches a name starting with `.`. `embedFile` takes a pattern
//! that matches exactly one file, for a file whose name a build changes
//! (`assets/app.*.css`, found by [`find`]); `embedFiles` every file one
//! matches, at least one (`pages/**/*.md`, found by [`find_all`]). Each
//! file matched is then read by the same rules as a path written out.

use std::ops::Range;
use std::path::Path;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};

use crate::collect::{close_enough, span};

/// Above this a file is still embedded, with a warning (L0013).
pub const LARGE: u64 = 4 << 20;
/// Above this a file can't be embedded (E0654).
pub const LIMIT: u64 = 64 << 20;

/// A whole part of a pattern that stands for any number of folders,
/// none included.
const FOLDERS: &str = "**";

/// A file read for embedding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Embedded {
    /// The path as written in the call: `assets/app.*.css`.
    pub written: String,
    /// The path read, from the project's folder or `package`'s:
    /// `assets/app.3f9a1c.css`, the same as `written` for a path with no
    /// `*`.
    pub path: String,
    /// The package whose file embeds it, which `path` starts from its
    /// folder; `None` for the project's own files. The same path in two
    /// packages is two files.
    pub package: Option<String>,
    pub contents: Vec<u8>,
    /// SHA-256 of `contents`.
    pub hash: [u8; 32],
}

/// Why a path can't be embedded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The program has no project folder to start from.
    NoProject,
    Absolute,
    /// Written with `\`: the same path with `/`.
    Backslash(String),
    /// Starts with `./`: the path without it.
    DotSlash(String),
    Parent,
    /// A part starting with `.`.
    Hidden(String),
    /// Empty, an empty part, a trailing `/`, or a `.` part.
    NotAPath,
    /// No such file.
    Missing {
        /// The first part of the path that isn't there, with the parts
        /// before it: `assets` for `assets/site.css` with no `assets/`.
        first_missing: String,
        /// The last folder that does exist, as a path (`""` for the
        /// project's folder), and what it holds.
        folder: String,
        holds: Vec<String>,
        /// The path from the project's folder, when the file is found
        /// relative to the calling file or the source root instead.
        elsewhere: Option<String>,
        /// A name in `folder` close to the missing part: the corrected
        /// path.
        near: Option<String>,
    },
    /// Found only with other capitals: the path as the disk spells it,
    /// and the first part that differs, as written and as it is.
    Case {
        actual: String,
        written_part: String,
        actual_part: String,
    },
    /// The file is there and couldn't be read.
    Unreadable(String),
    /// A folder: what it holds.
    Folder(Vec<String>),
    /// A symbolic link at the file or a folder on the way: where it
    /// points.
    Link {
        at: String,
        target: String,
    },
    /// Something that is neither a file nor a folder.
    NotRegular,
    /// Over [`LIMIT`]: its size.
    TooLarge(u64),
    /// `**` inside the part `part`, not the whole of it: the pattern
    /// with `**/` before that part and one `*` in it (`assets/**/*.css`
    /// for `assets/**.css`).
    DoubleStar {
        part: String,
        fixed: String,
    },
    /// A pattern that matches nothing.
    NoMatch {
        /// The folder its first `*` is in, as a path (`""` for the
        /// project's folder), and what it holds.
        folder: String,
        holds: Vec<String>,
        /// A file in a folder below that the pattern would match if `*`
        /// went past `/`: `assets/css/app.3f9a1c.css`.
        deeper: Option<String>,
    },
    /// A pattern given to `embedFile` that matches more than one entry:
    /// each, sorted.
    SeveralMatches(Vec<String>),
    /// A built program doesn't hold it: its build read no such file.
    NotRecorded,
}

/// Where the files that a program's calls embed are found.
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    /// On the disk, under this folder; `None` with no project.
    Folder(Option<&'a Path>),
    /// In a built program, among the files its build read for this
    /// package's calls (`None`: the project's). The disk is never read:
    /// the machine it runs on may have other files at the same paths.
    Recorded(&'a [Embedded], Option<&'a str>),
}

impl Source<'_> {
    /// The files the build recorded for a package's calls.
    fn recorded<'b>(
        files: &'b [Embedded],
        package: Option<&str>,
    ) -> impl Iterator<Item = &'b Embedded> {
        files
            .iter()
            .filter(move |file| file.package.as_deref() == package)
    }

    /// [`find`], here.
    pub fn find(&self, pattern: &str) -> Result<String, Problem> {
        let mut found = self.find_all(pattern)?;
        if found.len() > 1 {
            return Err(Problem::SeveralMatches(found));
        }
        Ok(found.remove(0))
    }

    /// [`find_all`], here: in a built program, what the pattern matched
    /// when it was built.
    pub fn find_all(&self, pattern: &str) -> Result<Vec<String>, Problem> {
        match *self {
            Source::Folder(root) => find_all(root, pattern),
            Source::Recorded(files, package) => {
                let found: Vec<String> = Source::recorded(files, package)
                    .filter(|file| file.written == pattern)
                    .map(|file| file.path.clone())
                    .collect();
                if found.is_empty() {
                    return Err(Problem::NotRecorded);
                }
                Ok(found)
            }
        }
    }

    /// [`read`], here.
    pub fn read(&self, path: &str, nearby: &[String]) -> Result<Embedded, Problem> {
        match *self {
            Source::Folder(root) => read(root, path, nearby),
            Source::Recorded(files, package) => Source::recorded(files, package)
                .find(|file| file.path == path)
                .cloned()
                .ok_or(Problem::NotRecorded),
        }
    }
}

/// How many files a call embeds: what its diagnostics say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// `embedFile`: one, by its path or a pattern matching only it.
    File,
    /// `embedFiles`: every file a pattern matches.
    Files,
}

/// Whether `path` is a pattern: it has a `*`.
pub fn is_pattern(path: &str) -> bool {
    path.contains('*')
}

/// The one path `pattern` matches under `root`, from `root`, or why
/// there isn't one; a path with no `*` is itself. What `embedFile`
/// reads: [`find_all`]'s matches, and more than one is an error.
pub fn find(root: Option<&Path>, pattern: &str) -> Result<String, Problem> {
    let mut found = find_all(root, pattern)?;
    if found.len() > 1 {
        return Err(Problem::SeveralMatches(found));
    }
    Ok(found.remove(0))
}

/// Every path `pattern` matches under `root`, from `root`, sorted by
/// their bytes, at least one, or why there's none; a path with no `*` is
/// itself. What `embedFiles` reads. The folder before the first `*` is
/// found by the path rules (its capitals exact, no link); what the
/// pattern matches isn't checked here, since [`read`] does that, so a
/// link counts as a match and is refused when read.
pub fn find_all(root: Option<&Path>, pattern: &str) -> Result<Vec<String>, Problem> {
    refuse_text(pattern)?;
    if !is_pattern(pattern) {
        return Ok(vec![pattern.to_string()]);
    }
    let Some(root) = root else {
        return Err(Problem::NoProject);
    };
    let parts: Vec<&str> = pattern.split('/').collect();
    let first = parts.iter().position(|p| is_pattern(p)).unwrap_or(0);
    let prefix = parts[..first].join("/");
    if !prefix.is_empty() {
        // Said as it would be for a file's folder, with the rest of the
        // pattern kept in the fix.
        let rest = parts[first..].join("/");
        match read(Some(root), &prefix, &[]) {
            Err(Problem::Folder(_)) => {}
            Err(Problem::Case {
                actual,
                written_part,
                actual_part,
            }) => {
                return Err(Problem::Case {
                    actual: format!("{actual}/{rest}"),
                    written_part,
                    actual_part,
                });
            }
            Err(Problem::Missing {
                first_missing,
                folder,
                holds,
                near,
                ..
            }) => {
                return Err(Problem::Missing {
                    first_missing,
                    folder,
                    holds,
                    elsewhere: None,
                    near: near.map(|near| format!("{near}/{rest}")),
                });
            }
            Err(problem) => return Err(problem),
            // A file where the folder should be: nothing is in it.
            Ok(_) => {
                return Err(Problem::Missing {
                    first_missing: parts[..=first].join("/"),
                    folder: parts[..first - 1].join("/"),
                    holds: listing(root.join(&prefix).parent().unwrap_or(root)),
                    elsewhere: None,
                    near: None,
                });
            }
        }
    }
    let found = list_matches(root, pattern);
    if !found.is_empty() {
        return Ok(found);
    }
    let at = root.join(&prefix);
    // Only for a pattern whose one `*` part is its last, and not `**`.
    let deeper = (first + 1 == parts.len() && parts[first] != FOLDERS)
        .then(|| deeper(&at, parts[first]))
        .flatten()
        .map(|below| {
            if prefix.is_empty() {
                below
            } else {
                format!("{prefix}/{below}")
            }
        });
    Err(Problem::NoMatch {
        folder: prefix,
        holds: listing(&at),
        deeper,
    })
}

/// Every entry under `root` that `pattern` matches, part by part, as a
/// path from `root`, sorted by its bytes: a `**` part by any number of
/// folders, a part with `*` by [`glob`], any other by its exact name.
/// What the development server watches for. `*` and `**` never match a
/// name starting with `.`. A part before the last goes on only into a
/// folder (or a link to one); the last matches anything but a folder,
/// and a trailing `**` every such entry below. A link `**` would go into
/// is a match itself, refused when it's read, rather than followed.
pub fn list_matches(root: &Path, pattern: &str) -> Vec<String> {
    let parts: Vec<&str> = pattern.split('/').collect();
    let mut found = Vec::new();
    add_matches(root, "", &parts, &mut found);
    found.sort();
    // `**/**` reaches a file more than one way.
    found.dedup();
    found
}

/// [`list_matches`] for `parts`, from the folder `so_far` under `root`,
/// each match added to `found`.
fn add_matches(root: &Path, so_far: &str, parts: &[&str], found: &mut Vec<String>) {
    let Some((part, rest)) = parts.split_first() else {
        return;
    };
    let dir = root.join(so_far);
    let below = |name: &str| {
        if so_far.is_empty() {
            name.to_string()
        } else {
            format!("{so_far}/{name}")
        }
    };
    if *part == FOLDERS {
        // No folder: the rest from here.
        add_matches(root, so_far, rest, found);
        for name in entries(&dir).iter().filter(|name| !name.starts_with('.')) {
            let path = below(name);
            let at = root.join(&path);
            let Ok(meta) = std::fs::symlink_metadata(&at) else {
                continue;
            };
            if meta.is_dir() {
                add_matches(root, &path, parts, found);
            } else if rest.is_empty() || (meta.is_symlink() && at.is_dir()) {
                found.push(path);
            }
        }
        return;
    }
    for name in entries(&dir) {
        let matches = if is_pattern(part) {
            !name.starts_with('.') && glob(part, &name)
        } else {
            name == *part
        };
        if !matches {
            continue;
        }
        let path = below(&name);
        let at = root.join(&path);
        if rest.is_empty() {
            if !std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.is_dir()) {
                found.push(path);
            }
        } else if at.is_dir() {
            add_matches(root, &path, rest, found);
        }
    }
}

/// Whether `pattern` matches `path`, both from one folder, by their
/// names alone, as [`list_matches`] would find it: what the development
/// server asks of a path it's told changed, which may be gone. With
/// `within`, also whether `path` may be a folder holding a match.
pub fn matches_path(pattern: &str, path: &str, within: bool) -> bool {
    let parts: Vec<&str> = pattern.split('/').collect();
    let names: Vec<&str> = path.split('/').collect();
    match_parts(&parts, &names, within)
}

fn match_parts(parts: &[&str], names: &[&str], within: bool) -> bool {
    let Some((part, rest)) = parts.split_first() else {
        return names.is_empty();
    };
    let Some((name, more)) = names.split_first() else {
        return within;
    };
    if *part == FOLDERS {
        // No folder, or `name` is one and `**` goes on past it; a
        // trailing `**` is anything below.
        let none = !rest.is_empty() && match_parts(rest, names, within);
        let past = !name.starts_with('.')
            && (match_parts(parts, more, within) || (rest.is_empty() && more.is_empty()));
        return none || past;
    }
    let matches = if is_pattern(part) {
        !name.starts_with('.') && glob(part, name)
    } else {
        part == name
    };
    matches && match_parts(rest, more, within)
}

/// Whether `name` matches `pattern`, where each `*` stands for any
/// characters, or none.
pub fn glob(pattern: &str, name: &str) -> bool {
    let pieces: Vec<&str> = pattern.split('*').collect();
    let Some((first, rest)) = pieces.split_first() else {
        return false;
    };
    let Some(mut left) = name.strip_prefix(first) else {
        return false;
    };
    let Some((last, middle)) = rest.split_last() else {
        return left.is_empty();
    };
    for piece in middle {
        match left.find(piece) {
            Some(at) => left = &left[at + piece.len()..],
            None => return false,
        }
    }
    left.ends_with(last)
}

/// The first file in a folder below `dir` (four down at most, nearest
/// first, then by name) whose path from `dir` matches `part` if `*` went
/// past `/`: what a pattern missing a folder meant.
fn deeper(dir: &Path, part: &str) -> Option<String> {
    let mut level: Vec<String> = listing(dir)
        .into_iter()
        .filter(|name| dir.join(name).is_dir() && !dir.join(name).is_symlink())
        .collect();
    for _ in 0..4 {
        let mut next = Vec::new();
        for folder in &level {
            for name in listing(&dir.join(folder)) {
                let below = format!("{folder}/{name}");
                let at = dir.join(&below);
                if at.is_symlink() {
                    continue;
                }
                if at.is_dir() {
                    next.push(below);
                } else if glob(part, &below) {
                    return Some(below);
                }
            }
        }
        level = next;
    }
    None
}

/// The file at `path` under `root`, read and hashed. `nearby` are
/// folders (relative to `root`) a misplaced path might have meant: the
/// calling file's, and those above it up to the project's.
pub fn read(root: Option<&Path>, path: &str, nearby: &[String]) -> Result<Embedded, Problem> {
    refuse_text(path)?;
    let Some(root) = root else {
        return Err(Problem::NoProject);
    };
    let parts: Vec<&str> = path.split('/').collect();
    let mut at = root.to_path_buf();
    let mut actual: Vec<String> = Vec::new();
    let mut case: Option<(String, String)> = None;
    for (i, part) in parts.iter().enumerate() {
        let names = entries(&at);
        let name = if names.iter().any(|n| n == part) {
            part.to_string()
        } else if let Some(found) = names
            .iter()
            .find(|n| n.to_lowercase() == part.to_lowercase())
        {
            case.get_or_insert_with(|| (part.to_string(), found.clone()));
            found.clone()
        } else {
            let folder = actual.join("/");
            let first_missing = parts[..=i].join("/");
            let near = names
                .iter()
                .filter(|n| !n.starts_with('.'))
                .find(|n| close_enough(n, part))
                .map(|n| {
                    let mut fixed: Vec<String> = actual.clone();
                    fixed.push(n.clone());
                    fixed.extend(parts[i + 1..].iter().map(|p| p.to_string()));
                    fixed.join("/")
                });
            let elsewhere = nearby
                .iter()
                .map(|dir| format!("{dir}/{path}"))
                .find(|candidate| read(Some(root), candidate, &[]).is_ok());
            return Err(Problem::Missing {
                first_missing,
                folder,
                holds: listing(&at),
                elsewhere,
                near,
            });
        };
        at.push(&name);
        actual.push(name);
        let meta =
            std::fs::symlink_metadata(&at).map_err(|e| Problem::Unreadable(e.to_string()))?;
        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(&at)
                .map(|t| t.display().to_string())
                .unwrap_or_default();
            return Err(Problem::Link {
                at: actual.join("/"),
                target,
            });
        }
        let last = i + 1 == parts.len();
        if !last && !meta.is_dir() {
            // A file where a folder was wanted: nothing further is there.
            return Err(Problem::Missing {
                first_missing: parts[..=i + 1].join("/"),
                folder: actual[..i].join("/"),
                holds: listing(at.parent().unwrap_or(root)),
                elsewhere: None,
                near: None,
            });
        }
        if last {
            if let Some((written_part, actual_part)) = case {
                return Err(Problem::Case {
                    actual: actual.join("/"),
                    written_part,
                    actual_part,
                });
            }
            if meta.is_dir() {
                return Err(Problem::Folder(listing(&at)));
            }
            if !meta.is_file() {
                return Err(Problem::NotRegular);
            }
            if meta.len() > LIMIT {
                return Err(Problem::TooLarge(meta.len()));
            }
        }
    }
    let contents = std::fs::read(&at).map_err(|e| Problem::Unreadable(e.to_string()))?;
    if contents.len() as u64 > LIMIT {
        return Err(Problem::TooLarge(contents.len() as u64));
    }
    Ok(Embedded {
        written: path.to_string(),
        path: path.to_string(),
        package: None,
        hash: sha256(&contents),
        contents,
    })
}

/// SHA-256 of `bytes`: an embedded file's `hash`, worked out when it's
/// read and checked again when a built program is.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    let mut hash = [0; 32];
    hash.copy_from_slice(digest.as_ref());
    hash
}

/// The refusals the path's text decides, before the disk is touched.
fn refuse_text(path: &str) -> Result<(), Problem> {
    let drive =
        path.len() >= 2 && path.as_bytes()[1] == b':' && path.as_bytes()[0].is_ascii_alphabetic();
    if path.starts_with('/') || path.starts_with('~') || drive {
        return Err(Problem::Absolute);
    }
    if path.contains('\\') {
        return Err(Problem::Backslash(path.replace('\\', "/")));
    }
    if let Some(rest) = path.strip_prefix("./")
        && refuse_text(rest).is_ok()
    {
        return Err(Problem::DotSlash(rest.to_string()));
    }
    let parts: Vec<&str> = path.split('/').collect();
    if let Some(part) = parts.iter().find(|p| p.contains("**") && **p != FOLDERS) {
        return Err(Problem::DoubleStar {
            part: part.to_string(),
            fixed: place_double_star(&parts),
        });
    }
    if parts.contains(&"..") {
        return Err(Problem::Parent);
    }
    if parts.iter().any(|p| p.is_empty() || *p == ".") {
        return Err(Problem::NotAPath);
    }
    if let Some(hidden) = parts.iter().find(|p| p.starts_with('.')) {
        return Err(Problem::Hidden(hidden.to_string()));
    }
    Ok(())
}

/// The pattern `parts` with each part holding `**` but not only `**`
/// made a `**` part of its own, before the part with one `*`:
/// `assets/**/*.css` for `assets/**.css`, `**/a*` for `a**`.
fn place_double_star(parts: &[&str]) -> String {
    let mut fixed: Vec<String> = Vec::new();
    for part in parts {
        if !part.contains("**") || *part == FOLDERS {
            fixed.push(part.to_string());
            continue;
        }
        let mut name = part.to_string();
        while name.contains("**") {
            name = name.replace("**", "*");
        }
        if fixed.last().map(String::as_str) != Some(FOLDERS) {
            fixed.push(FOLDERS.to_string());
        }
        fixed.push(name);
    }
    fixed.join("/")
}

/// The names in a folder, sorted; none when it can't be read.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// What a folder holds, for a message: names not starting with `.`.
fn listing(dir: &Path) -> Vec<String> {
    entries(dir)
        .into_iter()
        .filter(|n| !n.starts_with('.'))
        .collect()
}

/// `a`, `a and b`, `a, b and c`; past five, the first five and how many
/// more.
fn names(items: &[String]) -> String {
    let shown: Vec<String> = items.iter().take(5).map(|i| format!("`{i}`")).collect();
    let more = items.len().saturating_sub(5);
    match (shown.as_slice(), more) {
        ([], _) => "nothing".to_string(),
        ([one], 0) => one.clone(),
        ([rest @ .., last], 0) => format!("{} and {last}", rest.join(", ")),
        (all, more) => format!("{} and {more} more", all.join(", ")),
    }
}

/// A size for a person: `212 MB`, `9.2 MB`, `640 KB`.
pub fn size(bytes: u64) -> String {
    const MB: f64 = (1 << 20) as f64;
    let mb = bytes as f64 / MB;
    if mb >= 10.0 {
        format!("{} MB", mb.round())
    } else if mb >= 1.0 {
        format!("{:.1} MB", mb)
    } else if bytes < 1024 {
        format!("{bytes} bytes")
    } else {
        format!("{} KB", (bytes as f64 / 1024.0).ceil())
    }
}

/// The call with another path, for a help line.
fn call(callee: &str, path: &str) -> String {
    format!("`{callee}('{path}')`")
}

/// The diagnostic for `problem`, at the literal `at` (quotes included)
/// in `file`. `callee` is the name the call uses (`embedFile`, or what
/// it was imported as), and `wanted` how many files it embeds.
pub(crate) fn diagnostic(
    file: FileId,
    at: Range<usize>,
    callee: &str,
    path: &str,
    wanted: Wanted,
    problem: &Problem,
) -> Diagnostic {
    let here = span(file, at.clone());
    // The text inside the quotes, for a fix that replaces it.
    let inner = span(file, at.start + 1..at.end.saturating_sub(1));
    let outside = "Only files inside the project can be embedded, so that what a program contains depends on the project's folder alone, and a package can't take files from the computer that builds it.";
    let (copied, them) = match wanted {
        Wanted::File => ("file", "it"),
        Wanted::Files => ("files", "them"),
    };
    match problem {
        Problem::NoProject => Diagnostic::error(
            "E0651",
            format!("there's no project folder to find `{path}` in"),
        )
        .primary(here, "no `skate.toml` above this file")
        .note("An embedded file's path starts from the folder that holds `skate.toml`, and this file isn't part of a project.")
        .help("check the file as part of its project, from the folder holding `skate.toml`"),
        Problem::Absolute => Diagnostic::error(
            "E0652",
            format!("`{path}` is a path from the top of this computer's disk"),
        )
        .primary(here, "starts outside the project")
        .note(outside)
        .help(format!(
            "copy the {copied} into the project, then name {them} from the folder holding `skate.toml`: {}",
            call(callee, "assets/…")
        )),
        Problem::Backslash(fixed) => Diagnostic::error(
            "E0652",
            format!("paths in `{callee}` use `/`, and `{path}` uses `\\`"),
        )
        .primary(here, "`\\` between parts")
        .note("A path is written the same way on every computer, with `/` between its parts, so the program builds the same everywhere.")
        .suggest(
            format!("use `/`: {}", call(callee, fixed)),
            [Edit::replace(inner, fixed.clone())],
            Applicability::Mechanical,
        ),
        Problem::DotSlash(fixed) => Diagnostic::error(
            "E0652",
            format!("`{path}` starts with `./`, which isn't needed"),
        )
        .primary(here, "`./` here")
        .note("A path already starts from the folder that holds `skate.toml`, and each file is written one way.")
        .suggest(
            format!("remove `./`: {}", call(callee, fixed)),
            [Edit::replace(inner, fixed.clone())],
            Applicability::Mechanical,
        ),
        Problem::Parent => Diagnostic::error("E0652", format!("`{path}` is outside the project"))
            .primary(here, "`..` leaves the folder that holds `skate.toml`")
            .note(outside)
            .help(format!(
                "copy the {copied} into the project, then name {them} from there: {}",
                call(callee, &format!("assets/{}", path.rsplit('/').next().unwrap_or(path)))
            )),
        Problem::Hidden(part) => Diagnostic::error(
            "E0652",
            format!("`{part}` starts with `.`, and such files can't be embedded"),
        )
        .primary(here, format!("`{part}` here"))
        .note("Files and folders whose names start with `.` usually hold secrets or a tool's own data, and aren't part of a package.")
        .help("if the file belongs in the program, rename it, or the folder it is in, so that no part of its path starts with `.`"),
        Problem::NotAPath => {
            let (what, example) = match wanted {
                Wanted::File => ("a file's path", "assets/site.css"),
                Wanted::Files => ("a pattern", "pages/**/*.md"),
            };
            Diagnostic::error("E0652", format!("`{path}` isn't the path of a file"))
                .primary(here, format!("{what}, such as `{example}`, goes here"))
                .note("A path names one file, from the folder that holds `skate.toml`, with one `/` between parts.")
                .help(format!("name the {copied}: {}", call(callee, example)))
        }
        Problem::Missing {
            first_missing,
            folder,
            holds,
            elsewhere,
            near,
        } => {
            let label = if first_missing == path {
                if folder.is_empty() {
                    "not beside `skate.toml`".to_string()
                } else {
                    format!("no such file in `{folder}/`")
                }
            } else if folder.is_empty() {
                format!("no `{first_missing}` folder beside `skate.toml`")
            } else {
                format!("no `{first_missing}` folder")
            };
            let diagnostic = Diagnostic::error(
                "E0651",
                format!("there's no file `{path}` in this project"),
            )
            .primary(here, label)
            .note("An embedded file's path starts from the folder that holds `skate.toml`, not from `src/` and not from the file the call is in.");
            if let Some(found) = elsewhere {
                diagnostic.suggest(
                    format!("the file is at `{found}`: {}", call(callee, found)),
                    [Edit::replace(inner, found.clone())],
                    Applicability::NeedsReview,
                )
            } else if let Some(near) = near {
                diagnostic.suggest(
                    format!("did you mean `{near}`? {}", call(callee, near)),
                    [Edit::replace(inner, near.clone())],
                    Applicability::NeedsReview,
                )
            } else {
                let shown = if folder.is_empty() {
                    "the project's folder".to_string()
                } else {
                    format!("`{folder}/`")
                };
                diagnostic.help(format!(
                    "{shown} holds {}: correct the path, or add the file",
                    names(holds)
                ))
            }
        }
        Problem::Case {
            actual,
            written_part,
            actual_part,
        } => {
            let differs = written_part
                .chars()
                .zip(actual_part.chars())
                .find(|(a, b)| a != b)
                .map(|(_, b)| b);
            // A pattern's capitals differ in the folder before its `*`.
            let entry = if is_pattern(path) { "folder" } else { "file" };
            let label = match differs {
                Some(c) if c.is_uppercase() => format!("`{actual_part}` has a capital `{c}`"),
                _ => format!("the {entry} is `{actual_part}`"),
            };
            let headline = if is_pattern(path) {
                format!("the folder is named `{actual_part}`, not `{written_part}`")
            } else {
                format!("the file is named `{actual}`, not `{path}`")
            };
            Diagnostic::error("E0651", headline)
            .primary(here, label)
            .note("Some computers ignore capitals when they look for a file. Linux, which most servers run, doesn't. Skate needs the exact name everywhere, so a program can't build here and fail there.")
            .suggest(
                format!("use the {entry}'s name: {}", call(callee, actual)),
                [Edit::replace(inner, actual.clone())],
                Applicability::Mechanical,
            )
        }
        Problem::NotRecorded => Diagnostic::error(
            "E0651",
            format!("this built program doesn't hold `{path}`"),
        )
        .primary(here, "not among the files it was built with")
        .note("`skate build` puts every embedded file in the `.sk8r`, so the program never reads one from this computer.")
        .help("run `skate build` again in the project's folder"),
        Problem::Unreadable(reason) => Diagnostic::error(
            "E0651",
            format!("`{path}` couldn't be read"),
        )
        .primary(here, reason.clone())
        .note("An embedded file is read when the program is compiled, so it has to be readable then.")
        .help("check that the file can be read by the account compiling the program"),
        Problem::Folder(holds) => {
            let every = format!("{path}/**");
            match wanted {
                Wanted::File => {
                    let diagnostic = Diagnostic::error(
                        "E0653",
                        format!("`{path}` is a folder, and `{callee}` takes one file"),
                    )
                    .primary(here, format!("holds {}", names(holds)))
                    .note("`embedFile` embeds one file, named in full. `embedFiles` embeds every file a pattern matches, and `**` in one stands for any number of folders.");
                    match holds.first() {
                        Some(first) => diagnostic.help(format!(
                            "embed one file in it, {}, or every file under it with `embedFiles('{every}')`, imported from `@skate.embed`",
                            call(callee, &format!("{path}/{first}"))
                        )),
                        None => diagnostic.help("name a file, not a folder"),
                    }
                }
                Wanted::Files => Diagnostic::error(
                    "E0653",
                    format!("`{path}` is a folder, and `{callee}` takes a pattern for the files in it"),
                )
                .primary(here, format!("holds {}", names(holds)))
                .note("`**` stands for any number of folders, so `pages/**` matches every file under `pages/`, and `pages/**/*.md` every `.md` file there.")
                .suggest(
                    format!("embed every file under it: {}", call(callee, &every)),
                    [Edit::replace(inner, every.clone())],
                    Applicability::NeedsReview,
                ),
            }
        }
        Problem::Link { at, target } => Diagnostic::error(
            "E0653",
            format!("`{at}` is a link to another file"),
        )
        .primary(here, format!("a link to `{target}`"))
        .note("A link can point anywhere on this computer, and at something else on the computer that builds the program, so the file itself has to be in the project.")
        .help("replace the link with a copy of the file it points to"),
        Problem::NotRegular => Diagnostic::error(
            "E0653",
            format!("`{path}` isn't a file"),
        )
        .primary(here, "neither a file nor a folder")
        .note("Only an ordinary file can be embedded: its bytes become part of the program.")
        .help("name an ordinary file"),
        Problem::TooLarge(bytes) => Diagnostic::error(
            "E0654",
            format!(
                "`{path}` is {}, and an embedded file can be at most {}",
                size(*bytes),
                size(LIMIT)
            ),
        )
        .primary(here, size(*bytes))
        .note("An embedded file is inside the built program and in the server's memory the whole time it runs.")
        .help("serve a file this large from a disk or a file host, and link to it from the page"),
        Problem::DoubleStar { part, fixed } => Diagnostic::error(
            "E0652",
            format!("`**` has to be a whole part of the path, and in `{path}` it's inside `{part}`"),
        )
        .primary(here, format!("`**` inside `{part}`"))
        .note("`**` stands for any number of folders, so it's written between `/`s. Tools disagree on what it means inside a name, so Skate doesn't guess.")
        .suggest(
            format!(
                "to match in this folder and every folder below it, make `**` a part of its own: {}",
                call(callee, fixed)
            ),
            [Edit::replace(inner, fixed.clone())],
            Applicability::Mechanical,
        ),
        Problem::NoMatch {
            folder,
            holds,
            deeper,
        } => {
            let shown = if folder.is_empty() {
                "the project's folder".to_string()
            } else {
                format!("`{folder}/`")
            };
            let diagnostic = Diagnostic::error(
                "E0766",
                format!("no file in {shown} matches `{path}`"),
            )
            .primary(here, "matches nothing")
            .note(pattern_note(wanted));
            match deeper {
                Some(below) => {
                    let last = path.rsplit('/').next().unwrap_or(path);
                    let fixed = match wanted {
                        // The folder named, for the one file.
                        Wanted::File => {
                            let (dir, _) = below.rsplit_once('/').unwrap_or(("", below));
                            let name = below.rsplit('/').next().unwrap_or(below);
                            if glob(last, name) {
                                format!("{dir}/{last}")
                            } else {
                                below.clone()
                            }
                        }
                        // Every folder below.
                        Wanted::Files if folder.is_empty() => format!("**/{last}"),
                        Wanted::Files => format!("{folder}/**/{last}"),
                    };
                    let how = match wanted {
                        Wanted::File => "name the folder",
                        Wanted::Files => "`**` reaches every folder below",
                    };
                    diagnostic.suggest(
                        format!(
                            "`*` doesn't go past `/`, and `{below}` is in a folder below: {how}, {}",
                            call(callee, &fixed)
                        ),
                        [Edit::replace(inner, fixed.clone())],
                        Applicability::NeedsReview,
                    )
                }
                None => {
                    let then = match wanted {
                        Wanted::File => "build the file it names first",
                        Wanted::Files => "add the files it names first",
                    };
                    diagnostic.help(format!(
                        "{shown} holds {}: correct the pattern, or {then}",
                        names(holds)
                    ))
                }
            }
        }
        Problem::SeveralMatches(found) => {
            let one = found.last().map_or("assets/site.css", String::as_str);
            Diagnostic::error(
                "E0767",
                format!(
                    "`{path}` matches {} files, and `{callee}` takes exactly one",
                    found.len()
                ),
            )
            .primary(here, format!("matches {}", names(found)))
            .note(pattern_note(wanted))
            .help(format!(
                "a file from a previous build may still be there: remove the one that's out of date. Or make the pattern match only one, or name one file in full: {}. If the code wants them all, embed them with `embedFiles('{path}')`, imported from `@skate.embed`",
                call(callee, one)
            ))
        }
    }
}

/// What a pattern is, for its diagnostics.
fn pattern_note(wanted: Wanted) -> &'static str {
    match wanted {
        Wanted::File => {
            "A pattern names one file whose name changes with each build, such as `app.3f9a1c.css`, and it must match exactly one file. `*` stands for any characters within one part of the path, never `/`, and `**` stands for any number of folders. Neither matches a name starting with `.`."
        }
        Wanted::Files => {
            "`embedFiles` embeds every file its pattern matches, and needs at least one. `*` stands for any characters within one part of the path, never `/`, and `**` stands for any number of folders. Neither matches a name starting with `.`."
        }
    }
}

/// L0013: a file so large that the author should decide whether to embed
/// it.
pub(crate) fn large(file: FileId, at: Range<usize>, path: &str, bytes: u64) -> Diagnostic {
    Diagnostic::warning(
        "L0013",
        format!(
            "`{path}` is {}, and it will be inside the built program",
            size(bytes)
        ),
    )
    .primary(span(file, at), size(bytes))
    .note("An embedded file is in the `.sk8r` and in the server's memory the whole time it runs. Over 4 MB, a file is usually better served from a disk or a file host.")
    .help("if it belongs in the program, say why on the line above: `// allow L0013: the only video on the site`")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_alone_refuses_paths_outside_the_project() {
        for (path, problem) in [
            ("/etc/passwd", Problem::Absolute),
            ("~/key", Problem::Absolute),
            ("C:/key", Problem::Absolute),
            ("../x.css", Problem::Parent),
            ("a/../x.css", Problem::Parent),
            ("a\\x.css", Problem::Backslash("a/x.css".to_string())),
            ("./a/x.css", Problem::DotSlash("a/x.css".to_string())),
            ("", Problem::NotAPath),
            ("a//x.css", Problem::NotAPath),
            ("a/", Problem::NotAPath),
            ("a/./x.css", Problem::NotAPath),
            (".env", Problem::Hidden(".env".to_string())),
            ("a/.git/config", Problem::Hidden(".git".to_string())),
        ] {
            assert_eq!(refuse_text(path), Err(problem), "{path}");
        }
        for path in [
            "assets/site.min.css",
            "a/**/x.css",
            "**",
            "a/**",
            "**/**/*.md",
        ] {
            assert_eq!(refuse_text(path), Ok(()), "{path}");
        }
    }

    /// `**` inside a part is refused, and the fix makes it a part of its
    /// own before the part, with one `*` left in the part.
    #[test]
    fn a_double_star_inside_a_part_is_moved_to_a_part_of_its_own() {
        for (path, part, fixed) in [
            ("a/**.css", "**.css", "a/**/*.css"),
            ("a/***.css", "***.css", "a/**/*.css"),
            ("a**", "a**", "**/a*"),
            ("x/***", "***", "x/**/*"),
            ("**/**.md", "**.md", "**/*.md"),
            ("a/b**c/d.md", "b**c", "a/**/b*c/d.md"),
        ] {
            assert_eq!(
                refuse_text(path),
                Err(Problem::DoubleStar {
                    part: part.to_string(),
                    fixed: fixed.to_string()
                }),
                "{path}"
            );
            assert_eq!(refuse_text(fixed), Ok(()), "{fixed}");
        }
    }

    /// A path changed, matched by its names alone: `**` stands for no
    /// folder or any number, neither `*` nor `**` matches a `.`-name, and
    /// with `within` a folder that may hold a match counts too.
    #[test]
    fn a_changed_path_is_matched_by_its_names() {
        for (pattern, path) in [
            ("0.3/**/*.md", "0.3/index.md"),
            ("0.3/**/*.md", "0.3/language/records.md"),
            ("0.3/**/*.md", "0.3/learn/first-app/hello.md"),
            ("0.3/**", "0.3/a/b/c.txt"),
            ("0.3/**", "0.3/c.txt"),
            ("**/c.md", "c.md"),
            ("a/**/b/*.md", "a/b/x.md"),
            ("a/**/b/*.md", "a/b/b/x.md"),
            ("a/*.css", "a/site.css"),
        ] {
            assert!(
                matches_path(pattern, path, false),
                "{pattern} should match {path}"
            );
        }
        for (pattern, path) in [
            ("0.3/**/*.md", "0.3/.draft.md"),
            ("0.3/**/*.md", "0.3/.git/x.md"),
            ("0.3/**/*.md", "0.3/a/notes.txt"),
            ("0.3/**/*.md", "0.3"),
            ("0.3/**", "0.3"),
            ("0.3/**", "0.3/.DS_Store"),
            ("a/*.css", "a/b/site.css"),
            ("a/*.css", "a/.theme.css"),
            ("a/**/b/*.md", "a/x.md"),
        ] {
            assert!(
                !matches_path(pattern, path, false),
                "{pattern} shouldn't match {path}"
            );
        }
        assert!(matches_path("0.3/**/*.md", "0.3/new", true));
        assert!(matches_path("a/*/x.md", "a/b", true));
        assert!(!matches_path("0.3/**/*.md", "0.3/.git", true));
        assert!(!matches_path("a/*.css", "b", true));
    }

    /// What a pattern matches on disk, sorted by bytes: a `**` part is
    /// no folder or any number of them, neither `*` nor `**` goes into
    /// or matches a `.`-name, a folder is never a match, and a link `**`
    /// would go into is a match itself, for `read` to refuse.
    #[test]
    fn a_pattern_lists_its_matches_by_their_bytes() {
        let root = std::env::temp_dir().join(format!("skate-list-matches-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for path in [
            "p/Z.md",
            "p/a-b.md",
            "p/a.md",
            "p/a/z.md",
            "p/a/b/c.md",
            "p/a/notes.txt",
            "p/.draft.md",
            "p/.hidden/secret.md",
            "elsewhere/x.md",
        ] {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, "x").unwrap();
        }
        let all = [
            "p/Z.md",
            "p/a-b.md",
            "p/a.md",
            "p/a/b/c.md",
            "p/a/notes.txt",
            "p/a/z.md",
        ];
        let markdown: Vec<&str> = all.into_iter().filter(|p| p.ends_with(".md")).collect();
        assert_eq!(list_matches(&root, "p/**/*.md"), markdown);
        assert_eq!(list_matches(&root, "p/**"), all);
        assert_eq!(list_matches(&root, "p/**/**/*.md"), markdown);
        assert_eq!(list_matches(&root, "p/*"), ["p/Z.md", "p/a-b.md", "p/a.md"]);
        assert_eq!(list_matches(&root, "p/**/b/*.md"), ["p/a/b/c.md"]);
        assert_eq!(list_matches(&root, "**/c.md"), ["p/a/b/c.md"]);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("elsewhere"), root.join("p/a/linked")).unwrap();
            assert!(list_matches(&root, "p/**/*.md").contains(&"p/a/linked".to_string()));
            assert!(list_matches(&root, "p/**").contains(&"p/a/linked".to_string()));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Each `*` stands for any characters, none included, and the
    /// pieces between must all be there, in order, without overlapping.
    #[test]
    fn a_star_stands_for_any_characters() {
        for (pattern, name) in [
            ("app.*.css", "app.3f9a1c.css"),
            ("app.*.css", "app..css"),
            ("*", "anything"),
            ("*.css", ".css"),
            ("a*b*c", "abc"),
            ("a*b*c", "axxbyyc"),
            ("*x*x", "xx"),
        ] {
            assert!(glob(pattern, name), "{pattern} should match {name}");
        }
        for (pattern, name) in [
            ("app.*.css", "app.css"),
            ("app.*.css", "app.3f9a1c.js"),
            ("app.*.css", "admin.3f9a1c.css"),
            ("app.*.css", "xapp.1.css"),
            ("a*b*c", "acb"),
            ("ab*bc", "abc"),
            ("*x*x", "x"),
        ] {
            assert!(!glob(pattern, name), "{pattern} shouldn't match {name}");
        }
    }

    #[test]
    fn sizes_read_as_a_person_would_say_them() {
        assert_eq!(size(212 << 20), "212 MB");
        assert_eq!(size(9 * (1 << 20) + (1 << 19)), "9.5 MB");
        assert_eq!(size(232_914), "228 KB");
        assert_eq!(size(15), "15 bytes");
    }
}
