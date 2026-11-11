//! Choosing which version of each package a program uses: Go's minimal
//! version selection. Every requirement names an exact version, which
//! counts as a minimum; each package gets the newest version anything
//! requires, and nothing newer. Two versions that aren't compatible
//! (another major, or below 1.0 another minor) are an error, never two
//! copies.

use std::collections::BTreeMap;
use std::path::PathBuf;

use skate_config::{Config, Revision, Version};

use crate::git::{Mirror, Tagged};

/// A package as chosen: where it came from, and its files in the cache.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub name: String,
    pub git: String,
    pub version: Version,
    pub commit: String,
    pub published: String,
    pub dir: PathBuf,
    pub config: Config,
    pub hash: String,
}

/// One requirement: who asked, for what.
#[derive(Debug, Clone)]
struct Wanted {
    git: String,
    at: Revision,
    by: String,
}

/// Resolves `project`'s dependencies and everything they pull in,
/// fetching what isn't in the cache. `pinned` keeps a commit already in
/// the lock for a version, so `fetch` reproduces it exactly.
pub fn resolve(project: &Config, pinned: &skate_lock::Lock) -> Result<Vec<Resolved>, String> {
    let mut wanted: BTreeMap<String, Vec<Wanted>> = BTreeMap::new();
    for dependency in &project.dependencies {
        wanted
            .entry(dependency.name.clone())
            .or_default()
            .push(Wanted {
                git: dependency.git.clone(),
                at: dependency.at.clone(),
                by: "this project".to_string(),
            });
    }
    let mut chosen: BTreeMap<String, Resolved> = BTreeMap::new();
    let mut mirrors: BTreeMap<String, Vec<Tagged>> = BTreeMap::new();
    // Until nothing changes: choose each package's version from every
    // requirement, read the chosen versions' own requirements, repeat.
    loop {
        let mut changed = false;
        // A package nothing asks for any more is dropped.
        wanted.retain(|_, list| !list.is_empty());
        chosen.retain(|name, _| wanted.contains_key(name));
        let names: Vec<String> = wanted.keys().cloned().collect();
        for name in names {
            let requirements = wanted[&name].clone();
            let (git, at) = choose(&name, &requirements)?;
            let current = chosen.get(&name);
            let same = current.is_some_and(|c| {
                c.git == git
                    && match &at {
                        Revision::Version(v) => c.version == *v,
                        Revision::Commit(commit) => &c.commit == commit,
                    }
            });
            if same {
                continue;
            }
            let resolved = fetch(&name, &git, &at, pinned, &mut mirrors)?;
            // The version it replaces no longer asks for anything.
            if let Some(old) = current {
                let old_by = format!("`{name}` {}", old.version);
                for list in wanted.values_mut() {
                    list.retain(|w| w.by != old_by);
                }
            }
            for dependency in &resolved.config.dependencies {
                let list = wanted.entry(dependency.name.clone()).or_default();
                let by = format!("`{name}` {}", resolved.version);
                if !list.iter().any(|w| w.by == by && w.git == dependency.git) {
                    list.push(Wanted {
                        git: dependency.git.clone(),
                        at: dependency.at.clone(),
                        by,
                    });
                }
            }
            chosen.insert(name, resolved);
            changed = true;
        }
        if !changed {
            break;
        }
    }
    Ok(chosen.into_values().collect())
}

/// The version (or commit) every requirement for `name` agrees on.
fn choose(name: &str, requirements: &[Wanted]) -> Result<(String, Revision), String> {
    let git = &requirements[0].git;
    if let Some(other) = requirements.iter().find(|w| &w.git != git) {
        return Err(format!(
            "`{name}` is required from two repositories: {git} ({}) and {} ({}). One package comes from one source",
            requirements[0].by, other.git, other.by
        ));
    }
    let commits: Vec<&Wanted> = requirements
        .iter()
        .filter(|w| matches!(w.at, Revision::Commit(_)))
        .collect();
    if let Some(first) = commits.first() {
        if requirements.len() > commits.len() || commits.iter().any(|w| w.at != first.at) {
            let described: Vec<String> = requirements
                .iter()
                .map(|w| format!("{} wants {}", w.by, w.at))
                .collect();
            return Err(format!(
                "`{name}` is pinned to a commit, and other requirements disagree: {}. Pin every requirement to the same commit, or use versions",
                described.join("; ")
            ));
        }
        return Ok((git.clone(), first.at.clone()));
    }
    let versions: Vec<(Version, &str)> = requirements
        .iter()
        .filter_map(|w| match w.at {
            Revision::Version(v) => Some((v, w.by.as_str())),
            Revision::Commit(_) => None,
        })
        .collect();
    let (newest, _) = *versions.iter().max_by_key(|(v, _)| *v).expect("a version");
    if let Some((other, by)) = versions.iter().find(|(v, _)| !v.compatible(newest)) {
        let (_, newest_by) = versions.iter().find(|(v, _)| *v == newest).expect("newest");
        return Err(format!(
            "`{name}` is required as {other} by {by} and as {newest} by {newest_by}, which aren't compatible (line {} and line {}). A program holds one version of a package",
            other.line(),
            newest.line()
        ));
    }
    Ok((git.clone(), Revision::Version(newest)))
}

