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

use skate_config::{FileEntry, FileGrants, folder_holds, hidden_part};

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
    /// Each declared script's own entries, by the script's name, for a
    /// refusal to say that a script's table lists the path, which
    /// applies only from that script's `main` on.
    scripts: Vec<(String, FileGrants)>,
    /// When no project claims the program: a refusal says so, rather
    /// than offering a `[files]` line it has no `skate.toml` to add to.
    unclaimed: Option<Unclaimed>,
}

/// A program no project claims (a file in no project's `source`, run on
/// its own), for a refusal to say why it may open no file and how to
/// let it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unclaimed {
    /// The program's file, as the command line named it.
    pub file: String,
    /// The nearest `skate.toml` above the file and that project's source
    /// folder (ending in `/`), as paths from the shell's folder, when
    /// there is one.
    pub nearest: Option<(String, String)>,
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
            scripts: Vec::new(),
            unclaimed: None,
        }
    }

    /// Marks these as the grants of a program no project claims, which
    /// has none: each refusal says how to give it a project instead.
    pub fn set_unclaimed(&mut self, unclaimed: Unclaimed) {
        self.unclaimed = Some(unclaimed);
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
        files.scripts.clone_from(&self.scripts);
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
        files.scripts = config
            .scripts
            .iter()
            .map(|script| (script.name.clone(), script.files.clone()))
            .collect();
        files
    }

    /// The declared script whose own `[scripts.<name>.files]` entry
    /// holds `asked`, as `holds` judges an entry, with that entry: the
    /// first in `skate.toml`'s order.
    fn find_script_grant(&self, holds: impl Fn(&Granted) -> bool) -> Option<(&str, Granted)> {
        self.scripts.iter().find_map(|(name, grants)| {
            Files::new(grants, &self.directory)
                .entries
                .into_iter()
                .find(&holds)
                .map(|entry| (name.as_str(), entry))
        })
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
    /// The temporary folders the thread's current request, script or
    /// test made, removed when it's done ([`remove_temporary_folders`]).
    static TEMPORARY: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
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

/// Which kind of trouble a file operation met, for a program to answer
/// each differently: a `FileError`'s `problem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    /// There's no such file or folder, or for a writer, no folder to
    /// put it in.
    Missing,
    /// `'create'` found a file already there.
    Exists,
    /// `[files]` doesn't allow it, or the path can't go through the check
    /// at all: a `..` part, a link out of its grant, other capitals than
    /// the disk's.
    NotAllowed,
    /// Anything else: a folder where a file was meant, or what the
    /// operating system said.
    Other,
}

impl Problem {
    /// As the program reads it: `'missing'`.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Problem::Missing => "missing",
            Problem::Exists => "exists",
            Problem::NotAllowed => "notAllowed",
            Problem::Other => "other",
        }
    }
}

/// Why a file couldn't be opened, removed or listed: its kind, and the
/// words for the program's error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub problem: Problem,
    pub reason: String,
}

impl Failure {
    fn new(problem: Problem, reason: impl Into<String>) -> Failure {
        Failure {
            problem,
            reason: reason.into(),
        }
    }

