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
    /// The grants as `skate.toml` gives them, this profile's and the
    /// others', for [`Files::moved_to`].
    grants: FileGrants,
    others: Vec<FileGrants>,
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
            grants: grants.clone(),
            others: Vec::new(),
        }
    }

    /// The same grants with relative entries, and relative paths, starting
    /// at `directory` instead: a test's own folder.
    pub fn moved_to(&self, directory: &Path) -> Files {
        let mut files = Files::new(&self.grants, directory);
        files.profile.clone_from(&self.profile);
        for other in &self.others {
            files.elsewhere.extend(Files::new(other, directory).entries);
        }
        files.others.clone_from(&self.others);
        files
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
            files.others.push(other.files.clone());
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
    /// The running test's own folder, while a test runs on this thread.
    static TEST: RefCell<Option<TestFolder>> = const { RefCell::new(None) };
}

/// A test's working directory: a fresh, empty temporary folder, made
/// when the test first resolves a path, so a test that opens no file
/// leaves nothing to clean up or report.
#[derive(Default)]
struct TestFolder {
    /// The folder, once made, and the grants moved into it.
    made: Option<(PathBuf, Files)>,
}

/// From now until [`leave_test`], this thread's relative paths and
/// `[files]` entries start at a folder of the test's own.
pub(crate) fn enter_test() {
    TEST.with(|test| *test.borrow_mut() = Some(TestFolder::default()));
}

/// Ends the test [`enter_test`] began. Its folder, if it made one, is
/// removed, unless the test `failed`: then it's kept for a look, and its
/// path returned for the report.
pub(crate) fn leave_test(failed: bool) -> Option<PathBuf> {
    let (folder, _) = TEST.with(|test| test.borrow_mut().take())?.made?;
    if failed {
        return Some(folder);
    }
    // A folder that can't be removed is only left behind in the
    // temporary folder, which the system clears.
    let _ = std::fs::remove_dir_all(&folder);
    None
}

/// The running test's folder, if it has made one.
pub(crate) fn test_folder() -> Option<PathBuf> {
    TEST.with(|test| {
        test.borrow()
            .as_ref()?
            .made
            .as_ref()
            .map(|(folder, _)| folder.clone())
    })
}

/// The running test's folder, made now if it hasn't been, and the
/// grants moved into it; `None` outside a test.
fn test_files(base: &Files) -> Option<Files> {
    TEST.with(|test| {
        let mut test = test.borrow_mut();
        let folder = test.as_mut()?;
        if folder.made.is_none() {
            let made = tempfile::Builder::new()
                .prefix("skate-test-")
                .tempdir()
                .map(tempfile::TempDir::keep)
                .unwrap_or_else(|_| std::env::temp_dir().join("skate-test-unmade"));
            // Where it really is (on macOS the temporary folder is
            // behind a link), so a refusal and the report show one path.
            let made = std::fs::canonicalize(&made).unwrap_or(made);
            let files = base.moved_to(&made);
            // The layout a deployment has: every folder `[files]` lists
            // that starts here, empty (`uploads/`). One listed by an
            // absolute path is the machine's, not the test's.
            for entry in &files.entries {
                if entry.folder && entry.lexical.starts_with(&made) {
                    let _ = std::fs::create_dir_all(&entry.lexical);
                }
            }
            folder.made = Some((made, files));
        }
        folder.made.as_ref().map(|(_, files)| files.clone())
    })
}

