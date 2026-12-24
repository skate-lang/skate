//! Watching a project's files under the development profile, and
//! rebuilding when one changes (decisions: *Serving: startup & reload*,
//! its watch mode). Production never watches, and there's no setting or
//! flag: the built-in `development` profile does, always.
//!
//! The server watches:
//!
//! - `skate.toml`;
//! - the folders under the source root, so a file saved there is seen. It
//!   counts as a change only once something the entrypoint reaches
//!   imports it;
//! - every file that `embedFile` and `embedFiles` name and `addMessages`
//!   reads, in the project or in a library read in place through a path
//!   dependency;
//! - the patterns those files were found by, so a new file that matches
//!   one is seen too. For a pattern with `**`, that's every folder below
//!   the one before its first `*`.
//!
//! A rebuild compiles only the files the entrypoint reaches. The server
//! watches the folders holding the files, not the files themselves,
//! through the system's own notifications (FSEvents, inotify, kqueue).
//! So it sees a save as a change to the file's name, even when an editor
//! writes a temporary file and renames it over the old one, or deletes
//! the file and writes it again.
//!
//! The system's notifications aren't reliable: while the disk is busy
//! (a build elsewhere on the machine is enough), FSEvents drops some
//! without saying so. So every [`CHECK`] the watcher also reads each
//! file's metadata. It looks at the files' contents when a size or
//! modification time has changed, or a new file matches a pattern.
//!
//! A notification only says to look. Once the files have been quiet for
//! [`SETTLE`], the watcher reads them and compares what they hold with
//! what the last build read: a burst of saves makes one rebuild, and a
//! notification with nothing behind it (a file touched, saved
//! unchanged) makes none. The rebuild is a reload's (`crate::reload`):
//! compiled off the request path, requests running finish on the old
//! version. After each build the set is worked out again, so a file
//! newly embedded is watched and one no longer embedded isn't.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher};
use skate_log::{Level, Log};
use skate_semantics::Project;

use crate::reload::Reloader;

/// How long the files must be quiet before the watcher looks: long
/// enough for an editor's save, or a formatter's after it, to be one
/// change, and short enough not to be waited for.
pub(crate) const SETTLE: Duration = Duration::from_millis(150);

/// How often the watcher reads the files' metadata for a change no
/// notification came for: often enough that a lost notification costs
/// a second, and rarely enough that an idle server does next to nothing.
pub(crate) const CHECK: Duration = Duration::from_secs(1);

/// What a file's metadata says of it, which a write changes: its size,
/// when it was modified and, on Unix, its inode and when its status
/// changed, which a save by rename changes too.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    inode: (u64, u64, i64, i64),
}

/// `path`'s [`Stamp`], or `None` if it isn't there.
fn read_stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        (
            metadata.dev(),
            metadata.ino(),
            metadata.ctime(),
            metadata.ctime_nsec(),
        )
    };
    Some(Stamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
        #[cfg(unix)]
        inode,
    })
}

/// What each watched file held when a build last read it, by path: a
/// hash of its bytes, or `None` for a file that wasn't there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Snapshot(
    BTreeMap<PathBuf, Option<u64>>,
    /// Each file's [`Stamp`], read before its bytes, so a write after
    /// they were read changes it. A file with none is looked at by the
    /// next check.
    BTreeMap<PathBuf, Option<Stamp>>,
);

impl Snapshot {
    fn add(&mut self, path: &Path) {
        self.1.insert(path.to_path_buf(), read_stamp(path));
        self.0.insert(path.to_path_buf(), fingerprint(path));
    }

    /// Records `path` with the contents that `embedded`'s build read, if
    /// it read the file, not with its contents now. The file may have
    /// been saved after the build read it: recording the new contents
    /// would hide that save, and the program would never be rebuilt for
    /// it. The stamp is left unknown, so the next check looks at the
    /// file.
    fn add_built(&mut self, path: &Path, embedded: &Embedded) {
        match embedded.read.get(path) {
            Some(&read) => {
                self.0.insert(path.to_path_buf(), Some(read));
                self.1.remove(path);
            }
            None => self.add(path),
        }
    }

