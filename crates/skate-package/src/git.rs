//! Reading packages from git repositories, through the system's `git`.
//!
//! Nothing a repository contains is ever run: hooks are switched off on
//! every call, and a package's files are written out with no checkout of
//! a working tree, so there is no step where a package's code could run
//! (no install scripts, ever).

use std::path::{Path, PathBuf};
use std::process::Command;

use skate_config::Version;

/// A local mirror of one repository, under the package cache.
pub struct Mirror {
    dir: PathBuf,
}

/// One version tag: `v1.4.0`, the commit it names, and when it was made.
#[derive(Debug, Clone)]
pub struct Tagged {
    pub version: Version,
    pub commit: String,
    /// RFC 3339, the tag's (or its commit's) time: set by the author.
    pub published: String,
}

fn git(dir: Option<&Path>) -> Command {
    let mut command = Command::new("git");
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "advice.detachedHead=false",
        ])
        .env("GIT_TERMINAL_PROMPT", "0");
    // Run from a git hook, these would aim every command at that
    // repository instead of the mirror.
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        command.env_remove(name);
    }
    if let Some(dir) = dir {
        command.arg("--git-dir").arg(dir);
    }
    command
}

fn run(mut command: Command, what: &str) -> Result<String, String> {
    let output = command.output().map_err(|error| {
        format!("couldn't run `git` to {what}: {error}. Install git, or put it on PATH")
    })?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let message = String::from_utf8_lossy(&output.stderr);
        Err(format!("couldn't {what}: {}", message.trim()))
    }
}

impl Mirror {
    /// The mirror of `url`, cloned or brought up to date.
    pub fn open(url: &str) -> Result<Mirror, String> {
        let base = skate_lock::cache_dir()?
            .parent()
            .expect("the cache has a parent")
            .join("git");
        let dir = base.join(mirror_name(url));
        if dir.is_dir() {
            let mut command = git(Some(&dir));
            command.args(["fetch", "--quiet", "--force", "--tags", "--prune", "origin"]);
            run(command, &format!("fetch {url}"))?;
        } else {
            std::fs::create_dir_all(&base)
                .map_err(|error| format!("couldn't create {}: {error}", base.display()))?;
            // Run from the cache, never from wherever we were started, so
            // no enclosing repository is in reach.
            let mut command = git(None);
            command
                .current_dir(&base)
                .args(["clone", "--quiet", "--bare", "--no-tags", url])
                .arg(&dir);
            run(command, &format!("clone {url}"))?;
            let mut command = git(Some(&dir));
            command.args(["fetch", "--quiet", "--force", "--tags", "origin"]);
            run(command, &format!("fetch {url}'s tags"))?;
        }
        Ok(Mirror { dir })
    }

    /// Every `vMAJOR.MINOR.PATCH` tag, oldest version first. Other tags
    /// are ignored.
    pub fn versions(&self) -> Result<Vec<Tagged>, String> {
        let mut command = git(Some(&self.dir));
        command.args([
            "for-each-ref",
            "--format=%(refname:short) %(*objectname) %(objectname) %(creatordate:iso-strict)",
            "refs/tags",
        ]);
        let listing = run(command, "list the repository's tags")?;
        let mut found = Vec::new();
        for line in listing.lines() {
            let parts: Vec<&str> = line.split(' ').collect();
            let [name, peeled, object, date] = parts.as_slice() else {
                continue;
            };
            let Some(version) = name.strip_prefix('v').and_then(Version::parse) else {
                continue;
            };
            // An annotated tag points at a tag object; `*objectname` is
            // the commit it names. A lightweight tag is the commit.
            let commit = if peeled.is_empty() { object } else { peeled };
            found.push(Tagged {
                version,
                commit: commit.to_string(),
                published: date.to_string(),
            });
        }
        found.sort_by_key(|t| t.version);
        Ok(found)
    }

    /// Checks that `commit` is a whole id in this repository, `url`. Git
    /// reads the first 40 digits of a SHA-256 repository's 64 as a short
    /// id, which another commit could come to share.
    pub fn check_whole(&self, url: &str, commit: &str) -> Result<(), String> {
        let mut command = git(Some(&self.dir));
        command.args(["rev-parse", "--verify", "--quiet", commit]);
        let found = run(command, &format!("find commit {commit} in {url}"))
            .map_err(|_| format!("{url} has no commit {commit}"))?;
        let found = found.trim();
        if found != commit {
            return Err(format!(
                "`{commit}` is only the start of a commit id in {url}, whose ids have {} digits: write the whole id, `{found}`",
                found.len()
            ));
        }
        Ok(())
    }

    /// The time of a commit, RFC 3339.
    pub fn commit_time(&self, commit: &str) -> Result<String, String> {
        let mut command = git(Some(&self.dir));
        command.args(["log", "-1", "--format=%cI", commit]);
        Ok(run(command, &format!("read commit {commit}"))?
            .trim()
            .to_string())
    }

    /// Writes the files of `commit` into `dest`, without `.git`, and
    /// without running anything.
    pub fn export(&self, commit: &str, dest: &Path) -> Result<(), String> {
        if dest.is_dir() {
            return Ok(());
        }
        let partial = dest.with_extension("partial");
        let _ = std::fs::remove_dir_all(&partial);
        std::fs::create_dir_all(&partial)
            .map_err(|error| format!("couldn't create {}: {error}", partial.display()))?;
        let index = partial.with_extension("index");
        let mut command = git(Some(&self.dir));
        command
            .env("GIT_INDEX_FILE", &index)
            .arg("--work-tree")
            .arg(&partial)
            .args(["read-tree", commit]);
        run(command, &format!("read commit {commit}"))?;
        let mut command = git(Some(&self.dir));
        command
            .env("GIT_INDEX_FILE", &index)
            .arg("--work-tree")
            .arg(&partial)
            .args(["checkout-index", "--all", "--force"]);
        run(command, &format!("write out commit {commit}"))?;
        let _ = std::fs::remove_file(&index);
        std::fs::rename(&partial, dest)
            .map_err(|error| format!("couldn't move {} into place: {error}", dest.display()))
    }
}

/// A directory name for a repository's mirror: its URL, made safe.
fn mirror_name(url: &str) -> String {
    url.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}