/// Puts the file a test declared (`test(…, files = Map({ path:
/// embedFile(…) }), …)`) in its folder, before its body runs: the runner
/// does this, never the program, so it needs no grant, as a file a
/// deployment puts in place needs none. `path` must be relative and stay
/// inside the folder, and something the test's code may open, or the
/// declaration is a mistake: why, in words for the test's failure.
pub(crate) fn place_fixture(path: &str, contents: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let inside = !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    if inside && path.ends_with('/') {
        return Err(format!(
            "the test's file `{path}` ends in `/`, so it names a folder: name a file in it instead, since every folder `skate.toml`'s `[files]` lists is made for each test anyway"
        ));
    }
    if !inside {
        let suggestion = path
            .split('/')
            .filter(|p| !p.is_empty() && *p != "." && *p != "..")
            .collect::<Vec<_>>()
            .join("/");
        let suggestion = if suggestion.is_empty() {
            "photos/cat.png".to_string()
        } else {
            suggestion
        };
        return Err(format!(
            "the test's file `{path}` isn't a path inside its folder: write it relative to the folder, with no `/` at the start or end and no `.` or `..` part, such as `'{suggestion}'`"
        ));
    }
    let base = THREAD_FILES
        .with(|f| f.borrow().clone())
        .or_else(|| FILES.read().unwrap_or_else(|e| e.into_inner()).clone())
        .unwrap_or_default();
    let files = test_files(&base).ok_or_else(|| "a test's file outside a test".to_string())?;
    if let Err(Refused(why)) = check(path, Access::Read) {
        return Err(format!(
            "the test's file `{path}` could never be opened by the code it tests: {why}"
        ));
    }
    let target = files.directory.join(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("the test's file `{path}` couldn't be made: {e}"))?;
        // Nothing but folders this made, and those `[files]` lists, are
        // in a fresh folder, but say so rather than trust it.
        let real = std::fs::canonicalize(parent).unwrap_or_default();
        if !real.starts_with(&files.directory) {
            return Err(format!(
                "the test's file `{path}` would be made outside the test's folder, through a link"
            ));
        }
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&target)
        .and_then(|mut file| file.write_all(contents))
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!(
                "the test's file `{path}` is a folder `skate.toml`'s `[files]` lists, which every test starts with: name a file inside it instead"
            ),
            _ => format!("the test's file `{path}` couldn't be made: {e}"),
        })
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
    let base = THREAD_FILES
        .with(|f| f.borrow().clone())
        .or_else(|| FILES.read().unwrap_or_else(|e| e.into_inner()).clone())
        .unwrap_or_default();
    test_files(&base).unwrap_or(base)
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

/// The folder `text` names, for a program to start in: a folder
/// `[files]` lists (for reading or writing), or one inside it, checked
/// against the disk as [`path`] checks a file, with symbolic links
/// followed and the result still inside the entry. The folder, with no
/// link in it, or why not. A program can open whatever its user can, so
/// this governs where it starts, not what it reaches.
pub(crate) fn folder(text: &str) -> Result<PathBuf, String> {
    let asked = check_folder(text)?;
    let files = files();
    let listed = |entry: &Granted, at: &Path, path: &Path| entry.folder && path.starts_with(at);
    let resolved = resolve(&asked);
    if !files
        .entries
        .iter()
        .any(|entry| listed(entry, &entry.resolved, &resolved))
    {
        return Err(format!(
            "`{text}` is in a folder `[files]` lists, but a symbolic link leads out of it to `{}`: remove the link, or list that folder",
            resolved.display()
        ));
    }
    if !resolved.is_dir() {
        return Err(format!("`{text}` isn't a folder that exists"));
    }
    Ok(resolved)
}

/// The folder `text` names, for a program to start in, checked against
/// the grants as written, without touching the disk: the path it names,
/// joined onto the working directory, or why it's refused. [`folder`]
/// then checks it against the disk.
pub(crate) fn check_folder(text: &str) -> Result<PathBuf, String> {
    let files = files();
    if Path::new(text)
        .components()
        .any(|c| c == Component::ParentDir)
    {
        return Err(format!(
            "`{text}` has a `..` part, which a folder a program starts in can't have: write the path without it"
        ));
    }
    let asked = clean(&files.directory.join(text));
    let listed = |entry: &Granted, at: &Path, path: &Path| entry.folder && path.starts_with(at);
    if !files
        .entries
        .iter()
        .any(|entry| listed(entry, &entry.lexical, &asked))
    {
        let entry = format!("{}/", text.trim_end_matches('/'));
        return Err(if files.any {
            format!(
                "`{text}` isn't a folder `skate.toml`'s `[files]` lists, so a program may not start in it: add `'{entry}'` to `[files] read`, or to `write` if the program writes there"
            )
        } else {
            format!(
                "`{text}` isn't a folder `skate.toml`'s `[files]` lists, so a program may not start in it: add a `[files]` section with `read = ['{entry}']`"
            )
        });
    }
    Ok(asked)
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

/// What a file the program names is opened for: `FileReader.open`, or
/// `FileWriter.open` with its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    Read,
    /// A new file: one already there is refused, atomically (`O_EXCL`),
    /// so of two runs making the same name, one wins.
    Create,
    /// A hidden file beside the target, renamed over it when it's done.
    Replace,
    Append,
}