    fn not_allowed(reason: impl Into<String>) -> Failure {
        Failure::new(Problem::NotAllowed, reason)
    }
}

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
    let listed = |entry: &Granted, at: &Path, path: &Path| entry.folder && folder_holds(at, path);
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
    let listed = |entry: &Granted, at: &Path, path: &Path| entry.folder && folder_holds(at, path);
    if !files
        .entries
        .iter()
        .any(|entry| listed(entry, &entry.lexical, &asked))
    {
        let entry = format!("{}/", text.trim_end_matches('/'));
        if let Some(refusal) = refuse_unclaimed(
            &files,
            &format!("start a program in `{text}`"),
            &entry,
            Access::Read,
        ) {
            return Err(refusal);
        }
        if let Some(refusal) = refuse_hidden(
            &files,
            text,
            &asked,
            Access::Read,
            "start a program in",
            true,
        ) {
            return Err(refusal);
        }
        if let Some((script, granted)) =
            files.find_script_grant(|granted| listed(granted, &granted.lexical, &asked))
        {
            return Err(refuse_script_only(
                &format!(
                    "`{text}` isn't a folder `skate.toml`'s `[files]` lists, so a program may not start in it"
                ),
                script,
                &granted,
                &entry,
            ));
        }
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
/// here is readable and writable by its owner only. Why it can't be,
/// for a `FileError`.
pub(crate) fn open(text: &str, opening: Opening) -> Result<Opened, Failure> {
    use std::os::unix::fs::OpenOptionsExt;
    let access = match opening {
        Opening::Read => Access::Read,
        Opening::Create | Opening::Replace | Opening::Append => Access::Write,
    };
    writable(text, access, "write").map_err(Failure::not_allowed)?;
    let (resolved, _) = path(text, access).map_err(|r| Failure::not_allowed(r.0))?;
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
                return Err(folder_failure());
            }
            let (Some(folder), Some(name)) = (resolved.parent(), resolved.file_name()) else {
                return Err(folder_failure());
            };
            let name = name.to_string_lossy();
            // A name no other writer has: `create_new` refuses a taken
            // one, so a clash only means trying another.
            let mut made = Err(std::io::Error::other(
                "every name tried for its temporary file was taken",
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
    let file = opened.map_err(|e| os_failure(text, access, &e))?;
    // A folder opens for reading on Unix; it fails at the first read.
    if file.metadata().is_ok_and(|m| m.is_dir()) {
        return Err(folder_failure());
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
///
/// A folder goes when it's empty, and with `recursive`, with everything
/// in it. It must be inside a folder entry: a file entry never lets a
/// folder be removed, and the folder an entry names is never removed,
/// since the deployment put it there. A symbolic link is never followed
/// at any depth: the removal works relative to each open folder, with
/// no link followed (the standard library's `remove_dir_all`, safe from
/// a link swapped in while it runs on every system Skate builds for).
pub(crate) fn remove(text: &str, recursive: bool) -> Result<(), Failure> {
    let files = files();
    let place = unfollowed(&files, text, "remove")?;
    match std::fs::symlink_metadata(&place.target) {
        Ok(meta) if meta.is_dir() => {
            if !place.in_folder {
                return Err(file_entry_folder(text, "removed"));
            }
            let removed = if recursive {
                std::fs::remove_dir_all(&place.target)
            } else {
                std::fs::remove_dir(&place.target)
            };
            removed.map_err(|e| match e.kind() {
                std::io::ErrorKind::DirectoryNotEmpty => Failure::new(
                    Problem::Other,
                    format!(
                        "the folder isn't empty: to remove it and everything in it, write `File.remove('{text}', recursive = true)`"
                    ),
                ),
                _ => os_failure(text, Access::Write, &e),
            })
        }
        Ok(_) => {
            std::fs::remove_file(&place.target).map_err(|e| os_failure(text, Access::Write, &e))
        }
        Err(e) => Err(os_failure(text, Access::Read, &e)),
    }
}

/// Where a path the program `verb`s itself (removes, moves) is, with the
/// links in the folder it's in followed and its last part as it is, so a
/// link there is what's acted on, never what it leads to; checked as
/// [`open`] checks a path for writing. The folder an entry names is
/// refused: the deployment put it there.
struct Place {
    target: PathBuf,
    /// Whether a folder entry holds it, which a folder there needs: a
    /// file entry never lets a folder be removed or moved.
    in_folder: bool,
}

fn unfollowed(files: &Files, text: &str, verb: &str) -> Result<Place, Failure> {
    refuse_dot_dot(text)?;
    let asked = clean(&files.directory.join(text));
    if let Some(entry) = files
        .entries
        .iter()
        .find(|entry| entry.folder && entry.lexical == asked)
    {
        return Err(listed_folder_kept(text, entry, verb));
    }
    writable(text, Access::Write, verb).map_err(Failure::not_allowed)?;
    check(text, Access::Write).map_err(|r| Failure::not_allowed(r.0))?;
    if let Some(stored) = misspelt(&files.directory, text) {
        return Err(Failure::not_allowed(format!(
            "`{text}` is stored as `{stored}`: write it with the same capitals, since they are different files on other computers"
        )));
    }
    let (Some(parent), Some(name)) = (asked.parent(), asked.file_name()) else {
        return Err(Failure::not_allowed(format!(
            "`{text}` names no file or folder to {verb}"
        )));
    };
    let target = resolve(parent).join(name);
    if let Some(entry) = files
        .entries
        .iter()
        .find(|entry| entry.folder && entry.resolved == target)
    {
        return Err(listed_folder_kept(text, entry, verb));
    }
    let writable_entry = |folder_only: bool| {
        files.entries.iter().any(|entry| {
            entry.access == Access::Write
                && (entry.folder || !folder_only)
                && covers(&entry.resolved, entry.folder, &target)
        })
    };
    if !writable_entry(false) {
        return Err(Failure::not_allowed(format!(
            "`{text}` is in a folder `skate.toml`'s `[files] write` lists, but a symbolic link leads out of it to `{}`: remove the link, or add `'{}/'` to `[files] write`",
            resolve(parent).display(),
            resolve(parent).display(),
        )));
    }
    Ok(Place {
        in_folder: writable_entry(true),
        target,
    })
}

/// The refusal of a folder `text` names that a file entry, not a folder
/// entry, allows: it can't be `done` (removed, moved).
fn file_entry_folder(text: &str, done: &str) -> Failure {
    Failure::not_allowed(format!(
        "`{text}` is a folder, and `skate.toml`'s `[files] write` lists it as a file, which never lets a folder be {done}: list the folder it's in, ending in `/`"
    ))
}

/// The refusal to `verb` the folder `entry` names, which `text` is.
fn listed_folder_kept(text: &str, entry: &Granted, verb: &str) -> Failure {
    Failure::not_allowed(format!(
        "`{text}` is the folder that `'{}'` in `skate.toml`'s `[files] {}` names, and the program may change what's in it but never {verb} it: to empty it, list it with `File.list` and remove each name",
        entry.text,
        entry.access.key(),
    ))
}

/// Moves what's at `from` to `to`, in one step on one filesystem: a
/// file, a folder, or a link itself (never what it leads to). Both must
/// be allowed for writing, as [`remove`] allows `from` and as a new
/// file is allowed at `to`; a folder needs a folder entry at both ends.
/// Without `replace`, something at `to` is refused by the operating
/// system in the same step (`renameat2` with `RENAME_NOREPLACE` on
/// Linux, `renameatx_np` with `RENAME_EXCL` on macOS), so of two moving
/// to one name exactly one wins. Across filesystems it's refused, never
/// done as a copy and a removal. Why not, and which path it's about.
pub(crate) fn move_path(from: &str, to: &str, replace: bool) -> Result<(), (Failure, Side)> {
    let files = files();
    let source = unfollowed(&files, from, "move").map_err(Side::from)?;
    let meta = std::fs::symlink_metadata(&source.target)
        .map_err(|e| (os_failure(from, Access::Read, &e), Side::From))?;
    if meta.is_dir() && !source.in_folder {
        return Err((file_entry_folder(from, "moved"), Side::From));
    }
    let destination = unfollowed(&files, to, "move to").map_err(Side::to)?;
    if meta.is_dir() && !destination.in_folder {
        return Err((
            Failure::not_allowed(format!(
                "`{from}` is a folder, and `skate.toml`'s `[files] write` lists `{to}` as a file, which never lets a folder be put there: move it into a folder `[files] write` lists"
            )),
            Side::To,
        ));
    }
    let moved = if replace {
        std::fs::rename(&source.target, &destination.target)
            .map_err(|e| rustix::io::Errno::from_io_error(&e))
    } else {
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            &source.target,
            rustix::fs::CWD,
            &destination.target,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(Some)
    };
    moved.map_err(|errno| {
        let errno = errno.unwrap_or(rustix::io::Errno::IO);
        match errno {
            rustix::io::Errno::NOTEMPTY | rustix::io::Errno::EXIST if replace => (
                Failure::new(
                    Problem::Exists,
                    format!(
                        "`{to}` is a folder with something in it, which a move never replaces: remove it first, or choose another name"
                    ),
                ),
                Side::To,
            ),
            rustix::io::Errno::EXIST | rustix::io::Errno::NOTEMPTY => (
                Failure::new(
                    Problem::Exists,
                    format!(
                        "`{to}` is there already: choose another name, or pass `replace = true` to put `{from}` in its place"
                    ),
                ),
                Side::To,
            ),
            rustix::io::Errno::XDEV => (
                Failure::new(
                    Problem::Other,
                    format!(
                        "`{from}` and `{to}` are on different filesystems, and a move is a single step only within one filesystem: if a copy that takes more than one step is acceptable, copy it with `File.copy` and then remove it"
                    ),
                ),
                Side::From,
            ),
            rustix::io::Errno::NOENT => (
                os_failure(to, Access::Write, &std::io::Error::from(errno)),
                Side::To,
            ),
            rustix::io::Errno::INVAL if !replace => (
                Failure::new(
                    Problem::Other,
                    format!(
                        "either `{to}` is inside `{from}`, or the filesystem `{to}` is on can't check that a name is free and move to it in a single step"
                    ),
                ),
                Side::To,
            ),
            rustix::io::Errno::INVAL => (
                Failure::new(Problem::Other, format!("`{to}` is inside `{from}`")),
                Side::To,
            ),
            other => (
                os_failure(from, Access::Write, &std::io::Error::from(other)),
                Side::From,
            ),
        }
    })
}

/// Which of two paths a failure is about, for its `FileError`'s `path`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    From,
    To,
}

impl Side {
    fn from(failure: Failure) -> (Failure, Side) {
        (failure, Side::From)
    }

    fn to(failure: Failure) -> (Failure, Side) {
        (failure, Side::To)
    }
}

/// Copies the file at `from` to `to`, streamed rather than read whole:
/// `from` is opened as [`open`] opens a file for reading, a link inside
/// the grant followed, and `to` as it opens one for writing, its new
/// file its owner's only. Without `replace`, a file at `to` is refused
/// in the same step as making it (`O_EXCL`), and a copy that fails part
/// way removes what it made; with it, the copy is written beside `to`
/// and renamed over it, as `'replace'` does, so a reader never sees part
/// of it. Only a file is copied. Why not, and which path it's about.
pub(crate) fn copy_file(from: &str, to: &str, replace: bool) -> Result<(), (Failure, Side)> {
    let Opened { file: mut source, .. } = open(from, Opening::Read).map_err(|failure| {
        if failure == folder_failure() {
            Failure::new(
                Problem::Other,
                "it's a folder, and `File.copy` copies one file: make the folder with `File.createFolder`, then copy each file in it",
            )
        } else {
            failure
        }
    })
    .map_err(Side::from)?;
    let opening = if replace {
        Opening::Replace
    } else {
        Opening::Create
    };
    let Opened {
        file: mut copy,
        replacing,
    } = open(to, opening).map_err(|failure| {
        if failure.problem == Problem::Exists {
            Failure::new(
                Problem::Exists,
                format!(
                    "`{to}` is there already: choose another name, or pass `replace = true` to write over it"
                ),
            )
        } else {
            failure
        }
    })
    .map_err(Side::to)?;
    let copied = std::io::copy(&mut source, &mut copy).and_then(|_| copy.sync_data());
    match (copied, replacing) {
        (Ok(()), Some(replacing)) => replacing
            .finish()
            .map_err(|e| (os_failure(to, Access::Write, &e), Side::To)),
        (Ok(()), None) => Ok(()),
        (Err(e), Some(replacing)) => {
            replacing.abandon();
            Err((os_failure(to, Access::Write, &e), Side::To))
        }
        (Err(e), None) => {
            // The file is this copy's own, made by it: what's in it is
            // only part of `from`.
            if let Ok((made, _)) = path(to, Access::Write) {
                let _ = std::fs::remove_file(made);
            }
            Err((os_failure(to, Access::Write, &e), Side::To))
        }
    }
}

/// Makes the folder `text` names, and every folder above it that's
/// missing, each its owner's only (`0700`): the one place a folder is
/// made. A folder that's there already is fine. `text` must be, or be
/// in, a folder entry of `[files] write`, and the folder an entry names
/// may be made, but nothing above it, so the entry's own parent must be
/// there. The part that exists is resolved, links followed, and must
/// stay inside the entry; each missing part is then made in turn,
/// never through a link (another process that can write in the folder
/// could plant one between two steps, as for [`list`]).
pub(crate) fn create_folder(text: &str) -> Result<(), Failure> {
    let files = files();
    refuse_dot_dot(text)?;
    let asked = clean(&files.directory.join(text));
    let holds = |at: &Path, path: &Path| folder_holds(at, path);
    let Some(entry) = files
        .entries
        .iter()
        .filter(|entry| entry.folder && entry.access == Access::Write)
        .find(|entry| holds(&entry.lexical, &asked))
    else {
        let wanted = format!("{}/", text.trim_start_matches("./").trim_end_matches('/'));
        if let Some(refusal) = refuse_unclaimed(
            &files,
            &format!("create the folder `{text}`"),
            &wanted,
            Access::Write,
        ) {
            return Err(Failure::not_allowed(refusal));
        }
        if let Some(refusal) = refuse_hidden(&files, text, &asked, Access::Write, "create", true) {
            return Err(Failure::not_allowed(refusal));
        }
        if let Some((script, granted)) = files.find_script_grant(|granted| {
            granted.folder && granted.access == Access::Write && holds(&granted.lexical, &asked)
        }) {
            return Err(Failure::not_allowed(refuse_script_only(
                &format!(
                    "`{text}` isn't a folder in `skate.toml`'s `[files] write`, so the program may not create it"
                ),
                script,
                &granted,
                &wanted,
            )));
        }
        let read_only = files
            .entries
            .iter()
            .any(|entry| entry.folder && holds(&entry.lexical, &asked));
        return Err(Failure::not_allowed(if read_only {
            format!(
                "`{text}` is in a folder `skate.toml`'s `[files] read` lists, so the program may read there but not create a folder: add `'{wanted}'` to `[files] write`"
            )
        } else if files.any {
            format!(
                "`{text}` isn't a folder in `skate.toml`'s `[files] write`, so the program may not create it: add `'{wanted}'` there"
            )
        } else {
            format!(
                "`{text}` isn't a folder in `skate.toml`'s `[files] write`, so the program may not create it: add a `[files]` section with `write = ['{wanted}']`"
            )
        }));
    };
    if let Some(stored) = misspelt(&files.directory, text) {
        return Err(Failure::not_allowed(format!(
            "`{text}` is stored as `{stored}`: write it with the same capitals, since they are different files on other computers"
        )));
    }
    // Nothing above the entry is made: its own folder must be there.
    if let Some(above) = entry.lexical.parent() {
        // As `skate.toml` writes it, for the operator to make.
        let named = entry.text.trim_end_matches('/');
        let written_above = named.rsplit_once('/').map_or("", |(above, _)| above);
        let why = format!(
            "the program may make `{named}`, which `'{}'` in `[files] write` names, but not the folders above it",
            entry.text
        );
        match std::fs::metadata(above) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(Failure::new(
                    Problem::Exists,
                    format!(
                        "`{written_above}` is a file, where a folder should be, and {why}: move the file"
                    ),
                ));
            }
            Err(_) => {
                return Err(Failure::new(
                    Problem::Missing,
                    format!(
                        "there's no folder `{written_above}`, and {why}: make `{written_above}` first, as the deployment does"
                    ),
                ));
            }
        }
    }
    let resolved = resolve(&asked);
    if !files.entries.iter().any(|other| {
        other.folder && other.access == Access::Write && holds(&other.resolved, &resolved)
    }) {
        return Err(Failure::not_allowed(format!(
            "`{text}` is allowed by `'{}'` in `skate.toml`'s `[files] write`, but a symbolic link leads out of it to `{}`: remove the link, or add `'{}/'` to `[files] write`",
            entry.text,
            resolved.display(),
            resolved.display(),
        )));
    }
    // From the deepest part that's there, each missing part in turn.
    let mut at = resolved.clone();
    let mut missing = Vec::new();
    loop {
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => {
                return Err(in_the_way(&files, &at));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(e) => return Err(os_failure(text, Access::Write, &e)),
        }
        let Some(name) = at.file_name().map(PathBuf::from) else {
            break;
        };
        missing.push(name);
        if !at.pop() {
            break;
        }
    }
    for name in missing.into_iter().rev() {
        at.push(name);
        use std::os::unix::fs::DirBuilderExt;
        match std::fs::DirBuilder::new().mode(0o700).create(&at) {
            Ok(()) => {}
            // Made by another run since: fine, if it's a folder.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) {
                    return Err(in_the_way(&files, &at));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => {
                return Err(in_the_way(&files, at.parent().unwrap_or(&at)));
            }
            Err(e) => return Err(os_failure(text, Access::Write, &e)),
        }
    }
    Ok(())
}

/// Makes a folder with a name no other has, sixteen random hexadecimal
/// digits after `skate-`, inside the folder `inside` names, its owner's
/// only (`0700`), and returns its path as the program would write it
/// (`uploads/skate-…`). `inside` must be a folder `[files] write` lists,
/// or be in one, and must be there. The folder is the thread's current
/// request's, script's or test's, and [`remove_temporary_folders`]
/// removes it, with everything in it, when that's done.
pub(crate) fn create_temporary_folder(inside: &str) -> Result<String, Failure> {
    let files = files();
    refuse_dot_dot(inside)?;
    let asked = clean(&files.directory.join(inside));
    let holds = |entry: &Granted, at: &Path, path: &Path| {
        entry.folder && entry.access == Access::Write && folder_holds(at, path)
    };
    let Some(entry) = files
        .entries
        .iter()
        .find(|entry| holds(entry, &entry.lexical, &asked))
    else {
        let wanted = format!("{}/", inside.trim_start_matches("./").trim_end_matches('/'));
        if let Some(refusal) = refuse_unclaimed(
            &files,
            &format!("make a temporary folder in `{inside}`"),
            &wanted,
            Access::Write,
        ) {
            return Err(Failure::not_allowed(refusal));
        }
        if let Some(refusal) = refuse_hidden(
            &files,
            inside,
            &asked,
            Access::Write,
            "make a temporary folder in",
            true,
        ) {
            return Err(Failure::not_allowed(refusal));
        }
        if let Some((script, granted)) =
            files.find_script_grant(|granted| holds(granted, &granted.lexical, &asked))
        {
            return Err(Failure::not_allowed(refuse_script_only(
                &format!(
                    "`{inside}` isn't a folder in `skate.toml`'s `[files] write`, so the program may not make a temporary folder in it"
                ),
                script,
                &granted,
                &wanted,
            )));
        }
        let read_only = files
            .entries
            .iter()
            .any(|entry| entry.folder && folder_holds(&entry.lexical, &asked));
        return Err(Failure::not_allowed(if read_only {
            format!(
                "`{inside}` is in a folder `skate.toml`'s `[files] read` lists, so the program may read there but not make a temporary folder: add `'{wanted}'` to `[files] write`"
            )
        } else if files.any {
            format!(
                "`{inside}` isn't a folder in `skate.toml`'s `[files] write`, so the program may not make a temporary folder in it: add `'{wanted}'` there"
            )
        } else {
            format!(
                "`{inside}` isn't a folder in `skate.toml`'s `[files] write`, so the program may not make a temporary folder in it: add a `[files]` section with `write = ['{wanted}']`"
            )
        }));
    };
    if let Some(stored) = misspelt(&files.directory, inside) {
        return Err(Failure::not_allowed(format!(
            "`{inside}` is stored as `{stored}`: write it with the same capitals, since they are different files on other computers"
        )));
    }
    let resolved = resolve(&asked);
    if !files
        .entries
        .iter()
        .any(|other| holds(other, &other.resolved, &resolved))
    {
        return Err(Failure::not_allowed(format!(
            "`{inside}` is allowed by `'{}'` in `skate.toml`'s `[files] write`, but a symbolic link leads out of it to `{}`: remove the link, or add `'{}/'` to `[files] write`",
            entry.text,
            resolved.display(),
            resolved.display(),
        )));
    }
    match std::fs::symlink_metadata(&resolved) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(in_the_way(&files, &resolved)),
        Err(_) => {
            return Err(Failure::new(
                Problem::Missing,
                format!(
                    "there's no folder `{inside}` to make it in: make it first, with `File.createFolder('{}')`",
                    inside.trim_end_matches('/')
                ),
            ));
        }
    }
    use std::os::unix::fs::DirBuilderExt;
    // `create` refuses a name that's taken, so a clash only means
    // trying another.
    for _ in 0..8 {
        let name = format!("skate-{}", unique());
        let made = resolved.join(&name);
        match std::fs::DirBuilder::new().mode(0o700).create(&made) {
            Ok(()) => {
                TEMPORARY.with(|temporary| temporary.borrow_mut().push(made));
                return Ok(format!("{}/{name}", inside.trim_end_matches('/')));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(os_failure(inside, Access::Write, &e)),
        }
    }
    Err(Failure::new(
        Problem::Other,
        "every name tried for the temporary folder was taken",
    ))
}

/// Removes every temporary folder the thread's current request, script
/// or test made, with everything in it and never following a link, as
/// [`remove`] removes a folder: called when it's done. `log` is told of
/// one that couldn't be removed, which is left where it was made.
pub(crate) fn remove_temporary_folders(log: &mut dyn FnMut(&str)) {
    let made = TEMPORARY.with(RefCell::take);
    for folder in made {
        match std::fs::remove_dir_all(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log(&format!(
                "the temporary folder `{}` couldn't be removed: {e}",
                folder.display()
            )),
        }
    }
}

/// The refusal to make a folder where something else, at `at`, is.
fn in_the_way(files: &Files, at: &Path) -> Failure {
    let what = match std::fs::symlink_metadata(at) {
        Ok(meta) if meta.file_type().is_symlink() => "a symbolic link",
        Ok(meta) if meta.is_file() => "a file",
        _ => "something other than a folder",
    };
    Failure::new(
        Problem::Exists,
        format!(
            "`{}` is {what}, where a folder should be: move it, or choose another path",
            shown(files, at)
        ),
    )
}

/// `path` as the program would write it: from the working directory
/// when it's inside it.
fn shown(files: &Files, path: &Path) -> String {
    let directory = resolve(&files.directory);
    path.strip_prefix(&directory)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// What [`inspect`] found at a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Details {
    pub kind: Kind,
    /// A file's length in bytes; 0 for anything else.
    pub size: u64,
    /// Microseconds since the Unix epoch: a `Timestamp`.
    pub modified: i64,
}

/// What a path holds, for a `FileDetails`'s `kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Folder,
    /// A socket, a device, a pipe.
    Other,
}

