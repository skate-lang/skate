//! `skate.lock`, the tree hash and the package cache: exactly which code a
//! project's dependencies are, and where it is on this machine. The
//! format is specified on the lock file page, `tools/lock-file`.
//!
//! Nothing here fetches: `skate package` does, and everything else reads
//! the lock, finds each package in the cache and checks its hash.

mod paths;

use std::path::{Path, PathBuf};

use skate_config::{CAPABILITIES, Revision, Version};

pub use paths::{PathLibrary, read_path_libraries, read_path_libraries_text};

/// The lock file's name, beside `skate.toml`.
pub const FILE_NAME: &str = "skate.lock";

/// The lock format's version, its top-level `version`: 2 is the JSON
/// lock, and 1 was the same fields in TOML.
pub const VERSION: i64 = 2;

/// The lock: one entry per package in the program, sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lock {
    /// The packages fetched from git.
    pub packages: Vec<Locked>,
    /// The libraries read in place, through path dependencies.
    pub paths: Vec<LockedPath>,
}

/// A library read through a path dependency, which the lock records by
/// its folder alone: its files change with every edit, so there's no
/// version, commit or hash to hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedPath {
    pub name: String,
    /// Relative to the folder holding the lock, with `/` between
    /// folders.
    pub path: String,
}

/// One package in the lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    pub name: String,
    pub version: Version,
    pub git: String,
    pub commit: String,
    /// `sha512:…`, the tree hash.
    pub hash: String,
    /// When the version was published, RFC 3339; for git, the tag's or
    /// commit's time, which its author controls.
    pub published: String,
    /// Added with `--skip-release-age`, for this version only.
    pub skip_release_age: bool,
    pub capabilities: Vec<String>,
    pub dependencies: Vec<String>,
    /// The exported API's hash, for the semver check; empty when not
    /// recorded.
    pub api: String,
    /// The oldest Skate the package runs on, its `[project] skate`; empty
    /// in a lock written before packages named one.
    pub skate: String,
}

impl Lock {
    pub fn get(&self, name: &str) -> Option<&Locked> {
        self.packages.iter().find(|p| p.name == name)
    }

    /// The path dependency of this name.
    pub fn get_path(&self, name: &str) -> Option<&LockedPath> {
        self.paths.iter().find(|p| p.name == name)
    }