/// A file [`open`] opened, and for `'replace'`, where it goes.
pub(crate) struct Opened {
    pub file: std::fs::File,
    pub replacing: Option<Replacement>,
}

/// A `'replace'` under way: the hidden file being written, in the
/// target's own folder, so the two are on one filesystem and the rename
/// that ends it is atomic. A reader sees the old file or the whole new
/// one, never part, and of two replacers the last rename wins whole.
pub(crate) struct Replacement {
    temporary: PathBuf,
    target: PathBuf,
}

impl Replacement {
    /// Puts the written file in the target's place, by one rename. The
    /// temporary file is removed if that fails, so none is left behind.
    pub fn finish(self) -> std::io::Result<()> {
        let renamed = std::fs::rename(&self.temporary, &self.target);
        if renamed.is_err() {
            let _ = std::fs::remove_file(&self.temporary);
        }
        renamed
    }

    /// Throws the written file away, leaving the target as it was.
    pub fn abandon(self) {
        let _ = std::fs::remove_file(&self.temporary);
    }
}

/// Opens the file `text` names, as the program wrote it: the one place a
/// file the program reads or writes through a stream is opened. Checked
/// against the grants and the disk as [`path`] checks it, then opened
/// with `O_NOFOLLOW` on the path it found, as [`read`] does. A file made
/// here is readable and writable by its owner only. The reason it can't
/// be, in words for an `OpenError`.
pub(crate) fn open(text: &str, opening: Opening) -> Result<Opened, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let access = match opening {
        Opening::Read => Access::Read,
        Opening::Create | Opening::Replace | Opening::Append => Access::Write,
    };
    writable(text, access, "write")?;
    let (resolved, _) = path(text, access).map_err(|r| r.0)?;
    let mut options = std::fs::OpenOptions::new();
    options.custom_flags(libc::O_NOFOLLOW).mode(0o600);
    let mut replacing = None;
    let opened = match opening {
        Opening::Read => options.read(true).open(&resolved),
        Opening::Create => options.write(true).create_new(true).open(&resolved),
        Opening::Append => options.append(true).create(true).open(&resolved),
        Opening::Replace => {
            // A folder can't be replaced by a file: said now, rather than
            // by the rename at the end, after everything was written.
            if resolved.is_dir() {
                return Err(folder_reason());
            }
            let (Some(folder), Some(name)) = (resolved.parent(), resolved.file_name()) else {
                return Err(folder_reason());
            };
            let name = name.to_string_lossy();
            // A name no other writer has: `create_new` refuses a taken
            // one, so a clash only means trying another.
            let mut made = Err(std::io::Error::other(
                "no name for its temporary file was free",
            ));
            for _ in 0..8 {
                let temporary = folder.join(format!(".{name}.{}.replacing", unique()));
                match options.write(true).create_new(true).open(&temporary) {
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => {
                        made = Err(e);
                        break;
                    }
                    Ok(file) => {
                        replacing = Some(Replacement {
                            temporary,
                            target: resolved.clone(),
                        });
                        made = Ok(file);
                        break;
                    }
                }
            }
            made
        }
    };
    let file = opened.map_err(|e| os_reason(text, access, &e))?;
    // A folder opens for reading on Unix; it fails at the first read.
    if file.metadata().is_ok_and(|m| m.is_dir()) {
        return Err(folder_reason());
    }
    Ok(Opened { file, replacing })
}

/// Sixteen random hexadecimal digits, for a temporary file's name.
fn unique() -> String {
    let mut random = [0u8; 8];
    if aws_lc_rs::rand::fill(&mut random).is_err() {
        // The clock and a counter, should the generator fail: unique
        // enough, since `create_new` catches a clash.
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        random = (now ^ count.rotate_left(40)).to_le_bytes();
    }
    random.iter().map(|b| format!("{b:02x}")).collect()
}

