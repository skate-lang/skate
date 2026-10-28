//! Finding `skate-<command>` programs: the dispatcher's own directory
//! first, then each directory on `PATH`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

const PREFIX: &str = "skate-";

/// Where a command's program was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Next to the `skate` program.
    Official,
    /// Somewhere on `PATH`.
    External,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub name: String,
    pub path: PathBuf,
    pub origin: Origin,
}

pub struct Programs {
    own_dir: Option<PathBuf>,
    path_dirs: Vec<PathBuf>,
}

impl Programs {
    pub fn new(own_dir: Option<PathBuf>, path_var: Option<OsString>) -> Self {
        let path_dirs = path_var
            .map(|value| std::env::split_paths(&value).collect())
            .unwrap_or_default();
        Programs { own_dir, path_dirs }
    }

    pub fn own_dir(&self) -> Option<&Path> {
        self.own_dir.as_deref()
    }

    /// The directories to search, in order, with the origin each implies.
    fn search_order(&self) -> impl Iterator<Item = (&Path, Origin)> {
        let own = self
            .own_dir
            .iter()
            .map(|dir| (dir.as_path(), Origin::Official));
        let path = self
            .path_dirs
            .iter()
            .filter(|dir| Some(dir.as_path()) != self.own_dir.as_deref())
            .map(|dir| (dir.as_path(), Origin::External));
        own.chain(path)
    }

    /// The program for `command`, if any. Names containing path separators
    /// are never looked up.
    pub fn find(&self, command: &str) -> Option<PathBuf> {
        if command.is_empty() || command.contains(['/', '\\']) {
            return None;
        }
        let file_name = format!("{PREFIX}{command}{}", std::env::consts::EXE_SUFFIX);
        self.search_order()
            .map(|(dir, _)| dir.join(&file_name))
            .find(|candidate| is_executable(candidate))
    }

    /// Every command found, sorted by name. When a name appears in several
    /// places, the first in search order wins (as with `find`).
    pub fn list(&self) -> Vec<Found> {
        let mut found: BTreeMap<String, Found> = BTreeMap::new();
        for (dir, origin) in self.search_order() {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = command_name(&path) else {
                    continue;
                };
                if found.contains_key(&name) || !is_executable(&path) {
                    continue;
                }
                found.insert(name.clone(), Found { name, path, origin });
            }
        }
        found.into_values().collect()
    }
}

/// The command name for a program file name like `skate-check` (or
/// `skate-check.exe` on Windows), if it is one.
fn command_name(path: &Path) -> Option<String> {
    let file_name = path.file_name()?.to_str()?;
    let stem = file_name.strip_suffix(std::env::consts::EXE_SUFFIX)?;
    let name = stem.strip_prefix(PREFIX)?;
    // Skips build by-products such as `skate-check.d`.
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid.then(|| name.to_string())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Known command names close to `name`: a small number of edits away
/// (one for short names, two otherwise), or starting with it.
pub fn similar<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Vec<String> {
    let max_edits = if name.chars().count() <= 4 { 1 } else { 2 };
    known
        .filter(|candidate| {
            edit_distance(name, candidate) <= max_edits
                || (name.len() >= 2 && candidate.starts_with(name))
        })
        .map(str::to_string)
        .collect()
}

/// Levenshtein distance between two strings, counted in characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(ca != *cb);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distances() {
        assert_eq!(edit_distance("check", "check"), 0);
        assert_eq!(edit_distance("chek", "check"), 1);
        assert_eq!(edit_distance("fmt", "fix"), 2);
        assert_eq!(edit_distance("", "lsp"), 3);
    }

    #[test]
    fn suggestions() {
        let known = ["check", "explain", "fix", "fmt", "lsp"];
        assert_eq!(similar("chek", known.into_iter()), ["check"]);
        assert_eq!(similar("exp", known.into_iter()), ["explain"]);
        assert!(similar("serve", known.into_iter()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn command_names() {
        assert_eq!(
            command_name(Path::new("/x/skate-check")).as_deref(),
            Some("check")
        );
        assert_eq!(command_name(Path::new("/x/skate-check.d")), None);
        assert_eq!(command_name(Path::new("/x/skate")), None);
        assert_eq!(command_name(Path::new("/x/skate-")), None);
    }

    #[test]
    fn rejects_paths_as_command_names() {
        let programs = Programs::new(None, None);
        assert_eq!(programs.find("../evil"), None);
        assert_eq!(programs.find(""), None);
    }
}