    /// Whether a file's stamp differs from what it was as its bytes were
    /// read, or isn't known, or a file in `matching` isn't one of
    /// `self`'s: a change, perhaps, that no notification came for.
    fn has_new_stamps(&self, matching: &[PathBuf]) -> bool {
        self.0
            .keys()
            .chain(matching)
            .any(|path| match self.1.get(path) {
                Some(stamp) => *stamp != read_stamp(path),
                None => true,
            })
    }

    /// The paths whose contents differ between `self` and `now`, or that
    /// only one has.
    fn changed(&self, now: &Snapshot) -> Vec<PathBuf> {
        let paths: BTreeSet<&PathBuf> = self.0.keys().chain(now.0.keys()).collect();
        paths
            .into_iter()
            .filter(|path| self.0.get(*path) != now.0.get(*path))
            .cloned()
            .collect()
    }
}

/// A hash of what `path` holds now, or `None` if it can't be read.
fn fingerprint(path: &Path) -> Option<u64> {
    std::fs::read(path).ok().map(|bytes| hash(&bytes))
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// What a build read besides its `.sk8` files, for the watcher.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Embedded {
    /// The files read, as absolute paths.
    pub(crate) files: Vec<PathBuf>,
    /// The patterns they were found by, each a folder and a pattern from
    /// it: `assets/app.*.css` from the project's folder, and
    /// `i18n/pages.*.mf2` for `addMessages('i18n/pages')`. A file that
    /// comes to match one, or stops matching, is a change, so a build
    /// that writes a new name is picked up.
    pub(crate) patterns: Vec<(PathBuf, String)>,
    /// A hash of what the build read from each of `files`, by path.
    pub(crate) read: BTreeMap<PathBuf, u64>,
}

impl Embedded {
    /// Each file the patterns match now, as an absolute path.
    fn matching(&self) -> Vec<PathBuf> {
        self.patterns
            .iter()
            .flat_map(|(folder, pattern)| {
                skate_semantics::embed::list_matches(folder, pattern)
                    .into_iter()
                    .map(|path| folder.join(path))
            })
            .collect()
    }
}

/// The files `embedFile` and `addMessages` read for `compiled`, and the
/// patterns they were found by: each embedded file from the folder its
/// path starts from, the project's or, for a library read in place
/// through a path dependency, the library's; and each message file from the
/// folder its prefix starts from, by the pattern `<prefix>.*.mf2`. What
/// a package from the cache embeds or reads is left out: it doesn't
/// change.
pub(crate) fn embedded(
    program: Option<&skate_semantics::Program>,
    compiled: &skate_program::Compiled,
) -> Embedded {
    let Some((program, root)) = program.and_then(|program| Some((program, program.root.as_ref()?)))
    else {
        return Embedded::default();
    };
    // The folders that change: the project's, and each library's read
    // in place.
    let changing: Vec<&Path> = std::iter::once(root.as_path())
        .chain(
            program
                .package_roots
                .iter()
                .filter(|(name, _)| program.packages_in_place.contains(name))
                .map(|(_, folder)| folder.as_path()),
        )
        .collect();
    let watched = |folder: &Path| -> Option<PathBuf> {
        changing
            .contains(&folder)
            .then(|| std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf()))
    };
    let files: Vec<(PathBuf, _)> = compiled
        .code
        .embedded
        .iter()
        .filter_map(|file| {
            let folder = match &file.package {
                None => Some(root.as_path()),
                Some(package) => program
                    .package_roots
                    .iter()
                    .find_map(|(name, folder)| (name == package).then_some(folder.as_path())),
            };
            Some((watched(folder?)?, file))
        })
        .collect();
    let message_files: Vec<_> = program
        .message_files
        .iter()
        .filter_map(|message_file| Some((watched(&message_file.root)?, message_file)))
        .collect();
    let mut patterns: Vec<(PathBuf, String)> = Vec::new();
    for (folder, file) in &files {
        if skate_semantics::embed::is_pattern(&file.written) {
            patterns.push((folder.clone(), file.written.clone()));
        }
    }
    for (folder, message_file) in &message_files {
        patterns.push((folder.clone(), format!("{}.*.mf2", message_file.prefix)));
    }
    patterns.sort();
    patterns.dedup();
    let read: Vec<(PathBuf, u64)> = files
        .iter()
        .map(|(folder, file)| (folder.join(&file.path), hash(&file.contents)))
        // The message files `addMessages` read, built in as an
        // embedded file is.
        .chain(message_files.iter().map(|(folder, message_file)| {
            let file = program.files.get(message_file.id);
            (folder.join(&file.name), hash(file.text.as_bytes()))
        }))
        .filter(|(path, _)| path.is_file())
        .collect();
    Embedded {
        files: read.iter().map(|(path, _)| path.clone()).collect(),
        patterns,
        read: read.into_iter().collect(),
    }
}

