//! `skate.lock`, the tree hash and the package cache: exactly which code a
//! project's dependencies are, and where it is on this machine. The
//! format is specified in `docs/packages.md`.
//!
//! Nothing here fetches: `skate package` does, and everything else reads
//! the lock, finds each package in the cache and checks its hash.

use std::path::{Path, PathBuf};

use skate_config::{CAPABILITIES, Version};

/// The lock file's name, beside `skate.toml`.
pub const FILE_NAME: &str = "skate.lock";

/// The lock: one entry per package in the program, sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lock {
    pub packages: Vec<Locked>,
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
            format!("{FILE_NAME} is damaged: {why}; run `skate package fetch` to rewrite it")
        };
        let table: toml::Table = text.parse().map_err(|_| damaged("it isn't valid TOML"))?;
        match table.get("version").and_then(|v| v.as_integer()) {
            Some(1) => {}
            Some(other) => {
                return Err(format!(
                    "{FILE_NAME} is format {other}, which this Skate can't read: update Skate"
                ));
            }
            None => return Err(damaged("it has no `version`")),
        }
        let mut packages = Vec::new();
        let entries = match table.get("package") {
            Some(toml::Value::Array(entries)) => entries.clone(),
            None => Vec::new(),
            Some(_) => return Err(damaged("`package` isn't a list of tables")),
        };
        for entry in entries {
            let entry = entry
                .as_table()
                .ok_or_else(|| damaged("a package isn't a table"))?;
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
        Ok(Lock { packages })
    }

    /// The lock as TOML, in a fixed order so a change shows as a small
    /// diff.
    pub fn render(&self) -> String {
        let mut out = String::from(
            "# Written by `skate package`; don't edit it. It records exactly which\n# code this project's dependencies are.\nversion = 1\n",
        );
        let mut packages = self.packages.clone();
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        for p in &packages {
            out.push_str("\n[[package]]\n");
            out.push_str(&format!("name = {}\n", quote(&p.name)));
            out.push_str(&format!("version = {}\n", quote(&p.version.to_string())));
            if !p.skate.is_empty() {
                out.push_str(&format!("skate = {}\n", quote(&p.skate)));
            }
            out.push_str(&format!("git = {}\n", quote(&p.git)));
            out.push_str(&format!("commit = {}\n", quote(&p.commit)));
            out.push_str(&format!("hash = {}\n", quote(&p.hash)));
            out.push_str(&format!("published = {}\n", quote(&p.published)));
            if p.skip_release_age {
                out.push_str("skipReleaseAge = true\n");
            }
            out.push_str(&format!("capabilities = {}\n", list(&p.capabilities)));
            out.push_str(&format!("dependencies = {}\n", list(&p.dependencies)));
            if !p.api.is_empty() {
                out.push_str(&format!("api = {}\n", quote(&p.api)));
            }
        }
        out
    }

    pub fn write(&self, root: &Path) -> Result<(), String> {
        let path = root.join(FILE_NAME);
        std::fs::write(&path, self.render())
            .map_err(|error| format!("couldn't write {}: {error}", path.display()))
    }
}

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list(items: &[String]) -> String {
    let mut sorted: Vec<&String> = items.iter().collect();
    sorted.sort();
    format!(
        "[{}]",
        sorted
            .iter()
            .map(|i| quote(i))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The tree hash of the files under `dir` (`docs/packages.md`).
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
    pub locked: Locked,
    /// The package's directory (its `skate.toml`).
    pub root: PathBuf,
    pub config: skate_config::Config,
}

/// The packages a project uses, from its lock and the cache, each
/// checked against its hash and the manifest. Never fetches: a package
/// missing from the cache, or a lock that doesn't match `skate.toml`, is
/// an error naming the command that fixes it.
pub fn installed(root: &Path, config: &skate_config::Config) -> Result<Vec<Installed>, String> {
    if config.dependencies.is_empty() {
        return Ok(Vec::new());
    }
    let lock = Lock::read(root)?
        .ok_or_else(|| format!("{FILE_NAME} is missing: run `skate package fetch` to write it"))?;
    for dependency in &config.dependencies {
        let matches = lock.get(&dependency.name).is_some_and(|locked| {
            locked.git == dependency.git
                && match &dependency.at {
                    skate_config::Revision::Version(version) => locked.version == *version,
                    skate_config::Revision::Commit(commit) => &locked.commit == commit,
                }
        });
        if !matches {
            return Err(format!(
                "skate.toml and {FILE_NAME} disagree about `{}`: run `skate package fetch`",
                dependency.name
            ));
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
            let running = skate_config::toolchain();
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
            locked: locked.clone(),
            root: dir,
            config: manifest.config,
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
