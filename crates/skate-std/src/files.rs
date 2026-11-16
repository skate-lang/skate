//! The one place a native turns a path the program chose into one it may
//! open: `skate.toml`'s `[files]`, checked. No other file in this crate
//! opens a file or a socket by path (clippy's `disallowed-methods`,
//! configured for this crate, refuses it), so a native can't forget.
//!
//! The host gives the profile's grants with [`set_files`] before running
//! anything; with none given, nothing may be opened. A relative path
//! starts at the profile's working directory, never the process's.

// The one file allowed what `clippy.toml` refuses everywhere else.
#![allow(clippy::disallowed_methods)]

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

use skate_config::{FileEntry, FileGrants};

/// What a path is opened for. `Write` includes reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    Read,
    Write,
}

impl Access {
    fn key(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Write => "write",
        }
    }
}

/// A profile's `[files]`, resolved for the working directory it runs in.
#[derive(Debug, Clone, Default)]
pub struct Files {
    directory: PathBuf,
    entries: Vec<Granted>,
    /// Whether the file has a `[files]` section at all, for the message.
    any: bool,
    /// The profile these are, when the host said: a refusal names it.
    profile: Option<String>,
    /// The other profiles' entries, for a refusal to say a path is
    /// listed for one of them but not for this one.
    elsewhere: Vec<Granted>,
}

#[derive(Debug, Clone)]
struct Granted {
    /// As written in `skate.toml`.
    text: String,
    access: Access,
    folder: bool,
    /// Joined onto the working directory, as written.
    lexical: PathBuf,
    /// With the symbolic links in what exists followed: where it really
    /// is (on macOS `/var` is a link, so an entry there is only found
    /// through this).
    resolved: PathBuf,
}

impl Files {
    /// The grants of `grants`, relative entries starting at `directory`.
    pub fn new(grants: &FileGrants, directory: &Path) -> Files {
        let granted = |entry: &FileEntry, access: Access| {
            let lexical = clean(&directory.join(&entry.path));
            Granted {
                text: entry.text(),
                access,
                folder: entry.folder,
                resolved: resolve(&lexical),
                lexical,
            }
        };
        let mut entries: Vec<Granted> = grants
            .write
            .iter()
            .map(|e| granted(e, Access::Write))
            .collect();
        entries.extend(grants.read.iter().map(|e| granted(e, Access::Read)));
        Files {
            directory: directory.to_path_buf(),
            any: !entries.is_empty(),
            entries,
            profile: None,
            elsewhere: Vec::new(),
        }
    }

    /// The grants of `profile`, one of `config`'s, as [`Files::new`]
    /// gives them, knowing the other profiles' too: a path one of them
    /// lists and this one doesn't is refused naming this profile, so the
    /// fix goes in the right list. Their entries start at `directory`
    /// too, as `skate check` reads them (E0719).
    pub fn of_profile(
        config: &skate_config::Config,
        profile: &skate_config::Profile,
        directory: &Path,
    ) -> Files {
        let mut files = Files::new(&profile.files, directory);
        files.profile = Some(profile.name.clone());
        for other in config.profiles.iter().filter(|p| p.name != profile.name) {
            files
                .elsewhere
                .extend(Files::new(&other.files, directory).entries);
        }
        files
    }