/// Whether `path` is one `pattern` (from `folder`) matches, part by
/// part, or a folder that may hold one, or did: one made, moved in or
/// removed with the files in it.
fn matches(folder: &Path, pattern: &str, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(folder) else {
        return false;
    };
    let names: Vec<String> = rest
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let within = !path.is_file();
    skate_semantics::embed::matches_path(pattern, &names.join("/"), within)
}

/// The project as the watcher reads it: `skate.toml`, made absolute
/// before a server in the background changes directory, and where the
/// source is.
struct Sources {
    config: PathBuf,
    /// The folder holding `skate.toml`, which changed files are named
    /// from in the log.
    root: PathBuf,
    source_root: PathBuf,
}

impl Sources {
    /// `config`'s project, or, when it can't be read (a `skate.toml`
    /// saved half-written), the one before.
    fn read(config: &Path, before: Option<&Sources>) -> Option<Sources> {
        let config = std::path::absolute(config).unwrap_or_else(|_| config.to_path_buf());
        let root = config.parent().map(Path::to_path_buf).unwrap_or_default();
        match Project::from_config(&config) {
            Ok(project) => Some(Sources {
                source_root: std::path::absolute(&project.source_root)
                    .unwrap_or(project.source_root),
                config,
                root,
            }),
            Err(_) => before.map(|before| Sources {
                config,
                root,
                source_root: before.source_root.clone(),
            }),
        }
    }

    /// What `skate.toml`, the `.sk8` files a build holds, the files
    /// `embedded` read and those its patterns match hold now. The `.sk8`
    /// files are worked out again each time, from the entrypoint's
    /// imports as they stand, so a save that imports a new file brings
    /// it in and a file nothing imports is never a change; so are the
    /// files a pattern matches.
    /// With a `skate.toml` that can't be read, it's every file under the
    /// source root.
    fn scan(&self, embedded: &Embedded) -> Snapshot {
        let mut snapshot = Snapshot::default();
        snapshot.add(&self.config);
        let reachable =
            Project::from_config(&self.config).and_then(|project| project.reachable_files());
        let paths = reachable.unwrap_or_else(|_| {
            Project {
                root: self.root.clone(),
                source_root: self.source_root.clone(),
                entrypoint: PathBuf::new(),
                dependencies: Vec::new(),
                packages: Vec::new(),
                scripts: Vec::new(),
                settings: Box::default(),
                settings_text: None,
            }
            .source_files()
            .unwrap_or_default()
        });
        for path in paths {
            snapshot.add(&path);
        }
        for path in embedded.files.iter().chain(&embedded.matching()) {
            snapshot.add(path);
        }
        snapshot
    }

    /// `paths` as a phrase for the log: each from the project's folder,
    /// three at most.
    fn phrase(&self, paths: &[PathBuf]) -> String {
        let names: Vec<String> = paths
            .iter()
            .map(|path| {
                path.strip_prefix(&self.root)
                    .unwrap_or(path)
                    .display()
                    .to_string()
            })
            .collect();
        match names.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            [first, second] => format!("{first} and {second}"),
            [first, second, third] => format!("{first}, {second}, and {third}"),
            [first, second, rest @ ..] => {
                format!("{first}, {second}, and {} more files", rest.len())
            }
        }
    }
}

/// What the server needs to watch a project, read before its first
/// build: what the files held as that build read them.
pub(crate) struct Start {
    sources: Sources,
    snapshot: Snapshot,
    embedded: Embedded,
}

impl Start {
    /// Reads the files for the build about to compile `config`'s
    /// project: read first, so a save during the build is a change.
    pub(crate) fn before_build(config: &Path) -> Option<Start> {
        let sources = Sources::read(config, None)?;
        let snapshot = sources.scan(&Embedded::default());
        Some(Start {
            sources,
            snapshot,
            embedded: Embedded::default(),
        })
    }

