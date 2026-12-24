//! `skate package`: adding, removing, fetching and upgrading a project's
//! dependencies. Every command ends the same way: the versions are
//! resolved, each package's capabilities are inferred and checked against
//! what it declares and what the project granted, and versions younger
//! than `minimumReleaseAge` are refused. Only then are `skate.toml` and
//! `skate.lock` written.

pub mod git;
pub mod manifest;
pub mod resolve;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use skate_config::{Config, Revision, Version};
use skate_lock::{Lock, Locked, LockedPath};

/// How a command was asked to run.
#[derive(Default, Clone)]
pub struct Options {
    /// Capabilities granted on the command line, for the package being
    /// added (or every direct dependency, for `upgrade --write`).
    pub allow: Option<Vec<String>>,
    /// `add … --skip-release-age`: the package being added may be younger
    /// than `minimumReleaseAge`.
    pub skip_release_age: Option<String>,
    /// The package `add` is adding or changing, whose grant may be asked
    /// for.
    pub adding: Option<String>,
    /// Ask in the terminal when a grant is missing.
    pub interactive: bool,
}

/// What a command reports, line by line, on standard error. The block
/// of capability changes is part of it.
pub struct Outcome {
    pub lines: Vec<String>,
}

/// The project whose `skate.toml` is in `start` or above it, the
/// nearest, whatever its `source` holds: `skate package` is run in a
/// folder to mean a project, not given a file that one claims.
pub fn find_project(start: &Path) -> Result<PathBuf, String> {
    let mut dir = Some(start);
    while let Some(current) = dir {
        if current.join(skate_config::FILE_NAME).is_file() {
            return Ok(current.to_path_buf());
        }
        dir = current.parent();
    }
    Err(format!(
        "there's no {} here or above: run this inside a project",
        skate_config::FILE_NAME
    ))
}

fn read_text(root: &Path) -> Result<String, String> {
    let path = root.join(skate_config::FILE_NAME);
    std::fs::read_to_string(&path)
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))
}

fn parse(text: &str) -> Result<Config, String> {
    let mut files = skate_diagnostics::Files::new();
    let file = files.add(skate_config::FILE_NAME, text);
    let (config, diagnostics) = skate_config::parse(text, file);
    if diagnostics
        .iter()
        .any(|d| d.level == skate_diagnostics::Level::Error)
    {
        return Err(format!(
            "skate.toml has mistakes; fix them first:\n{}",
            skate_diagnostics::render_human(&diagnostics, &files, false)
        ));
    }
    Ok(config)
}

/// Where `add` takes a package from.
#[derive(Debug, Clone, Copy)]
pub enum Adding<'a> {
    /// `<git url> [<version or commit>]`.
    Git { git: &'a str, at: Option<&'a str> },
    /// `--path ../shared`: a library's folder, read in place.
    Path(&'a str),
}