impl Kind {
    /// As the program reads it: `'folder'`.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Folder => "folder",
            Kind::Other => "other",
        }
    }
}

/// What's at the path `text` names, which an entry of `[files]` (`read`
/// or `write`) must allow: a file entry that file, a folder entry the
/// folder itself and everything in it. Refused before the disk is
/// touched otherwise, so a program can't learn what's on the rest of the
/// disk. `None` when nothing is there: what opening it would call
/// `'missing'`.
///
/// Symbolic links are followed as [`path`] follows them, so it says what
/// opening the path would find: a link inside the grant is what it leads
/// to, one whose target is gone is `None`, one leading out is refused.
pub(crate) fn inspect(text: &str) -> Result<Option<Details>, Failure> {
    let files = files();
    let resolved = granted_or_folder(&files, text, Access::Read, "inspect")?;
    match std::fs::symlink_metadata(&resolved) {
        // A link [`resolve`] couldn't follow: its target is gone.
        Ok(meta) if meta.file_type().is_symlink() => Ok(None),
        Ok(meta) => Ok(Some(details(&meta))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => Err(Failure::new(
            Problem::Other,
            "a part of it before the last is a file, not a folder",
        )),
        Err(e) => Err(os_failure(text, Access::Read, &e)),
    }
}

/// `meta` as a [`Details`].
fn details(meta: &std::fs::Metadata) -> Details {
    let kind = if meta.is_file() {
        Kind::File
    } else if meta.is_dir() {
        Kind::Folder
    } else {
        Kind::Other
    };
    let modified = meta
        .modified()
        .map_or(0, |at| match at.duration_since(std::time::UNIX_EPOCH) {
            Ok(after) => i64::try_from(after.as_micros()).unwrap_or(i64::MAX),
            Err(before) => -i64::try_from(before.duration().as_micros()).unwrap_or(i64::MAX),
        });
    Details {
        kind,
        size: if kind == Kind::File { meta.len() } else { 0 },
        modified,
    }
}

/// The path `text` names, checked for a function that works on a file
/// or a folder alike ([`inspect`]): an entry for `wanted` or more must
/// allow it, a file entry that file and a folder entry the folder itself
/// and everything in it, first as written and then with the symbolic
/// links in what exists followed. The path to look at, with no link in
/// it but perhaps a dangling one at its end, or why not, in words for
/// the program `doing` it (`inspect`).
fn granted_or_folder(
    files: &Files,
    text: &str,
    wanted: Access,
    doing: &str,
) -> Result<PathBuf, Failure> {
    refuse_dot_dot(text)?;
    let holds = |entry: &Granted, at: &Path, path: &Path| {
        entry.access >= wanted
            && if entry.folder {
                folder_holds(at, path)
            } else {
                path == at
            }
    };
    let asked = clean(&files.directory.join(text));
    let Some(by) = files
        .entries
        .iter()
        .find(|entry| holds(entry, &entry.lexical, &asked))
    else {
        return Err(Failure::not_allowed(
            not_listed_doing(files, text, wanted, doing).0,
        ));
    };
    if let Some(stored) = misspelt(&files.directory, text) {
        return Err(Failure::not_allowed(format!(
            "`{text}` is stored as `{stored}`: write it with the same capitals, since they are different files on other computers"
        )));
    }
    let resolved = resolve(&asked);
    if !files
        .entries
        .iter()
        .any(|entry| holds(entry, &entry.resolved, &resolved))
    {
        return Err(Failure::not_allowed(format!(
            "`{text}` is allowed by `'{}'` in `skate.toml`'s `[files] {}`, but a symbolic link leads out of it to `{}`: remove the link, or add `'{}'` to `[files] {}`",
            by.text,
            by.access.key(),
            resolved.display(),
            resolved.display(),
            wanted.key(),
        )));
    }
    Ok(resolved)
}

/// Refuses a path with a `..` part, which the check never interprets.
fn refuse_dot_dot(text: &str) -> Result<(), Failure> {
    if Path::new(text)
        .components()
        .any(|c| c == Component::ParentDir)
    {
        return Err(Failure::not_allowed(format!(
            "`{text}` has a `..` part, which a path the program opens can't have: write the path without it"
        )));
    }
    Ok(())
}

/// Why a folder couldn't be listed: it couldn't be opened, for a
/// `FileError`, or what's in it couldn't be read, for a `ReadError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListFailure {
    Open(Failure),
    Read(String),
}