/// Removes the file `text` names, which must be allowed for writing,
/// checked as [`open`] checks it: the one place a file is removed. A
/// symbolic link at its last part is removed itself, never what it
/// points at.
pub(crate) fn remove(text: &str) -> Result<(), String> {
    writable(text, Access::Write, "remove")?;
    let (resolved, _) = path(text, Access::Write).map_err(|r| r.0)?;
    let files = files();
    let asked = clean(&files.directory.join(text));
    let target = match (asked.parent(), asked.file_name()) {
        (Some(parent), Some(name)) => resolve(parent).join(name),
        _ => resolved,
    };
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() => return Err(folder_reason()),
        Ok(_) => {}
        Err(e) => return Err(os_reason(text, Access::Read, &e)),
    }
    std::fs::remove_file(&target).map_err(|e| os_reason(text, Access::Write, &e))
}

/// Refuses a path the grants allow only for reading, when it's asked
/// for `Write`: the line that would allow it, for the program to `verb`
/// it.
fn writable(text: &str, access: Access, verb: &str) -> Result<(), String> {
    if access != Access::Write {
        return Ok(());
    }
    let (_, allowed) = check(text, Access::Write).map_err(|r| r.0)?;
    if allowed == Access::Write {
        return Ok(());
    }
    let listed = if Path::new(text).is_absolute() {
        text.to_string()
    } else {
        text.trim_start_matches("./").to_string()
    };
    Err(format!(
        "`{text}` is in `skate.toml`'s `[files] read`, so the program may read it but not {verb} it: add `'{listed}'` to `[files] write`"
    ))
}

fn folder_reason() -> String {
    "it's a folder, and only a file can be opened or removed".to_string()
}