    /// The working directory relative paths start at.
    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

static FILES: RwLock<Option<Files>> = RwLock::new(None);

thread_local! {
    static THREAD_FILES: RefCell<Option<Files>> = const { RefCell::new(None) };
}

/// What this process's programs may open. A server runs under one
/// profile, so this is set once, before the program runs; `thread` sets
/// them for this thread only, for a runner whose threads run projects
/// with lists of their own.
pub fn set_files(files: Files, thread: bool) {
    if thread {
        THREAD_FILES.with(|f| *f.borrow_mut() = Some(files));
    } else {
        *FILES.write().unwrap_or_else(|e| e.into_inner()) = Some(files);
    }
}

fn files() -> Files {
    THREAD_FILES
        .with(|f| f.borrow().clone())
        .or_else(|| FILES.read().unwrap_or_else(|e| e.into_inner()).clone())
        .unwrap_or_default()
}

/// Why a path can't be opened, in words for the program's error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

/// `text` as the program wrote it, checked against the grants without
/// touching the disk (`Database.configure` does no I/O): the absolute
/// path it names and the most it may be opened for, or why not. `wanted`
/// is what it's opened for when nothing less will do; a path allowed
/// only for reading, asked for `Write` by a database, comes back as
/// `Read`, for the database to open read-only.
pub fn check(text: &str, wanted: Access) -> Result<(PathBuf, Access), Refused> {
    let files = files();
    if Path::new(text)
        .components()
        .any(|c| c == Component::ParentDir)
    {
        return Err(Refused(format!(
            "`{text}` has a `..` part, which a path the program opens can't have: write the path without it"
        )));
    }
    let asked = clean(&files.directory.join(text));
    let best = files
        .entries
        .iter()
        .filter(|entry| covers(&entry.lexical, entry.folder, &asked))
        .map(|entry| entry.access)
        .max();
    match best {
        Some(access) => Ok((asked, access)),
        None => Err(not_listed(&files, text, wanted)),
    }
}

/// `text` checked as [`check`] does, then against the disk: symbolic
/// links in what exists followed, and the result still inside the entry
/// that allowed it; the capitals as stored. The path to open, which has
/// no symbolic link in it, or why not.
pub fn path(text: &str, wanted: Access) -> Result<(PathBuf, Access), Refused> {
    let (asked, access) = check(text, wanted)?;
    let files = files();
    if let Some(stored) = misspelt(&files.directory, text) {
        return Err(Refused(format!(
            "`{text}` is stored as `{stored}`: write it with the same capitals, since they are different files on other computers"
        )));
    }
    let resolved = resolve(&asked);
    let inside = files
        .entries
        .iter()
        .any(|entry| entry.access >= access && covers(&entry.resolved, entry.folder, &resolved));
    if !inside {
        let by = files
            .entries
            .iter()
            .find(|entry| covers(&entry.lexical, entry.folder, &asked))
            .map_or_else(String::new, |entry| entry.text.clone());
        return Err(Refused(format!(
            "`{text}` is allowed by `'{by}'` in `skate.toml`'s `[files] {}`, but a symbolic link leads out of it to `{}`: remove the link, or add `'{}'` to `[files] {}`",
            access.key(),
            resolved.display(),
            resolved.display(),
            access.key()
        )));
    }
    Ok((resolved, access))
}

/// Opens the SQLite database at `path`, which [`path`] returned: the one
/// place a database file is opened.
pub(crate) fn open_database(
    path: &Path,
    flags: rusqlite::OpenFlags,
) -> rusqlite::Result<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(path, flags)
}

/// Whether `path` is a folder, for saying why a database couldn't be
/// opened: it looks at the folder, never inside it.
pub(crate) fn is_folder(path: &Path) -> bool {
    path.is_dir()
}

/// The bytes of the file `text` names, which [`check`] allowed for
/// reading: the one place a file the program named is read. Checked
/// again against the disk as [`path`] checks it, then opened with
/// `O_NOFOLLOW` on the path it found, which has no link in it, so a link
/// swapped in at the last part after the check fails the read rather
/// than redirecting it.
pub(crate) fn read(text: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let (resolved, _) = path(text, Access::Read).map_err(|r| r.0)?;
    let mut bytes = Vec::new();
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&resolved)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map_err(|e| format!("`{}` can't be read: {e}", resolved.display()))?;
    Ok(bytes)
}