/// What's in the folder `text` names, which a folder entry of `[files]`
/// (`read` or `write`) must be or hold: the one place a folder is
/// listed. Each name is its path from the folder, a folder's ending in
/// `/`; each folder's names are in the order of their bytes, and with
/// `recursive`, a folder's contents come straight after it. Checked
/// against the disk as [`path`] checks a file, so a symbolic link on the
/// way to the folder must stay inside the entry. A name starting with
/// `.` is left out unless an entry names it, as a folder entry doesn't
/// reach it ([`folder_holds`]).
///
/// A symbolic link in the folder is never followed: it's listed by its
/// own name, without a `/` whatever it leads to, and never descended
/// into, so a listing can't leave the folder. A folder swapped for a
/// link between being listed and being read could still be read
/// through, but only by another process that can write in the granted
/// folder, and only for names, never what's in the files.
pub(crate) fn list(text: &str, recursive: bool) -> Result<Vec<String>, ListFailure> {
    let folder = listed_folder(text).map_err(ListFailure::Open)?;
    let mut names = Vec::new();
    // A name starting with `.` is listed only when an entry names it, or
    // something in it, as the check reaches it only then.
    let files = files();
    let named = |path: &Path| {
        files
            .entries
            .iter()
            .any(|entry| entry.resolved.starts_with(path) || entry.lexical.starts_with(path))
    };
    walk(&folder, "", recursive, &named, &mut names).map_err(ListFailure::Read)?;
    Ok(names)
}

