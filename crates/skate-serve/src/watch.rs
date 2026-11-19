//! Watching a project's files under the development profile, and
//! rebuilding when one changes (decisions: *Serving: startup & reload*,
//! its watch mode). Production never watches, and there's no setting or
//! flag: the built-in `development` profile does, always.
//!
//! The server watches `skate.toml`, the folders under the source root
//! (so a file saved there is seen, though it counts only once something
//! the entrypoint reaches imports it) and every file `embedFile` names.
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
    let bytes = std::fs::read(path).ok()?;
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(&bytes);
    Some(hasher.finish())
}

/// The files `embedFile` and `addMessages` read for `compiled`, as
/// paths: each embedded file from the project's folder, which is where a
/// project's own `embedFile` paths start, and each catalog from the
/// folder its prefix starts from. A path a package embeds starts from the package's folder, in
/// the package cache, which doesn't change; one that happens to name a
/// file in the project's folder too is watched there, which costs a
/// rebuild that changes nothing.
pub(crate) fn embedded(
    program: Option<&skate_semantics::Program>,
    compiled: &skate_program::Compiled,
) -> Vec<PathBuf> {
    let Some(root) = program.and_then(|program| program.root.as_ref()) else {
        return Vec::new();
    };
    let root = std::path::absolute(root).unwrap_or_else(|_| root.clone());
    let catalogs = program.into_iter().flat_map(|program| {
        program
            .catalogs
            .iter()
            .map(|catalog| catalog.root.join(&program.files.get(catalog.id).name))
    });
    compiled
        .code
        .embedded
        .iter()
        .map(|file| root.join(&file.path))
        // The message catalogs `addMessages` read, built in as an
        // embedded file is.
        .chain(catalogs)
        .filter(|path| path.is_file())
        .collect()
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

    /// What `skate.toml`, the `.sk8` files a build holds and `embedded`
    /// hold now. The files are worked out again each time, from the
    /// entrypoint's imports as they stand, so a save that imports a new
    /// file brings it in and a file nothing imports is never a change.
    /// With a `skate.toml` that can't be read, it's every file under the
    /// source root.
    fn scan(&self, embedded: &[PathBuf]) -> Snapshot {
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
        for path in embedded {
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
    embedded: Vec<PathBuf>,
}

impl Start {
    /// Reads the files for the build about to compile `config`'s
    /// project: read first, so a save during the build is a change.
    pub(crate) fn before_build(config: &Path) -> Option<Start> {
        let sources = Sources::read(config, None)?;
        let snapshot = sources.scan(&[]);
        Some(Start {
            sources,
            snapshot,
            embedded: Vec::new(),
        })
    }

    /// The build is done, and embedded `embedded`.
    pub(crate) fn built(mut self, embedded: Vec<PathBuf>) -> Start {
        for path in &embedded {
            self.snapshot.add(path);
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
    /// The files the last build that compiled embedded.
    embedded: Vec<PathBuf>,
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
    /// program: a watched file, or a `.sk8` file (or a folder, which may
    /// hold some) under the source root.
    fn concerns(&self, path: &Path) -> bool {
        if self.names.contains(path) {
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
            if let Some(embedded) = reloader.rebuild(&self.sources.phrase(&changed)) {
                // Read after the build, as near to what it embedded as
                // the watcher can tell.
                for path in &embedded {
                    if !self.embedded.contains(path) {
                        self.snapshot.add(path);
                    }
                }
                for path in &self.embedded {
                    if !embedded.contains(path) && !path.extension().is_some_and(|e| e == "sk8") {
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
