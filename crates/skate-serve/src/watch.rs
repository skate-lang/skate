//! Watching a project's files under the development profile, and
//! rebuilding when one changes (decisions: *Serving: startup & reload*,
//! its watch mode). Production never watches, and there's no setting or
//! flag: the built-in `development` profile does, always.
//!
//! The server watches `skate.toml`, the folders under the source root
//! (so a file saved there is seen, though it counts only once something
//! the entrypoint reaches imports it), every file `embedFile` names and
//! `addMessages` reads, the patterns they were found by, so a new
//! file that matches one is seen too, and every folder `embedFolder`
//! names, with the folders below it.
//! A rebuild compiles only the files the entrypoint reaches. It watches the
//! folders holding them rather than the files, through the system's own
//! notifications (FSEvents, inotify, kqueue), so a save that writes a
//! temporary file and renames it over the old one, or deletes the file
//! and writes it again, is seen as a change to the name.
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

/// What each watched file held when a build last read it, by path: a
/// hash of its bytes, or `None` for a file that wasn't there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Snapshot(BTreeMap<PathBuf, Option<u64>>);

impl Snapshot {
    fn add(&mut self, path: &Path) {
        self.0.insert(path.to_path_buf(), fingerprint(path));
    }

    /// `path` as `embedded`'s build read it, where the build read it,
    /// rather than as it is now: a save after the build read the file,
    /// before the watcher looks, is then a change still to come instead
    /// of one taken as seen, which the program would never be rebuilt
    /// for.
    fn add_built(&mut self, path: &Path, embedded: &Embedded) {
        let read = embedded.read.get(path).copied().map(Some);
        self.0.insert(
            path.to_path_buf(),
            read.unwrap_or_else(|| fingerprint(path)),
        );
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
    /// The folders `embedFolder` embedded, each the project's folder and
    /// a path from it: a file added under one, or removed, is a change.
    pub(crate) folders: Vec<(PathBuf, String)>,
    /// A hash of what the build read from each of `files`, by path.
    pub(crate) read: BTreeMap<PathBuf, u64>,
}

impl Embedded {
    /// Each file the patterns match now, and each under the folders, as
    /// an absolute path.
    fn matching(&self) -> Vec<PathBuf> {
        let matched = self.patterns.iter().flat_map(|(folder, pattern)| {
            skate_semantics::embed::list_matches(folder, pattern)
                .into_iter()
                .map(|path| folder.join(path))
        });
        let under = self.folders.iter().flat_map(|(root, folder)| {
            skate_semantics::embed::list_folder(root, folder)
                .into_iter()
                .map(|path| root.join(path))
        });
        matched.chain(under).collect()
    }
}

/// The files `embedFile` and `addMessages` read for `compiled`, and the
/// patterns they were found by: each embedded file from the project's
/// folder, which is where a project's own `embedFile` paths start, and
/// each catalog from the folder its prefix starts from, by the pattern
/// `<prefix>.*.mf2`. A path a package embeds starts from the package's
/// folder, in the package cache, which doesn't change; one that happens
/// to name a file in the project's folder too is watched there, which
/// costs a rebuild that changes nothing.
pub(crate) fn embedded(
    program: Option<&skate_semantics::Program>,
    compiled: &skate_program::Compiled,
) -> Embedded {
    let Some(root) = program.and_then(|program| program.root.as_ref()) else {
        return Embedded::default();
    };
    let root = std::path::absolute(root).unwrap_or_else(|_| root.clone());
    let catalogs: Vec<_> = program
        .map(|program| program.catalogs.iter().collect())
        .unwrap_or_default();
    let mut patterns: Vec<(PathBuf, String)> = Vec::new();
    let mut folders: Vec<(PathBuf, String)> = Vec::new();
    for file in &compiled.code.embedded {
        if skate_semantics::embed::is_folder(&file.written) {
            let folder = file.written.trim_end_matches('/').to_string();
            folders.push((root.clone(), folder));
        } else if skate_semantics::embed::is_pattern(&file.written) {
            patterns.push((root.clone(), file.written.clone()));
        }
    }
    folders.sort();
    folders.dedup();
    for catalog in &catalogs {
        let folder = std::path::absolute(&catalog.root).unwrap_or_else(|_| catalog.root.clone());
        patterns.push((folder, format!("{}.*.mf2", catalog.prefix)));
    }
    patterns.sort();
    patterns.dedup();
    let read: Vec<(PathBuf, u64)> = compiled
        .code
        .embedded
        .iter()
        .map(|file| (root.join(&file.path), hash(&file.contents)))
        // The message catalogs `addMessages` read, built in as an
        // embedded file is.
        .chain(catalogs.iter().filter_map(|catalog| {
            let file = program?.files.get(catalog.id);
            Some((catalog.root.join(&file.name), hash(file.text.as_bytes())))
        }))
        .filter(|(path, _)| path.is_file())
        .collect();
    Embedded {
        files: read.iter().map(|(path, _)| path.clone()).collect(),
        patterns,
        folders,
        read: read.into_iter().collect(),
    }
}

/// Whether `path` is one `pattern` (from `folder`) matches, part by part.
fn matches(folder: &Path, pattern: &str, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(folder) else {
        return false;
    };
    let names: Vec<String> = rest
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let parts: Vec<&str> = pattern.split('/').collect();
    names.len() == parts.len()
        && parts
            .iter()
            .zip(&names)
            .all(|(part, name)| skate_semantics::embed::glob(part, name))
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
            [first @ .., last] if names.len() <= 3 => {
                format!("{} and {last}", first.join(", "))
            }
            [first, second, rest @ ..] => {
                format!("{first}, {second} and {} more files", rest.len())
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
        embedded_folders: Vec::new(),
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
            &not_watching(&format!("no thread to watch on: {error}")),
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
    /// Its folders, as real paths: anything under one may be a change.
    embedded_folders: Vec<PathBuf>,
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
        // An embedded folder and every folder below it: a file added
        // anywhere under it is part of the program.
        self.embedded_folders = self
            .embedded
            .folders
            .iter()
            .map(|(root, folder)| {
                let at = root.join(folder);
                std::fs::canonicalize(&at).unwrap_or(at)
            })
            .collect();
        for folder in &self.embedded_folders {
            if !folder.starts_with(&self.source_root) && folder.is_dir() {
                wanted.insert(folder.clone(), RecursiveMode::Recursive);
            }
        }
        for name in &self.names {
            if name.starts_with(&self.source_root)
                || self
                    .embedded_folders
                    .iter()
                    .any(|folder| name.starts_with(folder))
            {
                continue;
            }
            if let Some(folder) = name.parent().filter(|folder| folder.is_dir()) {
                wanted
                    .entry(folder.to_path_buf())
                    .or_insert(RecursiveMode::NonRecursive);
            }
        }
        // A pattern's folder before its first `*`: a new file there may
        // match it. With a `*` in a folder's part, the folders below too.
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
            let mode = if first + 1 < parts.len() {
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
    /// program: a watched file, a file a pattern matches, anything under
    /// an embedded folder, or a `.sk8` file (or a folder, which may hold
    /// some) under the source root.
    fn concerns(&self, path: &Path) -> bool {
        if self.names.contains(path)
            || self
                .patterns
                .iter()
                .any(|(folder, pattern)| matches(folder, pattern, path))
            || self
                .embedded_folders
                .iter()
                .any(|folder| path.starts_with(folder))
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

    fn run(
        mut self,
        mut watcher: impl Watcher,
        events: &Receiver<notify::Result<notify::Event>>,
        reloader: &Reloader,
        log: &Log,
    ) {
        loop {
            // The first notification that may matter, then quiet.
            loop {
                let Ok(event) = events.recv() else { return };
                if self.matters(&event) {
                    break;
                }
            }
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
            if let Err(error) = self.watch(&mut watcher) {
                log.line(
                    Level::Warning,
                    &format!("{error}: a change there won't be seen until another file changes"),
                );
            }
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

    /// A file a build embedded is recorded as that build read it: saved
    /// again before the watcher records it, it's a change, where reading
    /// it then took the new bytes as built and the save was never
    /// rebuilt for. A file the build didn't read is read as it is.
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
            folders: Vec::new(),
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
            "a.css, src/b.sk8 and src/c.sk8"
        );
        assert_eq!(
            sources.phrase(&paths(&["a.css", "src/b.sk8", "src/c.sk8", "src/d.sk8"])),
            "a.css, src/b.sk8 and 2 more files"
        );
    }
}