fn fetch(
    name: &str,
    git: &str,
    at: &Revision,
    pinned: &skate_lock::Lock,
    mirrors: &mut BTreeMap<String, Vec<Tagged>>,
) -> Result<Resolved, String> {
    // A version already locked, and in the cache, needs no network.
    if let Revision::Version(version) = at
        && let Some(locked) = pinned.get(name)
        && locked.git == git
        && locked.version == *version
    {
        let dir = skate_lock::cached(name, &locked.commit)?;
        if dir.is_dir() {
            return finish(name, git, *version, &locked.commit, &locked.published, dir);
        }
    }
    let mirror = Mirror::open(git)?;
    let (version, commit, published) = match at {
        Revision::Version(version) => {
            let tags = match mirrors.get(git) {
                Some(tags) => tags.clone(),
                None => {
                    let tags = mirror.versions()?;
                    mirrors.insert(git.to_string(), tags.clone());
                    tags
                }
            };
            let tag = tags.iter().find(|t| t.version == *version).ok_or_else(|| {
                let newest = tags.last().map(|t| t.version.to_string());
                format!(
                    "{git} has no tag `v{version}` for `{name}`{}",
                    newest
                        .map(|n| format!(": its newest version is {n}"))
                        .unwrap_or_else(|| ": it has no version tags".to_string())
                )
            })?;
            (Some(*version), tag.commit.clone(), tag.published.clone())
        }
        Revision::Commit(commit) => (None, commit.clone(), mirror.commit_time(commit)?),
    };
    let dir = skate_lock::cached(name, &commit)?;
    mirror.export(&commit, &dir)?;
    let manifest = read_manifest(name, &dir)?;
    let own = manifest.package.as_ref().expect("checked").version;
    if let Some(version) = version
        && own != version
    {
        return Err(format!(
            "`{name}`'s tag v{version} holds a skate.toml saying version {own}: the tag and the package disagree"
        ));
    }
    finish(name, git, own, &commit, &published, dir)
}

fn finish(
    name: &str,
    git: &str,
    version: Version,
    commit: &str,
    published: &str,
    dir: PathBuf,
) -> Result<Resolved, String> {
    let config = read_manifest(name, &dir)?;
    let hash = skate_lock::tree_hash(&dir)?;
    Ok(Resolved {
        name: name.to_string(),
        git: git.to_string(),
        version,
        commit: commit.to_string(),
        published: published.to_string(),
        dir,
        config,
        hash,
    })
}

/// A fetched package's `skate.toml`, which must make it the library it
/// was asked for.
fn read_manifest(name: &str, dir: &std::path::Path) -> Result<Config, String> {
    let path = dir.join(skate_config::FILE_NAME);
    if !path.is_file() {
        return Err(format!(
            "`{name}` has no skate.toml, so it isn't a Skate package"
        ));
    }
    let read = skate_config::read(&path)?;
    if read
        .diagnostics
        .iter()
        .any(|d| d.level == skate_diagnostics::Level::Error)
    {
        return Err(format!(
            "`{name}`'s skate.toml has mistakes; its author has to fix them"
        ));
    }
    match &read.config.package {
        Some(package) if package.name == name => Ok(read.config),
        Some(package) => Err(format!(
            "the repository for `{name}` holds the package `{}`",
            package.name
        )),
        None => Err(format!(
            "`{name}`'s skate.toml has no `[package]`, so it's an app, not a library"
        )),
    }
}