    /// Reads `skate.lock` beside `root`'s `skate.toml`; `Ok(None)` when
    /// there's none.
    pub fn read(root: &Path) -> Result<Option<Lock>, String> {
        let path = root.join(FILE_NAME);
        match std::fs::read_to_string(&path) {
            Ok(text) => Lock::parse(&text).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("couldn't read {}: {error}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Lock, String> {
        let damaged = |why: &str| {
            format!(
                "{FILE_NAME} is damaged: {why}; delete it and run `skate package fetch` to write it again"
            )
        };
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| damaged("it isn't valid JSON"))?;
        let table = value
            .as_object()
            .ok_or_else(|| damaged("it isn't a JSON object"))?;
        match table.get("version").and_then(|v| v.as_i64()) {
            Some(VERSION) => {}
            Some(other) => {
                return Err(format!(
                    "{FILE_NAME} is format {other}, which this Skate can't read: update Skate"
                ));
            }
            None => return Err(damaged("it has no `version`")),
        }
        let entries = match table.get("packages") {
            Some(serde_json::Value::Array(entries)) => entries.as_slice(),
            None => &[],
            Some(_) => return Err(damaged("`packages` isn't a list of objects")),
        };
        let mut packages = Vec::new();
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry
                .as_object()
                .ok_or_else(|| damaged("a package isn't an object"))?;
            if let Some(path) = entry.get("path") {
                let name = entry.get("name").and_then(|v| v.as_str());
                let (Some(name), Some(path)) = (name, path.as_str()) else {
                    return Err(damaged(
                        "a path dependency has no `name`, or its `path` isn't text",
                    ));
                };
                paths.push(LockedPath {
                    name: name.to_string(),
                    path: path.to_string(),
                });
                continue;
            }
            let text = |key: &str| -> Result<String, String> {
                entry
                    .get(key)
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .ok_or_else(|| damaged(&format!("a package has no `{key}`")))
            };
            let list = |key: &str| -> Vec<String> {
                entry
                    .get(key)
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|i| i.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let version = Version::parse(&text("version")?)
                .ok_or_else(|| damaged("a package's `version` isn't a version"))?;
            packages.push(Locked {
                name: text("name")?,
                version,
                git: text("git")?,
                commit: text("commit")?,
                hash: text("hash")?,
                published: text("published")?,
                skip_release_age: entry
                    .get("skipReleaseAge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                capabilities: list("capabilities"),
                dependencies: list("dependencies"),
                api: entry
                    .get("api")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                skate: entry
                    .get("skate")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        paths.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Lock { packages, paths })
    }

    /// The lock as JSON, in a fixed order with one value per line, so
    /// the same lock is always the same bytes and a change shows as a
    /// small diff.
    pub fn render(&self) -> String {
        let mut entries: Vec<(&str, String)> = self
            .packages
            .iter()
            .map(|p| (p.name.as_str(), render_package(p)))
            .chain(self.paths.iter().map(|p| (p.name.as_str(), render_path(p))))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        let rendered: Vec<String> = entries.into_iter().map(|(_, text)| text).collect();
        let list = if rendered.is_empty() {
            "[]".to_string()
        } else {
            format!("[\n{}\n  ]", rendered.join(",\n"))
        };
        format!("{{\n  \"version\": {VERSION},\n  \"packages\": {list}\n}}\n")
    }

    pub fn write(&self, root: &Path) -> Result<(), String> {
        let path = root.join(FILE_NAME);
        std::fs::write(&path, self.render())
            .map_err(|error| format!("couldn't write {}: {error}", path.display()))
    }
}

/// One package as a JSON object, indented to sit in the lock's
/// `packages`: its fields in the order `tools/lock-file.md` lists them,
/// the optional ones left out when they're empty.
fn render_package(p: &Locked) -> String {
    let mut fields = vec![
        ("name", quote(&p.name)),
        ("version", quote(&p.version.to_string())),
    ];
    if !p.skate.is_empty() {
        fields.push(("skate", quote(&p.skate)));
    }
    fields.push(("git", quote(&p.git)));
    fields.push(("commit", quote(&p.commit)));
    fields.push(("hash", quote(&p.hash)));
    fields.push(("published", quote(&p.published)));
    if p.skip_release_age {
        fields.push(("skipReleaseAge", "true".to_string()));
    }
    fields.push(("capabilities", list(&p.capabilities)));
    fields.push(("dependencies", list(&p.dependencies)));
    if !p.api.is_empty() {
        fields.push(("api", quote(&p.api)));
    }
    let lines: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("      {}: {value}", quote(key)))
        .collect();
    format!("    {{\n{}\n    }}", lines.join(",\n"))
}

/// A path dependency as a JSON object: its name and folder, nothing
/// more.
fn render_path(p: &LockedPath) -> String {
    format!(
        "    {{\n      \"name\": {},\n      \"path\": {}\n    }}",
        quote(&p.name),
        quote(&p.path)
    )
}

/// A JSON string.
fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("a string always encodes")
}

/// A JSON list of strings, sorted, one per line at a package field's
/// depth.
fn list(items: &[String]) -> String {
    if items.is_empty() {
        return "[]".to_string();
    }
    let mut sorted: Vec<&String> = items.iter().collect();
    sorted.sort();
    let lines: Vec<String> = sorted
        .iter()
        .map(|i| format!("        {}", quote(i)))
        .collect();
    format!("[\n{}\n      ]", lines.join(",\n"))
}

/// The tree hash of the files under `dir` (`tools/lock-file#tree-hash`).
pub fn tree_hash(dir: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    files.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut lines = String::new();
    for (relative, path) in &files {
        let contents = std::fs::read(path)
            .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
        lines.push_str(&hex(&sha512(&contents)));
        lines.push_str("  ");
        lines.push_str(relative);
        lines.push('\n');
    }
    Ok(format!("sha512:{}", hex(&sha512(lines.as_bytes()))))
}

fn walk(root: &Path, dir: &Path, found: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let kind = entry
            .file_type()
            .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
        if kind.is_symlink() {
            return Err(format!(
                "{} is a symbolic link, which a package can't hold",
                path.display()
            ));
        }
        if kind.is_dir() {
            walk(root, &path, found)?;
        } else if kind.is_file() {
            let relative = path
                .strip_prefix(root)
                .expect("under the root")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            found.push((relative, path));
        }
    }
    Ok(())
}

fn sha512(bytes: &[u8]) -> Vec<u8> {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA512, bytes)
        .as_ref()
        .to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where fetched packages are kept: `$SKATE_HOME/packages`, or
/// `~/.skate/packages`. One directory per package and commit, holding
/// its files without `.git`.
pub fn cache_dir() -> Result<PathBuf, String> {
    let home = match std::env::var_os("SKATE_HOME") {
        Some(home) => PathBuf::from(home),
        None => std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".skate"))
            .ok_or("can't find the package cache: set SKATE_HOME or HOME")?,
    };
    Ok(home.join("packages"))
}

/// Where a locked package's files are in the cache.
pub fn cached(name: &str, commit: &str) -> Result<PathBuf, String> {
    Ok(cache_dir()?.join(name.trim_start_matches('@')).join(commit))
}

/// A package ready to load: where its project is, and its manifest.
#[derive(Debug, Clone)]
pub struct Installed {
    pub name: String,
    pub version: Version,
    /// The package's directory (its `skate.toml`).
    pub root: PathBuf,
    pub config: skate_config::Config,
    /// How the lock records it: fetched from git, or read in place.
    pub origin: Origin,
}