/// `skate package add <name> <git> [<version or commit>]`, or
/// `skate package add <name> --path <folder>`.
pub fn add(
    root: &Path,
    name: &str,
    source: Adding<'_>,
    options: &Options,
) -> Result<Outcome, String> {
    if !skate_config::is_package_name(name) || name.starts_with("@skate.") {
        return Err(format!(
            "`{name}` isn't a package you can add: a package is `@scope.name`, and `@skate` comes with Skate"
        ));
    }
    let text = read_text(root)?;
    let config = parse(&text)?;
    let existing_allow = config
        .dependencies
        .iter()
        .find(|d| d.name == name)
        .map(|d| d.allow.clone())
        .unwrap_or_default();
    let (git, at) = match source {
        Adding::Git { git, at } => (git, at),
        Adding::Path(path) => {
            if path.contains('\'') {
                return Err(format!(
                    "`{path}` holds a `'`, which skate.toml can't hold in a path: rename the folder"
                ));
            }
            let line = manifest::entry(name, &format!("path = '{path}'"), &existing_allow);
            let changed = manifest::set(&text, name, &line);
            let mut options = options.clone();
            options.adding = Some(name.to_string());
            return sync(root, &changed, &options);
        }
    };
    if name.starts_with(&format!("{}.", skate_config::LOCAL)) {
        return Err(format!(
            "`{name}` is never published, so it can't come from a repository: add it from its folder with `skate package add {name} --path ../…`"
        ));
    }
    let revision = match at {
        Some(text) if skate_config::is_commit_id(text) => {
            format!("commit = '{}'", text.to_ascii_lowercase())
        }
        Some(text) => {
            let version = Version::parse(text.trim_start_matches('v'))
                .ok_or_else(|| format!("`{text}` isn't a version (`1.4.0`) or a full commit"))?;
            format!("version = '{version}'")
        }
        None => {
            // The newest version old enough to be accepted.
            let mirror = git::Mirror::open(git)?;
            let tags = mirror.versions()?;
            let minimum = config.package_policy.minimum_release_age;
            let skip = options.skip_release_age.as_deref() == Some(name);
            let chosen = tags
                .iter()
                .rev()
                .find(|t| skip || old_enough(&t.published, minimum))
                .ok_or_else(|| {
                    if tags.is_empty() {
                        format!("{git} has no version tags (`v1.4.0`): name a commit instead")
                    } else {
                        format!(
                            "every version of `{name}` is younger than minimumReleaseAge ({}): wait, or name one with --skip-release-age",
                            skate_config::show_duration(minimum)
                        )
                    }
                })?;
            format!("version = '{}'", chosen.version)
        }
    };
    let line = manifest::entry(name, &format!("git = '{git}', {revision}"), &existing_allow);
    let changed = manifest::set(&text, name, &line);
    let mut options = options.clone();
    options.adding = Some(name.to_string());
    sync(root, &changed, &options)
}

/// `skate package remove <name>`.
pub fn remove(root: &Path, name: &str) -> Result<Outcome, String> {
    let text = read_text(root)?;
    let config = parse(&text)?;
    if !config.dependencies.iter().any(|d| d.name == name) {
        return Err(format!("`{name}` isn't a dependency of this project"));
    }
    let changed = manifest::remove(&text, name);
    sync(root, &changed, &Options::default())
}

/// `skate package fetch`: the lock written or followed, and every
/// package in the cache.
pub fn fetch(root: &Path) -> Result<Outcome, String> {
    let text = read_text(root)?;
    sync(root, &text, &Options::default())
}

/// `skate package upgrade [--write]`: the newer versions of each direct
/// dependency; with `write`, each moved to its newest compatible version
/// old enough to accept.
pub fn upgrade(root: &Path, write: bool, options: &Options) -> Result<Outcome, String> {
    let text = read_text(root)?;
    let config = parse(&text)?;
    let mut lines = Vec::new();
    let mut changed = text.clone();
    let minimum = config.package_policy.minimum_release_age;
    for dependency in &config.dependencies {
        let Some((git, at)) = dependency.git() else {
            lines.push(format!(
                "{}: read from its folder, {}, so it has no versions to upgrade",
                dependency.name,
                dependency.path().unwrap_or_default()
            ));
            continue;
        };
        let Revision::Version(current) = *at else {
            lines.push(format!(
                "{}: pinned to a commit; change it with `skate package add`",
                dependency.name
            ));
            continue;
        };
        let tags = git::Mirror::open(git)?.versions()?;
        let accepted: Vec<&git::Tagged> = tags
            .iter()
            .filter(|t| old_enough(&t.published, minimum))
            .collect();
        let compatible = accepted
            .iter()
            .filter(|t| t.version > current && t.version.compatible(current))
            .map(|t| t.version)
            .max();
        let newest = accepted
            .iter()
            .filter(|t| t.version > current && !t.version.compatible(current))
            .map(|t| t.version)
            .max();
        let mut line = format!("{} {current}", dependency.name);
        match compatible {
            Some(v) => line.push_str(&format!(": {v} is compatible")),
            None => line.push_str(": up to date"),
        }
        if let Some(v) = newest {
            line.push_str(&format!(
                "; {v} is a new major version (`skate package add {} {git} {v}`)",
                dependency.name
            ));
        }
        lines.push(line);
        if write && let Some(v) = compatible {
            let entry = manifest::entry(
                &dependency.name,
                &format!("git = '{git}', version = '{v}'"),
                &dependency.allow,
            );
            changed = manifest::set(&changed, &dependency.name, &entry);
        }
    }
    if !write {
        lines.push(
            "Nothing changed: `skate package upgrade --write` applies the compatible versions."
                .to_string(),
        );
        return Ok(Outcome { lines });
    }
    let mut outcome = sync(root, &changed, options)?;
    lines.append(&mut outcome.lines);
    Ok(Outcome { lines })
}