    /// The build is done, and embedded `embedded`.
    pub(crate) fn built(mut self, embedded: Embedded) -> Start {
        for path in embedded.files.iter().chain(&embedded.matching()) {
            self.snapshot.add_built(path, &embedded);
        }
        self.embedded = embedded;
        self
    }
}

/// Starts watching on a thread of its own, saying how many files it
/// watches, or why it can't: the server goes on without it.
pub(crate) fn start(start: Start, reloader: Arc<Reloader>, log: Arc<Log>) {
    let (sender, events) = channel();
    let watcher = notify::recommended_watcher(move |event| {
        let _ = sender.send(event);
    });
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(error) => {
            log.line(Level::Warning, &not_watching(&error.to_string()));
            return;
        }
    };
    let mut watching = Watching {
        sources: start.sources,
        snapshot: start.snapshot,
        embedded: start.embedded,
        folders: BTreeMap::new(),
        names: BTreeSet::new(),
        patterns: Vec::new(),
        source_root: PathBuf::new(),
    };
    if let Err(error) = watching.watch(&mut watcher) {
        log.line(Level::Warning, &not_watching(&error));
        return;
    }
    let count = watching.snapshot.0.len();
    let thread_log = Arc::clone(&log);
    let spawned = std::thread::Builder::new()
        .name("skate-watch".into())
        .spawn(move || watching.run(watcher, &events, &reloader, &thread_log));
    match spawned {
        Ok(_) => log.line(
            Level::Info,
            &format!(
                "watching {count} {} for changes",
                if count == 1 { "file" } else { "files" }
            ),
        ),
        Err(error) => log.line(
            Level::Warning,
            &not_watching(&format!("couldn't start a thread for it: {error}")),
        ),
    }
}

fn not_watching(why: &str) -> String {
    format!(
        "not watching the project's files for changes: {why}. Restart the server after a change, or reload it with `kill -HUP` and its process id"
    )
}

/// The watcher's state on its thread.
struct Watching {
    sources: Sources,
    /// What the files held as the last build read them.
    snapshot: Snapshot,
    /// What the last build that compiled embedded.
    embedded: Embedded,
    /// Its patterns, from their folders' real paths.
    patterns: Vec<(PathBuf, String)>,
    /// The folders watched, and how.
    folders: BTreeMap<PathBuf, RecursiveMode>,
    /// Each watched file as notifications name it: in its folder's real
    /// path, which is what FSEvents reports (`/private/var/…` for
    /// `/var/…`).
    names: BTreeSet<PathBuf>,
    /// The source root's real path: a `.sk8` file anywhere under it is
    /// part of the program, a new one included.
    source_root: PathBuf,
}

/// `path` with its folder's symbolic links resolved, as a notification
/// names it, the file itself left as it is (it may not be there).
fn real(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => std::fs::canonicalize(folder)
            .map(|folder| folder.join(name))
            .unwrap_or_else(|_| path.to_path_buf()),
        _ => path.to_path_buf(),
    }
}

impl Watching {
    /// Watches the folders the files are in now, and stops watching
    /// those none is in any more.
    fn watch(&mut self, watcher: &mut impl Watcher) -> Result<(), String> {
        self.source_root = std::fs::canonicalize(&self.sources.source_root)
            .unwrap_or_else(|_| self.sources.source_root.clone());
        self.names = self.snapshot.0.keys().map(|path| real(path)).collect();
        let mut wanted = BTreeMap::new();
        if self.source_root.is_dir() {
            wanted.insert(self.source_root.clone(), RecursiveMode::Recursive);
        }
        for name in &self.names {
            if name.starts_with(&self.source_root) {
                continue;
            }
            if let Some(folder) = name.parent().filter(|folder| folder.is_dir()) {
                wanted
                    .entry(folder.to_path_buf())
                    .or_insert(RecursiveMode::NonRecursive);
            }
        }
        // A pattern's folder before its first `*`: a new file there may
        // match it. With a `*` in a folder's part, or a `**`, the
        // folders below too.
        self.patterns = self
            .embedded
            .patterns
            .iter()
            .map(|(folder, pattern)| {
                let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.clone());
                (folder, pattern.clone())
            })
            .collect();
        for (folder, pattern) in &self.patterns {
            let parts: Vec<&str> = pattern.split('/').collect();
            let first = parts
                .iter()
                .position(|part| skate_semantics::embed::is_pattern(part))
                .unwrap_or(0);
            let at = parts[..first]
                .iter()
                .fold(folder.clone(), |at, part| at.join(part));
            if at.starts_with(&self.source_root) || !at.is_dir() {
                continue;
            }
            let mode = if first + 1 < parts.len() || parts[first] == "**" {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            let entry = wanted.entry(at).or_insert(mode);
            if mode == RecursiveMode::Recursive {
                *entry = mode;
            }
        }
        let gone: Vec<PathBuf> = self
            .folders
            .iter()
            .filter(|(folder, mode)| wanted.get(*folder) != Some(mode))
            .map(|(folder, _)| folder.clone())
            .collect();
        for folder in gone {
            let _ = watcher.unwatch(&folder);
            self.folders.remove(&folder);
        }
        for (folder, mode) in wanted {
            if self.folders.contains_key(&folder) {
                continue;
            }
            watcher
                .watch(&folder, mode)
                .map_err(|error| format!("couldn't watch {}: {error}", folder.display()))?;
            self.folders.insert(folder, mode);
        }
        Ok(())
    }