/// Where an installed package's files come from.
#[derive(Debug, Clone)]
pub enum Origin {
    /// The package cache, as the lock records it.
    Locked(Box<Locked>),
    /// A library's own folder, through a path dependency: its path
    /// relative to the project's folder.
    Path(String),
}

/// The packages a project uses, from its lock, the cache and the
/// folders its path dependencies name, each git package checked against
/// its hash and the manifest. Never fetches: a package missing from the
/// cache, or a lock that doesn't match `skate.toml`, is an error naming
/// the command that fixes it.
pub fn installed(root: &Path, config: &skate_config::Config) -> Result<Vec<Installed>, String> {
    if config.dependencies.is_empty() {
        return Ok(Vec::new());
    }
    // A path dependency's problems are shown against the file on disk,
    // which is what `config` was read from.
    let libraries = if config.dependencies.iter().any(|d| d.path().is_some()) {
        let path = root.join(skate_config::FILE_NAME);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
        read_path_libraries_text(root, &text)?
    } else {
        Vec::new()
    };
    let lock = Lock::read(root)?
        .ok_or_else(|| format!("{FILE_NAME} is missing: run `skate package fetch` to write it"))?;
    let disagree = |name: &str| {
        format!("skate.toml and {FILE_NAME} disagree about `{name}`: run `skate package fetch`")
    };
    for dependency in &config.dependencies {
        let matches = match dependency.git() {
            Some((git, at)) => lock.get(&dependency.name).is_some_and(|locked| {
                locked.git == git
                    && match at {
                        Revision::Version(version) => locked.version == *version,
                        Revision::Commit(commit) => &locked.commit == commit,
                    }
            }),
            None => libraries.iter().any(|library| {
                library.name == dependency.name
                    && lock
                        .get_path(&library.name)
                        .is_some_and(|locked| locked.path == library.path)
            }),
        };
        if !matches {
            return Err(disagree(&dependency.name));
        }
    }
    // A library read in place can change what it depends on at any
    // edit: everything it lists has to be locked too. Its git packages
    // are chosen with the rest, so the one locked may be a later
    // compatible version than it asks for.
    for library in &libraries {
        for dependency in &library.config.dependencies {
            let matches = match dependency.git() {
                Some((git, at)) => lock.get(&dependency.name).is_some_and(|locked| {
                    locked.git == git
                        && match at {
                            Revision::Version(version) => {
                                locked.version >= *version && locked.version.compatible(*version)
                            }
                            Revision::Commit(commit) => &locked.commit == commit,
                        }
                }),
                None => libraries.iter().any(|other| {
                    other.name == dependency.name
                        && lock
                            .get_path(&other.name)
                            .is_some_and(|locked| locked.path == other.path)
                }),
            };
            if !matches {
                return Err(format!(
                    "`{}` (in {}) depends on `{}`, and {FILE_NAME} doesn't record the same dependency: run `skate package fetch`",
                    library.name, library.path, dependency.name
                ));
            }
        }
    }
    let mut found = Vec::new();
    for locked in &lock.packages {
        let dir = cached(&locked.name, &locked.commit)?;
        if !dir.is_dir() {
            return Err(format!(
                "`{}` {} isn't in the package cache: run `skate package fetch`",
                locked.name, locked.version
            ));
        }
        let hash = tree_hash(&dir)?;
        if hash != locked.hash {
            return Err(format!(
                "`{}` {} in the package cache doesn't match {FILE_NAME}'s hash: its files changed after it was fetched. Delete {} and run `skate package fetch`",
                locked.name,
                locked.version,
                dir.display()
            ));
        }
        let manifest = skate_config::read(&dir.join(skate_config::FILE_NAME))?;
        // A package names the Skate it's written for, as a project does,
        // and this Skate runs it only when it would run a project naming
        // the same: otherwise its code may be what this Skate can't read.
        if let Some(refusal) = manifest.refusal() {
            let running = skate_config::read_current_minor();
            let wrote = if refusal.code == "E0718" {
                "doesn't say which Skate it's written for".to_string()
            } else {
                format!(
                    "is written for Skate {}, and this is Skate {running}",
                    manifest.config.project.skate
                )
            };
            return Err(format!(
                "`{}` {} {wrote}: use a version of the package written for Skate {running}",
                locked.name, locked.version
            ));
        }
        found.push(Installed {
            name: locked.name.clone(),
            version: locked.version,
            root: dir,
            config: manifest.config,
            origin: Origin::Locked(Box::new(locked.clone())),
        });
    }
    for library in libraries {
        let version = library
            .config
            .package
            .as_ref()
            .map(|p| p.version)
            .expect("a path dependency has `[package]`");
        found.push(Installed {
            name: library.name,
            version,
            root: library.root,
            config: library.config,
            origin: Origin::Path(library.path),
        });
    }
    Ok(found)
}

/// Whether every name is a capability.
pub fn known_capabilities(names: &[String]) -> bool {
    names.iter().all(|n| CAPABILITIES.contains(&n.as_str()))
}

#[cfg(test)]
mod tests;