/// The folder `text` names, checked for [`list`]: the path to read,
/// with no link in it, or why it can't be.
fn listed_folder(text: &str) -> Result<PathBuf, Failure> {
    let files = files();
    if Path::new(text)
        .components()
        .any(|c| c == Component::ParentDir)
    {
        return Err(Failure::not_allowed(format!(
            "`{text}` has a `..` part, which a path the program opens can't have: write the path without it"
        )));
    }
    let asked = clean(&files.directory.join(text));
    let holds = |at: &Path, path: &Path| folder_holds(at, path);
    let by = files
        .entries
        .iter()
        .find(|entry| entry.folder && holds(&entry.lexical, &asked));
    let Some(by) = by else {
        // `[files]` refuses `'./'` and `'/'`, so there's no line to add.
        if asked == files.directory || asked.parent().is_none() {
            return Err(Failure::not_allowed(format!(
                "`{text}` is the working directory or the root, which `[files]` can't allow as a whole, so the program may not list it: list a folder inside it, and add that folder to `[files] read`"
            )));
        }
        let entry = format!("{}/", text.trim_start_matches("./").trim_end_matches('/'));
        if let Some(refusal) =
            refuse_unclaimed(&files, &format!("list `{text}`"), &entry, Access::Read)
        {
            return Err(Failure::not_allowed(refusal));
        }
        if let Some(refusal) = refuse_hidden(&files, text, &asked, Access::Read, "list", true) {
            return Err(Failure::not_allowed(refusal));
        }
        if let Some((script, granted)) =
            files.find_script_grant(|granted| granted.folder && holds(&granted.lexical, &asked))
        {
            return Err(Failure::not_allowed(refuse_script_only(
                &format!(
                    "`{text}` isn't a folder in `skate.toml`'s `[files] read`, so the program may not list it"
                ),
                script,
                &granted,
                &entry,
            )));
        }
        return Err(Failure::not_allowed(if files.any {
            format!(
                "`{text}` isn't a folder in `skate.toml`'s `[files] read`, so the program may not list it: add `'{entry}'` there"
            )
        } else {
            format!(
                "`{text}` isn't a folder in `skate.toml`'s `[files] read`, so the program may not list it: add a `[files]` section with `read = ['{entry}']`"
            )
        }));
    };
    if let Some(stored) = misspelt(&files.directory, text) {
        return Err(Failure::not_allowed(format!(
            "`{text}` is stored as `{stored}`: write it with the same capitals, since they are different files on other computers"
        )));
    }
    let resolved = resolve(&asked);
    if !files
        .entries
        .iter()
        .any(|entry| entry.folder && holds(&entry.resolved, &resolved))
    {
        return Err(Failure::not_allowed(format!(
            "`{text}` is allowed by `'{}'` in `skate.toml`'s `[files] {}`, but a symbolic link leads out of it to `{}`: remove the link, or add `'{}/'` to `[files] read`",
            by.text,
            by.access.key(),
            resolved.display(),
            resolved.display(),
        )));
    }
    match std::fs::metadata(&resolved) {
        Ok(meta) if meta.is_dir() => Ok(resolved),
        Ok(_) => Err(Failure::new(
            Problem::Other,
            "it's a file, and only a folder can be listed",
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(Failure::new(Problem::Missing, "there's no such folder"))
        }
        Err(e) => Err(os_failure(text, Access::Read, &e)),
    }
}

/// Adds what's in `folder` to `names`, each after `prefix`, as [`list`]
/// says; why not, naming the folder that couldn't be read.
fn walk(
    folder: &Path,
    prefix: &str,
    recursive: bool,
    named: &dyn Fn(&Path) -> bool,
    names: &mut Vec<String>,
) -> Result<(), String> {
    let unreadable = |e: std::io::Error| {
        if prefix.is_empty() {
            e.to_string()
        } else {
            format!("`{prefix}` couldn't be read: {e}")
        }
    };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        let name = entry.file_name().into_string().map_err(|name| {
            format!(
                "the name `{prefix}{}` isn't UTF-8, so it can't be a `string`: rename it",
                name.to_string_lossy()
            )
        })?;
        if name.starts_with('.') && !named(&folder.join(&name)) {
            continue;
        }
        // The entry's own type: a link is a link, not what it leads to.
        let is_folder = entry.file_type().map_err(unreadable)?.is_dir();
        found.push((name, is_folder));
    }
    found.sort();
    for (name, is_folder) in found {
        if is_folder {
            let inner = format!("{prefix}{name}/");
            names.push(inner.clone());
            if recursive {
                walk(&folder.join(&name), &inner, true, named, names)?;
            }
        } else {
            names.push(format!("{prefix}{name}"));
        }
    }
    Ok(())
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

fn folder_failure() -> Failure {
    Failure::new(
        Problem::Other,
        "it's a folder, and only a file can be opened",
    )
}

/// What the operating system said, in words for the program's error.
fn os_failure(text: &str, access: Access, error: &std::io::Error) -> Failure {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound if access == Access::Write => Failure::new(
            Problem::Missing,
            match Path::new(text)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                Some(folder) => format!(
                    "there's no folder `{}` to put it in: make the folder first",
                    folder.display()
                ),
                None => "there's no folder to put it in".to_string(),
            },
        ),
        ErrorKind::NotFound => Failure::new(Problem::Missing, "there's no such file"),
        // Only `'create'` refuses a file that's there.
        ErrorKind::AlreadyExists => Failure::new(
            Problem::Exists,
            "it already exists: choose another name, or open it with `'replace'` to write over it",
        ),
        ErrorKind::PermissionDenied => Failure::new(
            Problem::Other,
            format!(
                "the operating system doesn't let this process {} it ({error})",
                access.key()
            ),
        ),
        ErrorKind::IsADirectory => folder_failure(),
        _ => Failure::new(Problem::Other, error.to_string()),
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
/// checked: the `[files]` check's refusal, or the connection's own outcome.
pub(crate) fn connect_socket(
    text: &str,
) -> Result<std::io::Result<std::os::unix::net::UnixStream>, String> {
    let resolved = socket(text)?;
    Ok(std::os::unix::net::UnixStream::connect(resolved))
}

/// The refusal for a path no entry allows.
fn not_listed(files: &Files, text: &str, wanted: Access) -> Refused {
    let open = match wanted {
        Access::Read => "read",
        Access::Write => "open",
    };
    not_listed_doing(files, text, wanted, open)
}

/// The refusal for a path no entry allows for `wanted`, which the
/// program was `open`ing (`read`, `inspect`).
fn not_listed_doing(files: &Files, text: &str, wanted: Access, open: &str) -> Refused {
    let key = wanted.key();
    let listed = if Path::new(text).is_absolute() {
        text.to_string()
    } else {
        text.trim_start_matches("./").to_string()
    };
    if let Some(refusal) = refuse_unclaimed(files, &format!("{open} `{text}`"), &listed, wanted) {
        return Refused(refusal);
    }
    let asked = clean(&files.directory.join(text));
    if let Some(refusal) = refuse_hidden(files, text, &asked, wanted, open, false) {
        return Refused(refusal);
    }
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
    if let Some((script, granted)) = files.find_script_grant(|granted| {
        granted.access >= wanted && covers(&granted.lexical, granted.folder, &asked)
    }) {
        return Refused(refuse_script_only(
            &format!(
                "`{text}` isn't in `skate.toml`'s `[files] {key}`, so the program may not {open} it"
            ),
            script,
            &granted,
            &granted.text,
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

/// A refusal, `refused` saying what wasn't allowed, of a path only
/// `script`'s own table grants, in `granted`: that grant applies only
/// from the script's `main` on, under `skate run`, so the fix is to ask
/// there, or to grant the program `listed` too.
fn refuse_script_only(refused: &str, script: &str, granted: &Granted, listed: &str) -> String {
    let key = granted.access.key();
    format!(
        "{refused}: `[scripts.{script}.files] {key}` lists it, which applies only to `skate run {script}`, from its `main` on: add `'{listed}'` to `[files] {key}` if the program needs it too, or make the call from the script's `main`"
    )
}

/// The refusal for `text` (at `asked`) when a folder entry would allow
/// it but for a part after the folder starting with `.`: the line to
/// add, naming that part, under `[files] <wanted>`, for the program to
/// `open` it. The part is a folder's entry unless it's the last, and
/// that last part is a file (`as_folder` false). `None` when no folder
/// entry holds `asked` but for such a part.
fn refuse_hidden(
    files: &Files,
    text: &str,
    asked: &Path,
    wanted: Access,
    open: &str,
    as_folder: bool,
) -> Option<String> {
    let (entry, hidden) = files
        .entries
        .iter()
        .filter(|entry| entry.folder)
        .find_map(|entry| Some((entry, hidden_part(&entry.lexical, asked)?)))?;
    let part = hidden.file_name()?.to_string_lossy().into_owned();
    let written = hidden.strip_prefix(&files.directory).unwrap_or(&hidden);
    let line = if hidden == asked && !as_folder {
        written.display().to_string()
    } else {
        format!("{}/", written.display())
    };
    let key = wanted.key();
    Some(format!(
        "`{text}` is in `'{}'`, but a folder in `[files]` doesn't include a name that starts with `.` (`{part}`), since `.env`, `.git`, and similar names are often deployed by accident: if the program should {open} it, add `'{line}'` to `[files] {key}`",
        entry.text
    ))
}

/// The refusal for a program no project claims, which may open no file:
/// it can't be granted one where it is, so the help moves it into a
/// project, naming the nearest one above it when there is one. `doing`
/// is what it was refused (`read \`notes.txt\``), and `listed` the entry
/// that would allow it, under `[files] <wanted>`.
fn refuse_unclaimed(files: &Files, doing: &str, listed: &str, wanted: Access) -> Option<String> {
    let Unclaimed { file, nearest } = files.unclaimed.as_ref()?;
    let key = wanted.key();
    Some(match nearest {
        Some((config, source)) => format!(
            "`{file}` is outside `{source}`, the source folder of `{config}`, so it's in no project and may open no files: to let it {doing}, move it under `{source}` and add `'{listed}'` to `[files] {key}` in `{config}`"
        ),
        None => format!(
            "`{file}` is in no project (there's no `skate.toml` in its folder or one above it), so it may open no files: to let it {doing}, put it in a project's source folder and add `'{listed}'` to that project's `[files] {key}`; `skate init` starts a project, whose source folder is `src/`"
        ),
    })
}

/// The refusal for a program no project claims, which may connect
/// nowhere: like [`refuse_unclaimed`]'s for a file, it moves the program
/// into a project, whose `[network] destinations` would list
/// `destination`. `doing` is what it was refused (`send to
/// \`https://api.example.com\``). `None` when the program has a project,
/// which keeps its own line to add.
pub(crate) fn refuse_unclaimed_destination(doing: &str, destination: &str) -> Option<String> {
    let files = files();
    let Unclaimed { file, nearest } = files.unclaimed.as_ref()?;
    Some(match nearest {
        Some((config, source)) => format!(
            "`{file}` is outside `{source}`, the source folder of `{config}`, so it's in no project and may connect nowhere: to let it {doing}, move it under `{source}` and add `'{destination}'` to `[network] destinations` in `{config}`"
        ),
        None => format!(
            "`{file}` is in no project (there's no `skate.toml` in its folder or one above it), so it may connect nowhere: to let it {doing}, put it in a project's source folder and add `'{destination}'` to that project's `[network] destinations`; `skate init` starts a project, whose source folder is `src/`"
        ),
    })
}

/// Whether the program has no project, so may open no file: a refusal
/// of its own then gives [`check`]'s reason, which says how to give it
/// one, rather than a `[files]` line.
pub(crate) fn is_unclaimed() -> bool {
    files().unclaimed.is_some()
}

/// Whether an entry at `entry` (a folder or one file) covers `path`, by
/// whole components: `uploads/` never covers `uploads2/`, and a folder
/// covers what's in it, not itself.
fn covers(entry: &Path, folder: bool, path: &Path) -> bool {
    if folder {
        path != entry && folder_holds(entry, path)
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
            "std::fs::DirBuilder::create",
            "std::fs::remove_dir_all",
            "std::fs::rename",
            "std::fs::copy",
            "rustix::fs::renameat_with",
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

    /// A folder entry doesn't reach a name starting with `.` in it, at
    /// any depth, for any use; an entry naming it does.
    #[test]
    fn a_folder_entry_leaves_out_names_starting_with_a_dot() {
        let dir = granted(
            &["public/", "public/.well-known/"],
            &["uploads/", "uploads/.keep"],
        );
        assert_eq!(says(check("public/a.env", Access::Read)), "Read");
        // A dot that doesn't start a part is no matter.
        assert_eq!(says(check("public/x.y/z.", Access::Read)), "Read");
        assert_eq!(
            says(check("public/.env", Access::Read)),
            "`public/.env` is in `'public/'`, but a folder in `[files]` doesn't include a name that starts with `.` (`.env`), since `.env`, `.git`, and similar names are often deployed by accident: if the program should read it, add `'public/.env'` to `[files] read`"
        );
        assert_eq!(
            says(check("public/.git/config", Access::Read)),
            "`public/.git/config` is in `'public/'`, but a folder in `[files]` doesn't include a name that starts with `.` (`.git`), since `.env`, `.git`, and similar names are often deployed by accident: if the program should read it, add `'public/.git/'` to `[files] read`"
        );
        assert!(says(check("public/a/.htpasswd", Access::Read)).contains("`.htpasswd`"));
        // Named by an entry: the folder, or the file.
        assert_eq!(says(check("public/.well-known/x", Access::Read)), "Read");
        assert_eq!(says(check("uploads/.keep", Access::Write)), "Write");
        assert!(
            says(check("uploads/.other", Access::Write))
                .contains("add `'uploads/.other'` to `[files] write`")
        );
        // Inspecting and making a folder are checked alike.
        let refused = inspect("public/.env").expect_err("a dotfile");
        assert_eq!(refused.problem, Problem::NotAllowed);
        assert!(refused.reason.contains("`.env`"), "{}", refused.reason);
        let refused = create_folder("uploads/.cache").expect_err("a dot folder");
        assert!(
            refused
                .reason
                .contains("add `'uploads/.cache/'` to `[files] write`"),
            "{}",
            refused.reason
        );
        // A listing leaves the names out, unless an entry names one.
        std::fs::create_dir_all(dir.path().join("public/.git")).unwrap();
        std::fs::create_dir_all(dir.path().join("public/.well-known")).unwrap();
        std::fs::write(dir.path().join("public/.env"), "SECRET=1").unwrap();
        std::fs::write(dir.path().join("public/a.env"), "").unwrap();
        std::fs::write(dir.path().join("public/.well-known/x"), "").unwrap();
        assert_eq!(
            list("public", true),
            Ok(vec![
                String::from(".well-known/"),
                String::from(".well-known/x"),
                String::from("a.env"),
            ])
        );
        let refused = list("public/.git", false).expect_err("a dot folder");
        assert!(
            matches!(refused, ListFailure::Open(ref failure) if failure.reason.contains("add `'public/.git/'` to `[files] read`")),
            "{refused:?}"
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

    /// A program no project claims has no `skate.toml` to add a line to,
    /// so every refusal says to give it a project instead, naming the
    /// nearest one above it when there is one, and the entry that
    /// project's `[files]` would need: opening, reading, listing and
    /// starting a program in a folder alike. The `skate run` side, which
    /// says where the file is, is `skate-run`'s `cli.rs`.
    // describes: "tools/run"
    #[test]
    fn a_program_in_no_project_is_told_to_move_into_one() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut files = Files::new(&FileGrants::default(), dir.path());
        files.set_unclaimed(Unclaimed {
            file: "bin/import.sk8".to_string(),
            nearest: Some(("./skate.toml".to_string(), "tools/".to_string())),
        });
        set_files(files, true);
        assert_eq!(
            says(check("./rows.sqlite", Access::Write)),
            "`bin/import.sk8` is outside `tools/`, the source folder of `./skate.toml`, so it's in no project and may open no files: to let it open `./rows.sqlite`, move it under `tools/` and add `'rows.sqlite'` to `[files] write` in `./skate.toml`"
        );
        assert_eq!(
            says(check("rows.csv", Access::Read)),
            "`bin/import.sk8` is outside `tools/`, the source folder of `./skate.toml`, so it's in no project and may open no files: to let it read `rows.csv`, move it under `tools/` and add `'rows.csv'` to `[files] read` in `./skate.toml`"
        );
        let refused = listed_folder("exports").expect_err("refused").reason;
        assert!(
            refused.contains("to let it list `exports`, move it under `tools/` and add `'exports/'` to `[files] read`"),
            "{refused}"
        );
        let refused = check_folder("exports").expect_err("refused");
        assert!(
            refused.contains(
                "to let it start a program in `exports`, move it under `tools/` and add `'exports/'` to `[files] read`"
            ),
            "{refused}"
        );
        // No `skate.toml` above it at all.
        let mut files = Files::new(&FileGrants::default(), dir.path());
        files.set_unclaimed(Unclaimed {
            file: "import.sk8".to_string(),
            nearest: None,
        });
        set_files(files, true);
        assert_eq!(
            says(check("rows.csv", Access::Read)),
            "`import.sk8` is in no project (there's no `skate.toml` in its folder or one above it), so it may open no files: to let it read `rows.csv`, put it in a project's source folder and add `'rows.csv'` to that project's `[files] read`; `skate init` starts a project, whose source folder is `src/`"
        );
        // A program with a project keeps the line to add.
        set_files(Files::new(&FileGrants::default(), dir.path()), true);
        assert_eq!(
            says(check("rows.csv", Access::Read)),
            "`rows.csv` isn't in `skate.toml`'s `[files] read`, so the program may not read it: add a `[files]` section with `read = ['rows.csv']`"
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
            skate_config::read_current_minor()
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

    /// A path only a script's table lists is refused to the program
    /// saying so: the line the program needs, or the script's `main` to
    /// call from, never a `[files]` section the file seems to have. The
    /// script itself, under `skate run`, is allowed it.
    // describes: "tools/permissions#scripts"
    #[test]
    fn a_path_only_a_script_lists_says_where_its_grant_applies() {
        let dir = tempfile::tempdir().expect("a folder");
        let read = skate_config::read_text(&format!(
            "[project]\nskate = '{}'\n\n[scripts.tool]\nentrypoint = 'tool.sk8'\n\n[scripts.tool.files]\nread = ['data/']\n",
            skate_config::read_current_minor()
        ));
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        let production = read.config.profile("production").expect("a profile");
        set_files(
            Files::of_profile(&read.config, production, dir.path()),
            true,
        );
        assert_eq!(
            says(check("data/rows.csv", Access::Read)),
            "`data/rows.csv` isn't in `skate.toml`'s `[files] read`, so the program may not read it: `[scripts.tool.files] read` lists it, which applies only to `skate run tool`, from its `main` on: add `'data/'` to `[files] read` if the program needs it too, or make the call from the script's `main`"
        );
        assert_eq!(
            check_folder("data").expect_err("refused"),
            "`data` isn't a folder `skate.toml`'s `[files]` lists, so a program may not start in it: `[scripts.tool.files] read` lists it, which applies only to `skate run tool`, from its `main` on: add `'data/'` to `[files] read` if the program needs it too, or make the call from the script's `main`"
        );
        // Not for writing: the script may only read there.
        assert_eq!(
            says(check("data/rows.csv", Access::Write)),
            "`data/rows.csv` isn't in `skate.toml`'s `[files] write`, so the program may not open it: add a `[files]` section with `write = ['data/rows.csv']`"
        );
        let script = read.config.script("tool").expect("a script");
        set_files(
            Files::of_profile(&read.config, &production.for_script(script), dir.path()),
            true,
        );
        std::fs::create_dir(dir.path().join("data")).expect("made");
        assert_eq!(says(check("data/rows.csv", Access::Read)), "Read");
        assert!(check_folder("data").is_ok());
    }

    /// Grants the program, as the production profile, nothing of its
    /// own: only the script `tool`'s table grants anything, `read` and
    /// `write` as given. The tests below check that each function's
    /// refusal then says where that grant applies, not to add a
    /// `[files]` section the file already seems to have.
    fn grant_only_a_script(read: &str, write: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a folder");
        let config = skate_config::read_text(&format!(
            "[project]\nskate = '{}'\n\n[scripts.tool]\nentrypoint = 'tool.sk8'\n\n[scripts.tool.files]\nread = [{read}]\nwrite = [{write}]\n",
            skate_config::read_current_minor()
        ));
        assert!(config.diagnostics.is_empty(), "{:?}", config.diagnostics);
        let production = config.config.profile("production").expect("a profile");
        set_files(
            Files::of_profile(&config.config, production, dir.path()),
            true,
        );
        dir
    }

    // describes: "tools/permissions#scripts"
    #[test]
    fn creating_a_folder_only_a_script_lists_says_where_its_grant_applies() {
        let dir = grant_only_a_script("", "'exports/'");
        assert_eq!(
            create_folder("exports").expect_err("refused").reason,
            "`exports` isn't a folder in `skate.toml`'s `[files] write`, so the program may not create it: `[scripts.tool.files] write` lists it, which applies only to `skate run tool`, from its `main` on: add `'exports/'` to `[files] write` if the program needs it too, or make the call from the script's `main`"
        );
        assert!(!dir.path().join("exports").exists());
    }

    // describes: "tools/permissions#scripts"
    #[test]
    fn a_temporary_folder_only_a_script_lists_says_where_its_grant_applies() {
        let dir = grant_only_a_script("", "'scratch/'");
        std::fs::create_dir(dir.path().join("scratch")).expect("made");
        assert_eq!(
            create_temporary_folder("scratch")
                .expect_err("refused")
                .reason,
            "`scratch` isn't a folder in `skate.toml`'s `[files] write`, so the program may not make a temporary folder in it: `[scripts.tool.files] write` lists it, which applies only to `skate run tool`, from its `main` on: add `'scratch/'` to `[files] write` if the program needs it too, or make the call from the script's `main`"
        );
        // Reading there isn't what a temporary folder needs.
        let _dir = grant_only_a_script("'scratch/'", "");
        assert_eq!(
            create_temporary_folder("scratch")
                .expect_err("refused")
                .reason,
            "`scratch` isn't a folder in `skate.toml`'s `[files] write`, so the program may not make a temporary folder in it: add a `[files]` section with `write = ['scratch/']`"
        );
    }

    // describes: "tools/permissions#scripts"
    #[test]
    fn listing_a_folder_only_a_script_lists_says_where_its_grant_applies() {
        let dir = grant_only_a_script("'exports/'", "");
        std::fs::create_dir(dir.path().join("exports")).expect("made");
        let Err(ListFailure::Open(refused)) = list("exports", false) else {
            panic!("listed");
        };
        assert_eq!(
            refused.reason,
            "`exports` isn't a folder in `skate.toml`'s `[files] read`, so the program may not list it: `[scripts.tool.files] read` lists it, which applies only to `skate run tool`, from its `main` on: add `'exports/'` to `[files] read` if the program needs it too, or make the call from the script's `main`"
        );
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
            (remove("notes.txt", false).err(), "remove"),
        ] {
            assert_eq!(
                refused,
                Some(Failure::new(
                    Problem::NotAllowed,
                    format!(
                        "`notes.txt` is in `skate.toml`'s `[files] read`, so the program may read it but not {verb} it: add `'notes.txt'` to `[files] write`"
                    )
                ))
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

    /// What the operating system said, in words and as a kind: a
    /// missing file, a missing folder to write into, a file `'create'`
    /// found, a folder where a file was meant, and one the grants don't
    /// allow, each a different kind.
    #[test]
    fn a_failed_open_or_removal_says_why() {
        let dir = granted(&[], &["missing.txt", "uploads/", "folder", "made.txt"]);
        std::fs::create_dir(dir.path().join("folder")).expect("a folder");
        std::fs::write(dir.path().join("made.txt"), "").expect("a file");
        let missing = Failure::new(Problem::Missing, "there's no such file");
        assert_eq!(
            open("missing.txt", Opening::Read).err(),
            Some(missing.clone())
        );
        for mode in [Opening::Create, Opening::Replace, Opening::Append] {
            assert_eq!(
                open("uploads/a.png", mode).err(),
                Some(Failure::new(
                    Problem::Missing,
                    "there's no folder `uploads` to put it in: make the folder first"
                )),
                "{mode:?}"
            );
        }
        assert_eq!(remove("missing.txt", false).err(), Some(missing));
        assert_eq!(
            open("made.txt", Opening::Create).err().map(|f| f.problem),
            Some(Problem::Exists)
        );
        for refused in [
            open("folder", Opening::Read).err(),
            open("folder", Opening::Append).err(),
            open("folder", Opening::Replace).err(),
        ] {
            assert_eq!(
                refused,
                Some(Failure::new(
                    Problem::Other,
                    "it's a folder, and only a file can be opened"
                ))
            );
        }
        assert_eq!(
            open("secret.txt", Opening::Read).err().map(|f| f.problem),
            Some(Problem::NotAllowed)
        );
    }

    /// A listing never leaves its folder: a link in it to a folder
    /// elsewhere is listed by its name and not looked into, and a folder
    /// reached through a link that leads out of the grant is refused, as
    /// a file would be. A folder under `write` lists as one under `read`.
    #[test]
    fn a_listing_never_follows_a_link_out() {
        let dir = granted(&[], &["uploads/"]);
        let outside = tempfile::tempdir().expect("another folder");
        std::fs::write(outside.path().join("secret.txt"), "").expect("a file");
        std::fs::create_dir_all(dir.path().join("uploads/inner")).expect("inner/");
        std::fs::write(dir.path().join("uploads/inner/a.png"), "").expect("a file");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("uploads/out")).expect("a link");
        assert_eq!(
            list("uploads", true),
            Ok(vec![
                "inner/".to_string(),
                "inner/a.png".to_string(),
                "out".to_string()
            ])
        );
        let Err(ListFailure::Open(refused)) = list("uploads/out", false) else {
            panic!("listed through a link out of the grant");
        };
        assert_eq!(refused.problem, Problem::NotAllowed);
        assert!(
            refused.reason.starts_with("`uploads/out` is allowed by `'uploads/'` in `skate.toml`'s `[files] write`, but a symbolic link leads out of it to `"),
            "{}",
            refused.reason
        );
    }

    /// Inspecting says what opening would find: a socket is `'other'`
    /// with no size, a folder entry's own folder may be inspected, a link
    /// out of the grant is refused naming where it leads, and a path no
    /// entry allows is refused alike whether or not it's there.
    #[test]
    fn inspecting_says_what_opening_would_find() {
        let dir = granted(&["notes/today.txt"], &["run/"]);
        let outside = tempfile::tempdir().expect("another folder");
        std::fs::create_dir_all(dir.path().join("run")).expect("run/");
        std::fs::create_dir_all(dir.path().join("notes")).expect("notes/");
        std::fs::write(dir.path().join("notes/today.txt"), "today").expect("a file");
        std::fs::write(dir.path().join("secret.txt"), "secret").expect("a file");
        let _socket = std::os::unix::net::UnixListener::bind(dir.path().join("run/s.sock"))
            .expect("a socket");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("run/out")).expect("a link");
        let kind = |text: &str| inspect(text).map(|d| d.map(|d| (d.kind, d.size)));
        assert_eq!(kind("run/s.sock"), Ok(Some((Kind::Other, 0))));
        assert_eq!(kind("run"), Ok(Some((Kind::Folder, 0))));
        assert_eq!(kind("notes/today.txt"), Ok(Some((Kind::File, 5))));
        assert_eq!(kind("run/none"), Ok(None));
        let refused = inspect("run/out").expect_err("refused");
        assert_eq!(refused.problem, Problem::NotAllowed);
        assert!(
            refused.reason.starts_with("`run/out` is allowed by `'run/'` in `skate.toml`'s `[files] write`, but a symbolic link leads out of it to `"),
            "{}",
            refused.reason
        );
        for (text, there) in [("secret.txt", true), ("nowhere.txt", false)] {
            assert_eq!(dir.path().join(text).exists(), there);
            assert_eq!(
                inspect(text).err(),
                Some(Failure::not_allowed(format!(
                    "`{text}` isn't in `skate.toml`'s `[files] read`, so the program may not inspect it: add `'{text}'` there"
                )))
            );
        }
        // A file's entry doesn't let its folder be inspected.
        assert_eq!(
            inspect("notes").map_err(|f| f.problem),
            Err(Problem::NotAllowed)
        );
    }

    /// `createFolder` may make the folder an entry names, and what's in
    /// it, each its owner's only, but nothing above it; it never makes a
    /// folder through a link that leads out of the entry.
    #[test]
    fn creating_a_folder_makes_the_entry_and_nothing_above_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = granted(&[], &["target/book/", "build/"]);
        let outside = tempfile::tempdir().expect("another folder");
        // `target/` isn't there, so `target/book` can't be made.
        let refused = create_folder("target/book").expect_err("refused");
        assert_eq!(refused.problem, Problem::Missing);
        assert!(!dir.path().join("target").exists());
        std::fs::create_dir(dir.path().join("target")).expect("target/");
        create_folder("target/book/pages").expect("made");
        for made in ["target/book", "target/book/pages"] {
            let mode = std::fs::metadata(dir.path().join(made))
                .expect("made")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "{made}");
        }
        // The entry's parent was there, so it stays as it was.
        let mode = std::fs::metadata(dir.path().join("target"))
            .expect("there")
            .permissions()
            .mode();
        assert_ne!(mode & 0o777, 0o700);
        std::fs::create_dir(dir.path().join("build")).expect("build/");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("build/out")).expect("a link");
        let refused = create_folder("build/out/inner").expect_err("refused");
        assert_eq!(refused.problem, Problem::NotAllowed);
        assert!(!outside.path().join("inner").exists());
    }

    /// A recursive removal never follows a symbolic link, at any depth: a
    /// link in the tree to a folder outside it is removed itself, and what
    /// it led to is left. A link at the path itself is removed, wherever
    /// it leads, and a folder a file entry names is never removed.
    #[test]
    fn a_recursive_removal_never_follows_a_link() {
        let dir = granted(&[], &["data/", "listed"]);
        let outside = tempfile::tempdir().expect("another folder");
        std::fs::write(outside.path().join("kept.txt"), "kept").expect("a file");
        std::fs::create_dir_all(dir.path().join("data/tree/inner")).expect("data/tree/");
        std::fs::write(dir.path().join("data/tree/inner/a.txt"), "a").expect("a file");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("data/tree/inner/out"))
            .expect("a link");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("data/away")).expect("a link");
        remove("data/tree", true).expect("removed");
        assert!(!dir.path().join("data/tree").exists());
        assert_eq!(
            std::fs::read_to_string(outside.path().join("kept.txt")).expect("still there"),
            "kept"
        );
        // Not followed, even without `recursive`: the link is what goes.
        remove("data/away", false).expect("removed");
        assert!(std::fs::symlink_metadata(dir.path().join("data/away")).is_err());
        assert!(outside.path().join("kept.txt").exists());
        std::fs::create_dir(dir.path().join("listed")).expect("listed/");
        assert_eq!(
            remove("listed", true).map_err(|f| f.problem),
            Err(Problem::NotAllowed)
        );
        assert!(dir.path().join("listed").is_dir());
    }

    /// Of many runs moving a file each to one name without `replace`,
    /// exactly one wins and every other is told it's there, with the
    /// winner's file in place: the check and the move are one step. A
    /// check-then-rename would let several win, each over the last.
    #[test]
    fn of_many_moves_to_one_name_exactly_one_wins() {
        let dir = tempfile::tempdir().expect("a folder");
        let grants = FileGrants {
            read: Vec::new(),
            write: vec![entry("race/")],
        };
        let granted = Files::new(&grants, dir.path());
        std::fs::create_dir(dir.path().join("race")).expect("race/");
        const RUNS: usize = 16;
        for run in 0..RUNS {
            std::fs::write(dir.path().join(format!("race/{run}.txt")), format!("{run}"))
                .expect("a file");
        }
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(RUNS));
        let outcomes: Vec<Result<(), Problem>> = (0..RUNS)
            .map(|run| {
                let granted = granted.clone();
                let barrier = std::sync::Arc::clone(&barrier);
                std::thread::spawn(move || {
                    set_files(granted, true);
                    barrier.wait();
                    move_path(&format!("race/{run}.txt"), "race/won.txt", false).map_err(
                        |(failure, side)| {
                            assert_eq!(side, Side::To);
                            failure.problem
                        },
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|thread| thread.join().expect("a run"))
            .collect();
        let won: Vec<usize> = (0..RUNS).filter(|run| outcomes[*run].is_ok()).collect();
        assert_eq!(won.len(), 1, "{outcomes:?}");
        assert!(
            outcomes
                .iter()
                .all(|outcome| outcome.is_ok() || *outcome == Err(Problem::Exists))
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("race/won.txt")).expect("moved"),
            format!("{}", won[0])
        );
        // Every loser's file is where it was.
        for run in (0..RUNS).filter(|run| *run != won[0]) {
            assert!(dir.path().join(format!("race/{run}.txt")).exists());
        }
    }

    /// A link is moved itself, wherever it leads; a copy follows a link
    /// inside the grant and is its owner's only whatever its source's
    /// mode; and a copy that would replace a file without `replace` is
    /// refused, leaving it.
    #[test]
    fn moving_takes_a_link_and_copying_makes_a_file_of_its_own() {
        use std::os::unix::fs::PermissionsExt;
        let dir = granted(&[], &["data/"]);
        let outside = tempfile::tempdir().expect("another folder");
        std::fs::write(outside.path().join("kept.txt"), "kept").expect("a file");
        std::fs::create_dir(dir.path().join("data")).expect("data/");
        std::os::unix::fs::symlink(
            outside.path().join("kept.txt"),
            dir.path().join("data/away"),
        )
        .expect("a link");
        move_path("data/away", "data/moved", false).expect("moved");
        let moved = std::fs::symlink_metadata(dir.path().join("data/moved")).expect("there");
        assert!(moved.file_type().is_symlink());
        assert!(outside.path().join("kept.txt").exists());
        std::fs::write(dir.path().join("data/open.txt"), "open").expect("a file");
        std::fs::set_permissions(
            dir.path().join("data/open.txt"),
            std::fs::Permissions::from_mode(0o644),
        )
        .expect("readable by all");
        copy_file("data/open.txt", "data/copy.txt", false).expect("copied");
        let mode = std::fs::metadata(dir.path().join("data/copy.txt"))
            .expect("copied")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::write(dir.path().join("data/open.txt"), "changed").expect("a file");
        let refused = copy_file("data/open.txt", "data/copy.txt", false).expect_err("refused");
        assert_eq!((refused.0.problem, refused.1), (Problem::Exists, Side::To));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("data/copy.txt")).expect("kept"),
            "open"
        );
        // A link out of the grant isn't followed to copy what it leads to.
        let refused = copy_file("data/moved", "data/secret.txt", false).expect_err("refused");
        assert_eq!(
            (refused.0.problem, refused.1),
            (Problem::NotAllowed, Side::From)
        );
        assert!(!dir.path().join("data/secret.txt").exists());
    }

    /// A move across filesystems is refused, saying so, and leaves the
    /// file where it was: never a copy and a removal. It needs a second
    /// filesystem beside the temporary folder's: Linux's `/dev/shm`, or
    /// macOS's read-only system volume (`/usr/share`, nothing written
    /// there), and where there's none it says so and checks nothing.
    #[test]
    fn a_move_across_filesystems_is_refused() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("a folder");
        let shm = Path::new("/dev/shm")
            .is_dir()
            .then(|| tempfile::tempdir_in("/dev/shm").ok())
            .flatten()
            .filter(|other| {
                std::fs::metadata(other.path()).map(|m| m.dev()).ok()
                    != std::fs::metadata(dir.path()).map(|m| m.dev()).ok()
            });
        let other = match &shm {
            Some(other) => other.path().to_path_buf(),
            None if cfg!(target_os = "macos") => PathBuf::from("/usr/share"),
            None => {
                eprintln!("no second filesystem to move across: nothing checked");
                return;
            }
        };
        let here = format!("{}/", dir.path().display());
        let there = format!("{}/", other.display());
        let grants = FileGrants {
            read: Vec::new(),
            write: vec![entry(&here), entry(&there)],
        };
        set_files(Files::new(&grants, dir.path()), true);
        let from = dir.path().join("a.txt");
        std::fs::write(&from, "a").expect("a file");
        let to = other.join(format!("skate-move-{}.txt", unique()));
        let (failure, _) = move_path(
            from.to_str().expect("UTF-8"),
            to.to_str().expect("UTF-8"),
            false,
        )
        .expect_err("refused");
        assert_eq!(failure.problem, Problem::Other);
        assert!(
            failure.reason.contains("different filesystems"),
            "{}",
            failure.reason
        );
        assert!(from.exists());
        assert!(!to.exists());
    }

    /// A temporary folder has a fresh random name, is its owner's only,
    /// and is removed with what's in it when the run is done, a link in
    /// it removed and never followed; one is made only inside a folder
    /// under `write` that's there.
    #[test]
    fn a_temporary_folder_is_its_owners_and_goes_without_following_links() {
        use std::os::unix::fs::PermissionsExt;
        let dir = granted(&["shelf/"], &["scratch/", "absent/"]);
        let outside = tempfile::tempdir().expect("another folder");
        std::fs::write(outside.path().join("kept.txt"), "kept").expect("a file");
        std::fs::create_dir(dir.path().join("scratch")).expect("scratch/");
        std::fs::create_dir(dir.path().join("shelf")).expect("shelf/");
        let first = create_temporary_folder("scratch/").expect("made");
        let second = create_temporary_folder("scratch").expect("made");
        assert_ne!(first, second);
        let name = first.strip_prefix("scratch/skate-").expect("its name");
        assert!(
            name.len() == 16 && name.chars().all(|c| c.is_ascii_hexdigit()),
            "{first}"
        );
        let mode = std::fs::metadata(dir.path().join(&first))
            .expect("made")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        std::os::unix::fs::symlink(outside.path(), dir.path().join(&first).join("out"))
            .expect("a link");
        let mut logged = Vec::new();
        remove_temporary_folders(&mut |message| logged.push(message.to_string()));
        assert_eq!(logged, Vec::<String>::new());
        assert!(!dir.path().join(&first).exists());
        assert!(!dir.path().join(&second).exists());
        assert!(outside.path().join("kept.txt").exists());
        assert!(dir.path().join("scratch").is_dir());
        for (inside, problem) in [
            ("shelf", Problem::NotAllowed),
            ("elsewhere", Problem::NotAllowed),
            ("absent", Problem::Missing),
        ] {
            assert_eq!(
                create_temporary_folder(inside).map_err(|f| f.problem),
                Err(problem),
                "{inside}"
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
        remove("data/link.txt", false).expect("removed");
        assert!(std::fs::symlink_metadata(dir.path().join("data/link.txt")).is_err());
        assert!(dir.path().join("data/real.txt").exists());
        remove("data/real.txt", false).expect("removed");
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