/// The Unix socket `text` names, which [`check`] allowed for writing
/// (connecting to a socket needs write permission on it), checked again
/// against the disk as [`path`] checks a file: the path to connect to,
/// with no link in it, or why not. A link that stays inside the grant is
/// followed, so the socket can only be reached by its own name: one
/// whose link leads to another name is refused.
///
/// Connecting follows links and has no `O_NOFOLLOW`, so a link swapped
/// in between the check and the connection isn't caught here; only
/// another process with write access to the folder could swap one in.
pub(crate) fn socket(text: &str) -> Result<PathBuf, String> {
    let (resolved, _) = path(text, Access::Write).map_err(|r| r.0)?;
    if resolved.file_name() != Path::new(text).file_name() {
        return Err(format!(
            "the socket `{text}` is a symbolic link to `{}`, which isn't a socket's name the server uses: connect to the socket's own folder instead",
            resolved.display()
        ));
    }
    Ok(resolved)
}

/// Connects to the Unix socket `text` names, by the path [`socket`]
/// checked: the gate's refusal, or the connection's own outcome.
pub(crate) fn connect_socket(
    text: &str,
) -> Result<std::io::Result<std::os::unix::net::UnixStream>, String> {
    let resolved = socket(text)?;
    Ok(std::os::unix::net::UnixStream::connect(resolved))
}

/// The refusal for a path no entry allows.
fn not_listed(files: &Files, text: &str, wanted: Access) -> Refused {
    let key = wanted.key();
    let open = match wanted {
        Access::Read => "read",
        Access::Write => "open",
    };
    let listed = if Path::new(text).is_absolute() {
        text.to_string()
    } else {
        text.trim_start_matches("./").to_string()
    };
    let asked = clean(&files.directory.join(text));
    let other = files
        .elsewhere
        .iter()
        .find(|entry| covers(&entry.lexical, entry.folder, &asked));
    if let (Some(profile), Some(other)) = (&files.profile, other) {
        let other_key = other.access.key();
        return Refused(format!(
            "`{text}` isn't in `skate.toml`'s `[files] {key}` for the `{profile}` profile, so the program may not {open} it there: add `'{}'` to `[files] {other_key}`, or to `[profiles.{profile}.files] {other_key}`",
            other.text
        ));
    }
    Refused(if files.any {
        format!(
            "`{text}` isn't in `skate.toml`'s `[files] {key}`, so the program may not {open} it: add `'{listed}'` there"
        )
    } else {
        format!(
            "`{text}` isn't in `skate.toml`'s `[files] {key}`, so the program may not {open} it: add a `[files]` section with `{key} = ['{listed}']`"
        )
    })
}

/// Whether an entry at `entry` (a folder or one file) covers `path`, by
/// whole components: `uploads/` never covers `uploads2/`, and a folder
/// covers what's in it, not itself.
fn covers(entry: &Path, folder: bool, path: &Path) -> bool {
    if folder {
        path != entry && path.starts_with(entry)
    } else {
        path == entry
    }
}

/// `path` with its `.` parts dropped (a `..` was refused before).
fn clean(path: &Path) -> PathBuf {
    path.components()
        .filter(|c| *c != Component::CurDir)
        .collect()
}