fn old_enough(published: &str, minimum: std::time::Duration) -> bool {
    let Ok(at) = published.parse::<jiff::Timestamp>() else {
        return false;
    };
    let age = jiff::Timestamp::now().duration_since(at);
    age.as_secs() >= 0 && age.unsigned_abs() >= minimum
}

/// Resolves `text`'s dependencies and, if everything is acceptable,
/// writes it to `skate.toml` and the lock to `skate.lock`.
fn sync(root: &Path, text: &str, options: &Options) -> Result<Outcome, String> {
    let config = parse(text)?;
    let old = Lock::read(root)?.unwrap_or_default();
    let resolve::Resolution {
        packages: resolved,
        libraries,
    } = resolve::resolve(root, text, &config, &old)?;
    let mut lines = Vec::new();

    // Capabilities: inferred from the code of each package, and of each
    // library read in place. A library's own `capabilities` list isn't
    // checked here: `skate check` in the library's folder does that. In
    // this project, only the grant decides what the library may do.
    let (inferred, shown) = infer(&resolved, &libraries, &config)?;
    let evidence_of = |chain: &str, used: &skate_semantics::capabilities::Use| {
        let file = shown.get(used.file);
        format!(
            "{chain}: {}  {}  {}:{} (in `{}`)",
            used.capability,
            used.through,
            file.name,
            file.position(used.at.start).line,
            used.function
        )
    };
    for package in &resolved {
        let declared: BTreeSet<&str> = package
            .config
            .package
            .as_ref()
            .map(|p| p.capabilities.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let found: BTreeSet<&str> = inferred[&package.name]
            .iter()
            .map(|u| u.capability)
            .collect();
        if declared != found {
            return Err(format!(
                "`{}` {} declares `capabilities` [{}] but its code needs [{}]: its author has to correct `capabilities` in its skate.toml",
                package.name,
                package.version,
                declared.iter().copied().collect::<Vec<_>>().join(", "),
                found.iter().copied().collect::<Vec<_>>().join(", "),
            ));
        }
    }

    // Capability changes since the lock, in a block that stands out.
    let mut loud = Vec::new();
    for package in &resolved {
        let now: BTreeSet<&str> = inferred[&package.name]
            .iter()
            .map(|u| u.capability)
            .collect();
        let Some(before) = old.get(&package.name) else {
            continue;
        };
        let was: BTreeSet<&str> = before.capabilities.iter().map(String::as_str).collect();
        let added: Vec<&str> = now.difference(&was).copied().collect();
        let removed: Vec<&str> = was.difference(&now).copied().collect();
        if !added.is_empty() || !removed.is_empty() {
            loud.push(format!(
                "  {} {} -> {}: {}{}",
                package.name,
                before.version,
                package.version,
                if added.is_empty() {
                    String::new()
                } else {
                    format!("NOW NEEDS {}", added.join(", "))
                },
                if removed.is_empty() {
                    String::new()
                } else {
                    format!(
                        "{}no longer needs {}",
                        if added.is_empty() { "" } else { "; " },
                        removed.join(", ")
                    )
                }
            ));
        }
    }
    if !loud.is_empty() {
        lines.push("!!! PERMISSIONS CHANGED !!!".to_string());
        lines.append(&mut loud);
        lines.push("!!! Review these before you allow anything new !!!".to_string());
    }

    // Grants: each direct dependency's subtree must fit what it's allowed.
    let by_name: BTreeMap<&str, &Config> = resolved
        .iter()
        .map(|r| (r.name.as_str(), &r.config))
        .chain(libraries.iter().map(|l| (l.name.as_str(), &l.config)))
        .collect();
    let mut text = text.to_string();
    for dependency in config.dependencies.clone() {
        let mut needed: BTreeMap<&'static str, String> = BTreeMap::new();
        let mut stack = vec![(dependency.name.clone(), dependency.name.clone())];
        let mut seen = BTreeSet::new();
        while let Some((name, chain)) = stack.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            for used in &inferred[&name] {
                needed
                    .entry(used.capability)
                    .or_insert_with(|| evidence_of(&chain, used));
            }
            if let Some(package) = by_name.get(name.as_str()) {
                for child in &package.dependencies {
                    stack.push((child.name.clone(), format!("{chain} → {}", child.name)));
                }
            }
        }
        let missing: Vec<&'static str> = needed
            .keys()
            .copied()
            .filter(|c| !dependency.allow.iter().any(|a| a == c))
            .collect();
        let unused: Vec<String> = dependency
            .allow
            .iter()
            .filter(|a| !needed.contains_key(a.as_str()))
            .cloned()
            .collect();
        if missing.is_empty() && unused.is_empty() {
            continue;
        }
        let mut granted = dependency.allow.clone();
        if !missing.is_empty() {
            let asked = options.adding.as_deref() == Some(dependency.name.as_str())
                || options.allow.is_some();
            let evidence: Vec<String> =
                missing.iter().map(|c| format!("  {}", needed[c])).collect();
            let given = options
                .allow
                .as_ref()
                .filter(|_| asked)
                .is_some_and(|allow| missing.iter().all(|m| allow.iter().any(|a| a == m)));
            let confirmed = given
                || (asked
                    && options.interactive
                    && confirm(&dependency.name, &missing, &evidence)?);
            if !confirmed {
                let source = match dependency.git() {
                    Some((git, _)) => format!("{git} …"),
                    None => dependency.source_argument(),
                };
                return Err(format!(
                    "`{}` needs permissions it isn't allowed: {}.\n{}\nAllow them with `skate package add {} {source} --allow {}`, or don't use it",
                    dependency.name,
                    missing.join(", "),
                    evidence.join("\n"),
                    dependency.name,
                    needed.keys().copied().collect::<Vec<_>>().join(","),
                ));
            }
            granted.extend(missing.iter().map(|m| m.to_string()));
            lines.push(format!(
                "Allowed {} to `{}`.",
                missing.join(", "),
                dependency.name
            ));
        }
        if !unused.is_empty() {
            lines.push(format!(
                "`{}` no longer needs {}: removed from its `allow`.",
                dependency.name,
                unused.join(", ")
            ));
        }
        granted.retain(|g| needed.contains_key(g.as_str()));
        granted.sort();
        let source = match &dependency.source {
            skate_config::Source::Git {
                git,
                at: Revision::Version(v),
            } => format!("git = '{git}', version = '{v}'"),
            skate_config::Source::Git {
                git,
                at: Revision::Commit(c),
            } => format!("git = '{git}', commit = '{c}'"),
            skate_config::Source::Path(path) => format!("path = '{path}'"),
        };
        text = manifest::set(
            &text,
            &dependency.name,
            &manifest::entry(&dependency.name, &source, &granted),
        );
    }

    // Release age: a version new to this lock must be old enough.
    let minimum = config.package_policy.minimum_release_age;
    let mut locked = Vec::new();
    for package in &resolved {
        let previous = old.get(&package.name);
        let unchanged = previous.is_some_and(|p| p.commit == package.commit);
        let skipped = options.skip_release_age.as_deref() == Some(package.name.as_str())
            || (unchanged && previous.is_some_and(|p| p.skip_release_age));
        if !unchanged {
            lines.push(format!(
                "Note: `{}` {}'s age comes from its git tag or commit date ({}), which its author sets: it can't be trusted the way a registry's publication time can.",
                package.name, package.version, package.published
            ));
            if !skipped && !old_enough(&package.published, minimum) {
                return Err(format!(
                    "`{}` {} was published {} and is younger than minimumReleaseAge ({}). Wait, or add it with `skate package add {} {} {} --skip-release-age` to test it early",
                    package.name,
                    package.version,
                    package.published,
                    skate_config::show_duration(minimum),
                    package.name,
                    package.git,
                    package.version
                ));
            }
        }
        let mut capabilities: Vec<String> = inferred[&package.name]
            .iter()
            .map(|u| u.capability.to_string())
            .collect();
        capabilities.sort();
        locked.push(Locked {
            name: package.name.clone(),
            version: package.version,
            git: package.git.clone(),
            commit: package.commit.clone(),
            hash: package.hash.clone(),
            published: package.published.clone(),
            skip_release_age: skipped,
            capabilities,
            dependencies: package
                .config
                .dependencies
                .iter()
                .map(|d| d.name.clone())
                .collect(),
            api: String::new(),
            skate: package.config.project.skate.to_string(),
        });
    }
    // Only `[dependencies]` lines were rewritten (the grants above), but
    // a broken edit must never reach the disk: the new text has to read
    // back without errors.
    parse(&text)?;
    let path = root.join(skate_config::FILE_NAME);
    std::fs::write(&path, &text)
        .map_err(|error| format!("couldn't write {}: {error}", path.display()))?;
    Lock {
        packages: locked.clone(),
        paths: libraries
            .iter()
            .map(|l| LockedPath {
                name: l.name.clone(),
                path: l.path.clone(),
            })
            .collect(),
    }
    .write(root)?;
    let label = |capabilities: &[String]| {
        if capabilities.is_empty() {
            "needs no permission".to_string()
        } else {
            capabilities.join(", ")
        }
    };
    let mut summary: Vec<(String, String)> = locked
        .iter()
        .map(|p| {
            (
                p.name.clone(),
                format!("{} {}  {}", p.name, p.version, label(&p.capabilities)),
            )
        })
        .collect();
    for library in &libraries {
        let mut capabilities: Vec<String> = inferred[&library.name]
            .iter()
            .map(|u| u.capability.to_string())
            .collect();
        capabilities.sort();
        summary.push((
            library.name.clone(),
            format!(
                "{} {}  {}",
                library.name,
                library.path,
                label(&capabilities)
            ),
        ));
    }
    summary.sort();
    lines.extend(summary.into_iter().map(|(_, line)| line));
    if locked.is_empty() && libraries.is_empty() {
        lines.push("No dependencies.".to_string());
    }
    Ok(Outcome { lines })
}