/// What the operating system said, in words for the program's error.
fn os_reason(text: &str, access: Access, error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound if access == Access::Write => {
            match Path::new(text)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                Some(folder) => format!(
                    "there's no folder `{}` to put it in: make the folder first",
                    folder.display()
                ),
                None => "there's no folder to put it in".to_string(),
            }
        }
        ErrorKind::NotFound => "there's no such file".to_string(),
        // Only `'create'` refuses a file that's there.
        ErrorKind::AlreadyExists => {
            "it already exists: choose another name, or open it with `'replace'` to write over it"
                .to_string()
        }
        ErrorKind::PermissionDenied => format!(
            "the operating system doesn't let this process {} it ({error})",
            access.key()
        ),
        ErrorKind::IsADirectory => folder_reason(),
        _ => error.to_string(),
    }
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

    /// A file under `read` only opens for reading, and is refused for
    /// writing or removing with the line that would allow it; one under
    /// `write` opens either way. A new file is its owner's only.
    #[test]
    fn a_file_under_read_only_is_refused_for_writing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = granted(&["notes.txt"], &["out.txt"]);
        std::fs::write(dir.path().join("notes.txt"), "kept").expect("a file");
        assert!(open("notes.txt", Opening::Read).is_ok());
        for (refused, verb) in [
            (open("notes.txt", Opening::Create).err(), "write"),
            (open("notes.txt", Opening::Replace).err(), "write"),
            (open("notes.txt", Opening::Append).err(), "write"),
            (remove("notes.txt").err(), "remove"),
        ] {
            assert_eq!(
                refused.as_deref(),
                Some(
                    format!("`notes.txt` is in `skate.toml`'s `[files] read`, so the program may read it but not {verb} it: add `'notes.txt'` to `[files] write`")
                        .as_str()
                )
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("notes.txt")).expect("still there"),
            "kept"
        );
        open("out.txt", Opening::Create).expect("made");
        let mode = std::fs::metadata(dir.path().join("out.txt"))
            .expect("made")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(open("out.txt", Opening::Read).is_ok());
    }

    /// What the operating system said, in words: a missing file, a
    /// missing folder to write into, a folder where a file was meant.
    #[test]
    fn a_failed_open_or_removal_says_why() {
        let dir = granted(&[], &["missing.txt", "uploads/", "folder"]);
        std::fs::create_dir(dir.path().join("folder")).expect("a folder");
        assert_eq!(
            open("missing.txt", Opening::Read).err().as_deref(),
            Some("there's no such file")
        );
        for mode in [Opening::Create, Opening::Replace, Opening::Append] {
            assert_eq!(
                open("uploads/a.png", mode).err().as_deref(),
                Some("there's no folder `uploads` to put it in: make the folder first"),
                "{mode:?}"
            );
        }
        assert_eq!(
            remove("missing.txt").err().as_deref(),
            Some("there's no such file")
        );
        for refused in [
            open("folder", Opening::Read).err(),
            open("folder", Opening::Append).err(),
            open("folder", Opening::Replace).err(),
            remove("folder").err(),
        ] {
            assert_eq!(
                refused.as_deref(),
                Some("it's a folder, and only a file can be opened or removed")
            );
        }
    }

    /// Removing a symbolic link inside the grant removes the link, never
    /// the file it points at; a file is gone once removed.
    #[test]
    fn removing_a_link_removes_the_link() {
        let dir = granted(&[], &["data/"]);
        std::fs::create_dir(dir.path().join("data")).expect("data/");
        std::fs::write(dir.path().join("data/real.txt"), "real").expect("a file");
        std::os::unix::fs::symlink(
            dir.path().join("data/real.txt"),
            dir.path().join("data/link.txt"),
        )
        .expect("a link");
        remove("data/link.txt").expect("removed");
        assert!(std::fs::symlink_metadata(dir.path().join("data/link.txt")).is_err());
        assert!(dir.path().join("data/real.txt").exists());
        remove("data/real.txt").expect("removed");
        assert!(!dir.path().join("data/real.txt").exists());
    }

    /// In a test, relative paths and relative entries start at a folder
    /// of the test's own, made when first needed and removed afterwards;
    /// a failed test's is kept. An absolute entry stays where it was.
    #[test]
    fn a_test_resolves_paths_in_a_folder_of_its_own() {
        let dir = granted(&[], &["a.txt"]);
        enter_test();
        assert_eq!(test_folder(), None);
        let (inside, _) = check("a.txt", Access::Write).expect("granted");
        let folder = test_folder().expect("made when first needed");
        assert_eq!(inside, folder.join("a.txt"));
        assert!(!inside.starts_with(dir.path()));
        std::fs::write(&inside, "mine").expect("written");
        assert_eq!(leave_test(false), None);
        assert!(!folder.exists());
        enter_test();
        let (again, _) = check("a.txt", Access::Write).expect("granted");
        assert_ne!(again, inside, "a fresh folder each test");
        let kept = test_folder().expect("made");
        assert_eq!(leave_test(true), Some(kept.clone()));
        assert!(kept.exists());
        std::fs::remove_dir_all(kept).expect("cleaned up");
        // Outside a test, the working directory is the profile's again.
        let (outside, _) = check("a.txt", Access::Write).expect("granted");
        assert_eq!(outside, dir.path().join("a.txt"));
    }

    /// A test's folder holds every relative folder `[files]` lists, read
    /// or write, nested ones too, and empty; an absolute one is the
    /// machine's and isn't made. A declared file is placed under the
    /// read-only grant, and still can't be written by the program.
    #[test]
    fn a_test_folder_has_the_listed_folders_and_its_files() {
        let outside = tempfile::tempdir().expect("a folder");
        let absolute = outside.path().join("elsewhere");
        let absolute = format!("{}/", absolute.display());
        let _dir = granted(&["photos/"], &["uploads/2026/11/", "notes.txt", &absolute]);
        enter_test();
        place_fixture("photos/cat.png", b"\x89PNG\xff\x00").expect("placed");
        let folder = test_folder().expect("made");
        for made in ["photos", "uploads/2026/11"] {
            let made = folder.join(made);
            assert!(made.is_dir(), "{}", made.display());
        }
        assert_eq!(
            std::fs::read_dir(folder.join("uploads/2026/11"))
                .expect("made")
                .count(),
            0
        );
        assert!(!folder.join("notes.txt").exists());
        assert!(!outside.path().join("elsewhere").exists());
        assert_eq!(
            std::fs::read(folder.join("photos/cat.png")).expect("placed"),
            b"\x89PNG\xff\x00"
        );
        assert!(open("photos/cat.png", Opening::Replace).is_err());
        assert_eq!(leave_test(false), None);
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