/// `path` with the symbolic links in the part that exists followed, and
/// the rest, a file about to be made, kept as written.
fn resolve(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(&existing) {
            let mut out = real;
            out.extend(rest.iter().rev());
            return out;
        }
        match (existing.file_name().map(PathBuf::from), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// The spelling stored on disk of the first part of `text` (from the
/// working directory) whose capitals differ from it, on a computer that
/// would open it anyway; `None` when every part that exists is written
/// as it's stored.
fn misspelt(directory: &Path, text: &str) -> Option<String> {
    let mut at = if Path::new(text).is_absolute() {
        PathBuf::from("/")
    } else {
        directory.to_path_buf()
    };
    let mut written = PathBuf::new();
    for part in Path::new(text).components() {
        let Component::Normal(name) = part else {
            if part == Component::RootDir {
                written.push("/");
            }
            continue;
        };
        let names: Vec<_> = std::fs::read_dir(&at)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect();
        if names.iter().any(|n| n == name) {
            written.push(name);
            at.push(name);
            continue;
        }
        let wanted = name.to_string_lossy().to_lowercase();
        let stored = names
            .iter()
            .find(|n| n.to_string_lossy().to_lowercase() == wanted)?;
        written.push(stored);
        return Some(written.display().to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use skate_config::FileEntry;

    fn entry(text: &str) -> FileEntry {
        FileEntry {
            path: text.trim_end_matches('/').to_string(),
            folder: text.ends_with('/'),
            at: 0..0,
        }
    }

    /// A temporary working directory with `[files]` granted in it, set
    /// for this thread.
    fn granted(read: &[&str], write: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a folder");
        let grants = FileGrants {
            read: read.iter().map(|t| entry(t)).collect(),
            write: write.iter().map(|t| entry(t)).collect(),
        };
        set_files(Files::new(&grants, dir.path()), true);
        dir
    }

    fn says(result: Result<(PathBuf, Access), Refused>) -> String {
        match result {
            Ok((_, access)) => format!("{access:?}"),
            Err(Refused(why)) => why,
        }
    }

    /// Clippy refuses every other way to open a file in this crate; with
    /// the list gone, a native could open one directly and still build.
    #[test]
    fn opening_a_file_elsewhere_in_this_crate_is_refused() {
        let rules = include_str!("../clippy.toml");
        for path in [
            "std::fs::read",
            "std::fs::write",
            "std::fs::File::open",
            "std::fs::OpenOptions::open",
            "rusqlite::Connection::open_with_flags",
            "std::os::unix::net::UnixStream::connect",
        ] {
            assert!(rules.contains(&format!("path = \"{path}\"")), "{path}");
        }
    }

    /// Rule 1 and the lexical half of 4: a relative path starts at the
    /// working directory, and an entry covers what it names by whole
    /// components; a folder covers what's in it, at any depth.
    #[test]
    fn an_entry_covers_its_file_or_what_is_in_its_folder() {
        let _dir = granted(&["templates/"], &["guestbook.sqlite", "uploads/"]);
        assert_eq!(says(check("guestbook.sqlite", Access::Write)), "Write");
        assert_eq!(says(check("./guestbook.sqlite", Access::Write)), "Write");
        assert_eq!(says(check("uploads/a/b/c.png", Access::Write)), "Write");
        assert_eq!(says(check("templates/home.html", Access::Read)), "Read");
        // A database asks for `Write` and is told it may only read.
        assert_eq!(says(check("templates/x.sqlite", Access::Write)), "Read");
        for refused in [
            "uploads2/x.png",
            "uploads",
            "guestbook.sqlite2",
            "other.sqlite",
        ] {
            assert!(
                says(check(refused, Access::Write))
                    .contains("isn't in `skate.toml`'s `[files] write`"),
                "{refused}"
            );
        }
        assert_eq!(
            says(check("other.sqlite", Access::Write)),
            "`other.sqlite` isn't in `skate.toml`'s `[files] write`, so the program may not open it: add `'other.sqlite'` there"
        );
    }

    /// With no `[files]` at all, the message says to add the section.
    #[test]
    fn with_no_section_nothing_is_allowed() {
        let _dir = granted(&[], &[]);
        assert_eq!(
            says(check("guestbook.sqlite", Access::Write)),
            "`guestbook.sqlite` isn't in `skate.toml`'s `[files] write`, so the program may not open it: add a `[files]` section with `write = ['guestbook.sqlite']`"
        );
    }

    /// A path another profile lists and this one doesn't is refused
    /// naming this profile, with both places its entry could go; one no
    /// profile lists gets the plain message, and one this profile lists
    /// is allowed.
    #[test]
    fn a_path_listed_for_another_profile_names_this_one() {
        let dir = tempfile::tempdir().expect("a folder");
        let read = skate_config::read_text(&format!(
            "[project]\nskate = '{}'\n\n[files]\nwrite = ['guestbook.sqlite']\n\n[profiles.development.files]\nwrite = ['scratch/']\n",
            skate_config::toolchain()
        ));
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        let profile = |name: &str| read.config.profile(name).expect("a profile").clone();
        let production = profile("production");
        set_files(
            Files::of_profile(&read.config, &production, dir.path()),
            true,
        );
        assert_eq!(
            says(check("scratch/import.sqlite", Access::Write)),
            "`scratch/import.sqlite` isn't in `skate.toml`'s `[files] write` for the `production` profile, so the program may not open it there: add `'scratch/'` to `[files] write`, or to `[profiles.production.files] write`"
        );
        assert_eq!(
            says(check("other.sqlite", Access::Write)),
            "`other.sqlite` isn't in `skate.toml`'s `[files] write`, so the program may not open it: add `'other.sqlite'` there"
        );
        assert_eq!(says(check("guestbook.sqlite", Access::Write)), "Write");
        let development = profile("development");
        set_files(
            Files::of_profile(&read.config, &development, dir.path()),
            true,
        );
        assert_eq!(says(check("scratch/import.sqlite", Access::Write)), "Write");
    }

    /// Rule 2: `..` is refused, not interpreted, even where it would land
    /// inside a grant.
    #[test]
    fn a_dot_dot_part_is_refused() {
        let _dir = granted(&[], &["uploads/"]);
        assert_eq!(
            says(check("uploads/../uploads/x.png", Access::Write)),
            "`uploads/../uploads/x.png` has a `..` part, which a path the program opens can't have: write the path without it"
        );
    }

    /// Rules 3 to 5: a link inside a grant that stays inside is fine; one
    /// that leads out is refused with where it leads, though the path as
    /// written is listed.
    #[test]
    fn a_link_out_of_a_grant_is_refused() {
        let dir = granted(&[], &["uploads/"]);
        let outside = tempfile::tempdir().expect("another folder");
        std::fs::create_dir(dir.path().join("uploads")).expect("uploads/");
        std::fs::create_dir(dir.path().join("uploads/inner")).expect("inner/");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("uploads/out")).expect("a link");
        std::os::unix::fs::symlink(
            dir.path().join("uploads/inner"),
            dir.path().join("uploads/within"),
        )
        .expect("a link");
        assert_eq!(
            says(path("uploads/within/a.sqlite", Access::Write)),
            "Write"
        );
        assert_eq!(
            says(path("uploads/new/deep/a.sqlite", Access::Write)),
            "Write"
        );
        let refused = says(path("uploads/out/a.sqlite", Access::Write));
        assert!(
            refused.starts_with("`uploads/out/a.sqlite` is allowed by `'uploads/'` in `skate.toml`'s `[files] write`, but a symbolic link leads out of it to `"),
            "{refused}"
        );
        assert!(!outside.path().join("a.sqlite").exists());
    }

    /// Rule 6: capitals must match what's stored, on every computer. On
    /// a case-sensitive disk the other spelling is another, missing file,
    /// so this only bites where the disk would have opened it.
    #[test]
    fn other_capitals_are_refused_naming_the_stored_spelling() {
        let dir = granted(&[], &["data/"]);
        std::fs::create_dir(dir.path().join("data")).expect("data/");
        std::fs::write(dir.path().join("data/guestbook.sqlite"), "").expect("a file");
        assert_eq!(says(path("data/guestbook.sqlite", Access::Write)), "Write");
        let other = dir.path().join("data/Guestbook.sqlite");
        if other.exists() {
            assert_eq!(
                says(path("data/Guestbook.sqlite", Access::Write)),
                "`data/Guestbook.sqlite` is stored as `data/guestbook.sqlite`: write it with the same capitals, since they are different files on other computers"
            );
        }
    }
}