fn confirm(name: &str, missing: &[&str], evidence: &[String]) -> Result<bool, String> {
    let mut err = std::io::stderr();
    let _ = writeln!(err, "`{name}` needs:");
    for line in evidence {
        let _ = writeln!(err, "{line}");
    }
    let _ = write!(err, "Allow {} for `{name}`? [y/N] ", missing.join(", "));
    let _ = err.flush();
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|error| format!("couldn't read the answer: {error}"))?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// What each package's code, and each library's read in place, needs:
/// its capabilities, with the files the evidence points into.
type Inferred = BTreeMap<String, Vec<skate_semantics::capabilities::Use>>;

/// Each package's capabilities, from its code.
fn infer(
    resolved: &[resolve::Resolved],
    libraries: &[skate_lock::PathLibrary],
    config: &Config,
) -> Result<(Inferred, skate_diagnostics::Files), String> {
    let mut program = skate_semantics::Program::new();
    program.dependencies = config.dependencies.iter().map(|d| d.name.clone()).collect();
    let packages = resolved
        .iter()
        .map(|p| (&p.name, p.version, &p.dir, &p.config, None))
        .chain(libraries.iter().map(|l| {
            let version = l.config.package.as_ref().expect("a library").version;
            (&l.name, version, &l.root, &l.config, Some(l.path.as_str()))
        }));
    for (name, version, dir, package_config, path) in packages {
        let manifest = package_config.package.as_ref().expect("a library");
        program.packages.push(skate_semantics::PackageInfo {
            name: name.clone(),
            version: version.to_string(),
            exports: manifest.exports.clone(),
            dependencies: package_config
                .dependencies
                .iter()
                .map(|d| d.name.clone())
                .collect(),
            capabilities: manifest.capabilities.clone(),
        });
        // A package's `embedFile` paths start from its own folder.
        program.package_roots.push((name.clone(), dir.clone()));
        if path.is_some() {
            program.packages_in_place.push(name.clone());
        }
        let source = dir.join(&package_config.project.source);
        let mut files = Vec::new();
        collect(&source, &mut files)?;
        files.sort();
        for file in files {
            if file.to_string_lossy().ends_with(".test.sk8") {
                continue;
            }
            let text = std::fs::read_to_string(&file)
                .map_err(|error| format!("couldn't read {}: {error}", file.display()))?;
            let local = file
                .strip_prefix(&source)
                .unwrap_or(&file)
                .to_string_lossy()
                .trim_end_matches(".sk8")
                .replace(['/', '\\'], ".");
            // A library read in place is named by where it is, as
            // `skate check` names it, so its lines can be opened.
            let display = match path {
                Some(path) => skate_config::normalize_path(
                    path,
                    &file
                        .strip_prefix(dir)
                        .unwrap_or(&file)
                        .to_string_lossy()
                        .replace('\\', "/"),
                ),
                None => format!(
                    "{name} {version}/{}",
                    file.strip_prefix(&source).unwrap_or(&file).display()
                ),
            };
            program.add_package_file(name, &local, &display, text);
        }
    }
    let analysis = skate_semantics::analyze(&program);
    let errors: Vec<&skate_diagnostics::Diagnostic> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == skate_diagnostics::Level::Error)
        .collect();
    if !errors.is_empty() {
        let owned: Vec<skate_diagnostics::Diagnostic> = errors.into_iter().cloned().collect();
        return Err(format!(
            "a package has errors, so it can't be used:\n{}",
            skate_diagnostics::render_human(&owned, &program.files, false)
        ));
    }
    Ok((
        skate_semantics::capabilities::capabilities(&program, &analysis),
        program.files.clone(),
    ))
}

fn collect(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            // Another project's folder, which claims its own files.
            if !path.join(skate_config::FILE_NAME).is_file() {
                collect(&path, found)?;
            }
        } else if path.extension().is_some_and(|e| e == "sk8") {
            found.push(path);
        }
    }
    Ok(())
}

/// Whether standard input is a person at a terminal.
pub fn interactive() -> bool {
    std::io::stdin().is_terminal()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `skate package` means the nearest `skate.toml` above the folder
    /// it's run in, though that project's `source` doesn't hold it: from
    /// a repository's `corpus/`, beside its root project's `tools/`, it's
    /// the root's, and from a folder with its own, that one.
    // describes: "tools/skate-toml#which-project"
    #[test]
    fn the_project_is_the_nearest_wherever_its_source_is() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("corpus")).unwrap();
        std::fs::create_dir_all(dir.path().join("docs")).unwrap();
        std::fs::write(
            dir.path().join("skate.toml"),
            "[project]\nsource = 'tools'\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("docs/skate.toml"), "").unwrap();
        assert_eq!(
            find_project(&dir.path().join("corpus")).unwrap(),
            dir.path()
        );
        assert_eq!(
            find_project(&dir.path().join("docs")).unwrap(),
            dir.path().join("docs")
        );
    }
}