    /// Whether a notification about `path` may be a change to the
    /// program: a watched file, a file a pattern matches (or a folder
    /// that may hold one), or a `.sk8` file (or a folder, which may hold
    /// some) under the source root.
    fn concerns(&self, path: &Path) -> bool {
        if self.names.contains(path)
            || self
                .patterns
                .iter()
                .any(|(folder, pattern)| matches(folder, pattern, path))
        {
            return true;
        }
        path.starts_with(&self.source_root)
            && path.extension().is_none_or(|extension| extension == "sk8")
    }

    /// Whether `event` may be a change to the program.
    fn matters(&self, event: &notify::Result<notify::Event>) -> bool {
        match event {
            // Something was lost: look.
            Err(_) => true,
            Ok(event) => {
                !matches!(event.kind, EventKind::Access(_))
                    && (event.need_rescan() || event.paths.iter().any(|path| self.concerns(path)))
            }
        }
    }

    /// Waits for the first notification that may matter, or a check
    /// that finds a change none came for; `false` once no more
    /// notifications can come.
    fn wait_for_change(&self, events: &Receiver<notify::Result<notify::Event>>) -> bool {
        let mut check = Instant::now() + CHECK;
        loop {
            let left = check.saturating_duration_since(Instant::now());
            match events.recv_timeout(left) {
                Ok(event) if self.matters(&event) => return true,
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    if self.snapshot.has_new_stamps(&self.embedded.matching()) {
                        return true;
                    }
                    check = Instant::now() + CHECK;
                }
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn run(
        mut self,
        mut watcher: impl Watcher,
        events: &Receiver<notify::Result<notify::Event>>,
        reloader: &Reloader,
        log: &Log,
    ) {
        // Whether to look without waiting for a notification: at the
        // start, and after the folders watched change, a save made while
        // the watches were being set up may have come with none.
        let mut look = true;
        loop {
            // The first notification that may matter, or a check that
            // finds a change none came for, then quiet.
            if !look && !self.wait_for_change(events) {
                return;
            }
            look = false;
            // Only another notification that may matter waits longer: a
            // file the program writes beside `skate.toml` (a server in
            // the background's log, a database) mustn't put the rebuild
            // off while requests keep coming.
            let mut quiet = Instant::now() + SETTLE;
            loop {
                let left = quiet.saturating_duration_since(Instant::now());
                match events.recv_timeout(left) {
                    Ok(event) if self.matters(&event) => quiet = Instant::now() + SETTLE,
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            if let Some(sources) = Sources::read(&self.sources.config, Some(&self.sources)) {
                self.sources = sources;
            }
            let now = self.sources.scan(&self.embedded);
            let changed = self.snapshot.changed(&now);
            if changed.is_empty() {
                // The same bytes: their stamps, read before them, are the
                // ones the next check compares with.
                self.snapshot.1 = now.1;
                continue;
            }
            self.snapshot = now;
            // A build that fails keeps the last one's files and patterns,
            // so the file that fixes it is seen: a hashed file's new name
            // in place of the old, or the old one removed beside it.
            if let Some(embedded) = reloader.rebuild(&self.sources.phrase(&changed)) {
                let read = |embedded: &Embedded| -> BTreeSet<PathBuf> {
                    embedded
                        .files
                        .iter()
                        .cloned()
                        .chain(embedded.matching())
                        .collect()
                };
                let (before, after) = (read(&self.embedded), read(&embedded));
                // As the build read them: the version they're in is
                // already serving, so a save since is yet to be seen.
                for path in after.difference(&before) {
                    self.snapshot.add_built(path, &embedded);
                }
                for path in before.difference(&after) {
                    if !path.extension().is_some_and(|e| e == "sk8") {
                        self.snapshot.0.remove(path);
                    }
                }
                self.embedded = embedded;
            }
            let before = self.folders.clone();
            if let Err(error) = self.watch(&mut watcher) {
                log.line(
                    Level::Warning,
                    &format!("{error}: a change there won't be seen until another file changes"),
                );
            }
            // Watching another folder can drop what happens meanwhile:
            // FSEvents restarts its stream from the present for each
            // folder added or removed. So look once more, against what
            // the build read.
            look = self.folders != before;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A changed file, a new one and a removed one are each a change; a
    /// file saved with the same bytes isn't.
    #[test]
    fn only_a_difference_in_what_the_files_hold_is_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        std::fs::write(file("kept.sk8"), "a").unwrap();
        std::fs::write(file("edited.sk8"), "one").unwrap();
        std::fs::write(file("removed.sk8"), "x").unwrap();
        let scan = || {
            let mut snapshot = Snapshot::default();
            for name in ["kept.sk8", "edited.sk8", "removed.sk8", "added.sk8"] {
                if file(name).exists() {
                    snapshot.add(&file(name));
                }
            }
            snapshot
        };
        let before = scan();
        std::fs::write(file("kept.sk8"), "a").unwrap();
        assert_eq!(before.changed(&scan()), Vec::<PathBuf>::new());
        // Same length, other bytes.
        std::fs::write(file("edited.sk8"), "two").unwrap();
        std::fs::remove_file(file("removed.sk8")).unwrap();
        std::fs::write(file("added.sk8"), "new").unwrap();
        assert_eq!(
            before.changed(&scan()),
            [file("added.sk8"), file("edited.sk8"), file("removed.sk8")]
        );
    }

    /// A file a build embedded is recorded with the contents that build
    /// read, so a save made before the watcher records it is still a
    /// change. (Reading the file at that point once hid such a save, and
    /// it was never rebuilt for.) A file the build didn't read is
    /// recorded as it is now.
    #[test]
    fn an_embedded_file_saved_after_the_build_read_it_is_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let css = dir.path().join("other.css");
        let unread = dir.path().join("matched.css");
        std::fs::write(&css, "p { margin: 2px; }\n").unwrap();
        std::fs::write(&unread, "a {}\n").unwrap();
        let embedded = Embedded {
            files: vec![css.clone()],
            patterns: Vec::new(),
            read: BTreeMap::from([(css.clone(), hash(b"p { margin: 0; }\n"))]),
        };
        let mut built = Snapshot::default();
        built.add_built(&css, &embedded);
        built.add_built(&unread, &embedded);
        let mut now = Snapshot::default();
        now.add(&css);
        now.add(&unread);
        assert_eq!(built.changed(&now), [css]);
    }

    /// A file written, a file a pattern comes to match and a file whose
    /// stamp isn't known each have new stamps; a file left alone
    /// doesn't. This is how a change is seen whose notification the
    /// system dropped.
    #[test]
    fn a_change_has_new_stamps_with_no_notification() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        std::fs::write(file("kept.txt"), "a").unwrap();
        std::fs::write(file("edited.txt"), "one").unwrap();
        let mut snapshot = Snapshot::default();
        snapshot.add(&file("kept.txt"));
        snapshot.add(&file("edited.txt"));
        assert!(!snapshot.has_new_stamps(&[file("kept.txt")]));
        assert!(snapshot.has_new_stamps(&[file("added.txt")]));
        // Same length, other bytes.
        std::fs::write(file("edited.txt"), "two").unwrap();
        assert!(snapshot.has_new_stamps(&[]));

        let mut built = Snapshot::default();
        built.add(&file("kept.txt"));
        let embedded = Embedded {
            files: vec![file("edited.txt")],
            patterns: Vec::new(),
            read: BTreeMap::from([(file("edited.txt"), hash(b"two"))]),
        };
        built.add_built(&file("edited.txt"), &embedded);
        assert!(built.has_new_stamps(&[]));
    }

    /// A save no notification comes for is still seen: the watcher, its
    /// notifications never coming, checks the files and stops waiting.
    #[test]
    fn a_save_with_no_notification_is_seen_by_the_check() {
        let dir = tempfile::tempdir().unwrap();
        let css = dir.path().join("site.css");
        std::fs::write(&css, "p {}\n").unwrap();
        let mut snapshot = Snapshot::default();
        snapshot.add(&css);
        let watching = Watching {
            sources: Sources {
                config: dir.path().join("skate.toml"),
                root: dir.path().to_path_buf(),
                source_root: dir.path().join("src"),
            },
            snapshot,
            embedded: Embedded::default(),
            patterns: Vec::new(),
            folders: BTreeMap::new(),
            names: BTreeSet::new(),
            source_root: dir.path().join("src"),
        };
        // Kept, so the channel stays open with nothing on it.
        let (_sender, events) = channel();
        std::fs::write(&css, "a {}\n").unwrap();
        let (done, waited) = channel();
        std::thread::spawn(move || done.send(watching.wait_for_change(&events)));
        // Many checks' time, for a watcher that never checks to fail
        // rather than hang.
        assert_eq!(waited.recv_timeout(CHECK * 30), Ok(true));
    }

    /// A file the project embeds is watched in the project's folder, one
    /// a library read in place embeds in the library's, and one a
    /// package from the cache embeds not at all, though a file of the
    /// same name is in the project's folder.
    #[test]
    fn embedded_files_are_watched_where_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["app/site.css", "app/grammar.js", "shared/grammar.js"] {
            std::fs::create_dir_all(at(name).parent().unwrap()).unwrap();
            std::fs::write(at(name), name).unwrap();
        }
        std::fs::create_dir_all(at("cache")).unwrap();
        std::fs::write(at("cache/grammar.js"), "cached").unwrap();
        let mut program = skate_semantics::Program::new();
        program.root = Some(at("app"));
        program.package_roots = vec![
            ("@local.shared".into(), at("shared")),
            ("@acme.cached".into(), at("cache")),
        ];
        program.packages_in_place = vec!["@local.shared".into()];
        let file = |path: &str, package: Option<&str>| skate_bytecode::EmbeddedFile {
            written: path.into(),
            path: path.into(),
            package: package.map(Into::into),
            hash: [0; 32],
            contents: Vec::new(),
        };
        let compiled = skate_program::Compiled {
            code: skate_bytecode::Code {
                embedded: vec![
                    file("site.css", None),
                    file("grammar.js", Some("@local.shared")),
                    file("grammar.js", Some("@acme.cached")),
                ],
                ..Default::default()
            },
            files: Vec::new(),
            entrypoint: None,
            app: Ok(0),
            packages: Vec::new(),
            config: None,
            scripts: Vec::new(),
        };
        let absolute = |name: &str| std::path::absolute(at(name)).unwrap();
        assert_eq!(
            embedded(Some(&program), &compiled).files,
            [absolute("app/site.css"), absolute("shared/grammar.js")]
        );
    }

    /// The log names one, two or three files, then counts the rest.
    #[test]
    fn changed_files_are_named_from_the_project_folder() {
        let sources = Sources {
            config: PathBuf::from("/app/skate.toml"),
            root: PathBuf::from("/app"),
            source_root: PathBuf::from("/app/src"),
        };
        let paths = |names: &[&str]| -> Vec<PathBuf> {
            names
                .iter()
                .map(|name| Path::new("/app").join(name))
                .collect()
        };
        assert_eq!(sources.phrase(&paths(&["src/index.sk8"])), "src/index.sk8");
        assert_eq!(
            sources.phrase(&paths(&["skate.toml", "src/index.sk8"])),
            "skate.toml and src/index.sk8"
        );
        assert_eq!(
            sources.phrase(&paths(&["a.css", "src/b.sk8", "src/c.sk8"])),
            "a.css, src/b.sk8, and src/c.sk8"
        );
        assert_eq!(
            sources.phrase(&paths(&["a.css", "src/b.sk8", "src/c.sk8", "src/d.sk8"])),
            "a.css, src/b.sk8, and 2 more files"
        );
    }
}
