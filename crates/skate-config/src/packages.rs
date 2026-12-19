//! The package sections of `skate.toml`: `[package]`, which makes a
//! project a library others can depend on; `[dependencies]`, the packages
//! a project uses; and `[packages]`, how packages are accepted.

use std::ops::Range;
use std::time::Duration;

use skate_diagnostics::{Diagnostic, Span};
use toml::de::{DeTable, DeValue};

use super::Reader;

/// What a package's own code may reach, inferred by the checker from the
/// standard-library functions it calls. A package that needs none is
/// pure.
pub const CAPABILITIES: &[&str] = &[
    "environment",
    "network",
    "files",
    "commands",
    "log",
    "crypto",
];

/// The keys of `[package]`, each of which its page in the reference
/// describes under a heading of its own.
pub const PACKAGE_KEYS: &[&str] = &["name", "version", "exports", "capabilities"];

/// The keys of an entry of `[dependencies]`.
pub const DEPENDENCY_KEYS: &[&str] = &["git", "path", "version", "commit", "allow"];

/// The keys of `[packages]`.
pub const PACKAGES_KEYS: &[&str] = &["minimumReleaseAge"];

/// `[package]`: this project is a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSettings {
    /// `@acme.billing`.
    pub name: String,
    pub version: Version,
    /// The files a dependent may import, relative to `source`, without
    /// `.sk8`: `index`, `invoice`, `lib.money`.
    pub exports: Vec<String>,
    /// What the package declares it needs, which the checker confirms.
    pub capabilities: Vec<String>,
    /// Where the table is, for diagnostics.
    pub span: Span,
    /// Where `name`'s value is written.
    pub name_at: Span,
}

/// `MAJOR.MINOR.PATCH`, numbers without leading zeros.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// `1.4.0`; no ranges, no pre-releases.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.');
        let mut number = || -> Option<u64> {
            let part = parts.next()?;
            let canonical = !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            if canonical { part.parse().ok() } else { None }
        };
        let version = Version {
            major: number()?,
            minor: number()?,
            patch: number()?,
        };
        parts.next().is_none().then_some(version)
    }

    /// The versions that may stand in for each other: the same major, or
    /// below `1.0.0` (Cargo's rule) the same minor.
    pub fn compatible(self, other: Version) -> bool {
        if self.major == 0 || other.major == 0 {
            self.major == other.major && self.minor == other.minor
        } else {
            self.major == other.major
        }
    }

    /// The compatibility line it belongs to: `1`, or `0.4`.
    pub fn line(self) -> String {
        if self.major == 0 {
            format!("0.{}", self.minor)
        } else {
            self.major.to_string()
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One entry of `[dependencies]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// `@acme.billing`.
    pub name: String,
    /// Where its code comes from.
    pub source: Source,
    /// The capabilities granted to it and everything it pulls in.
    pub allow: Vec<String>,
    /// The entry's key, for diagnostics.
    pub span: Span,
    /// The `allow` list (or the entry, when it has none).
    pub allow_span: Span,
    /// Where its source is written: `path`'s value, or `git`'s.
    pub source_span: Span,
}

impl Dependency {
    /// Its repository and what to fetch from it, for a git dependency.
    pub fn git(&self) -> Option<(&str, &Revision)> {
        match &self.source {
            Source::Git { git, at } => Some((git, at)),
            Source::Path(_) => None,
        }
    }

    /// The folder it's read from, as written, for a path dependency.
    pub fn path(&self) -> Option<&str> {
        match &self.source {
            Source::Path(path) => Some(path),
            Source::Git { .. } => None,
        }
    }

    /// Its source as `skate package add` takes it: `<git url>`, or
    /// `--path ../shared`.
    pub fn source_argument(&self) -> String {
        match &self.source {
            Source::Git { git, .. } => git.clone(),
            Source::Path(path) => format!("--path {path}"),
        }
    }
}

/// Where a dependency's code comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A repository (`https://…`, `ssh://…` or `git@host:path`), and the
    /// version or commit to fetch from it.
    Git { git: String, at: Revision },
    /// A library project's folder, relative to the folder holding this
    /// `skate.toml`, read in place.
    Path(String),
}

/// The namespace for code that's never published: a path dependency's,
/// by convention. No published package may use it.
pub const LOCAL: &str = "@local";

/// A version tag (`v1.4.0`) or a full commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revision {
    Version(Version),
    Commit(String),
}

/// Whether `text` is as long as a whole commit id: 40 hexadecimal
/// digits, or 64 in a repository that uses SHA-256. Which of the two a
/// repository uses is only known once it's fetched, and `skate package`
/// checks the id against it then.
pub fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl std::fmt::Display for Revision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Revision::Version(version) => write!(f, "{version}"),
            Revision::Commit(commit) => write!(f, "commit {commit}"),
        }
    }
}

/// `[packages]`: how packages are accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagePolicy {
    /// A version younger than this is refused at `add` and `upgrade`.
    pub minimum_release_age: Duration,
}

impl Default for PackagePolicy {
    fn default() -> Self {
        PackagePolicy {
            minimum_release_age: Duration::from_secs(7 * 24 * 3600),
        }
    }
}

/// Whether `name` is a package name: `@scope.name`, lowercase letters,
/// digits and dashes in each part, a letter first.
pub fn is_package_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('@') else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    parts.len() == 2
        && parts.iter().all(|part| {
            part.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

impl Reader {
    /// `[package]`.
    pub(crate) fn package(&mut self, table: &DeTable<'_>, at: Range<usize>) {
        let mut name = None;
        let mut name_at = at.clone();
        let mut version = None;
        let mut exports = None;
        let mut capabilities = Vec::new();
        for (key, value) in table {
            let key_name = key.get_ref().as_ref();
            let span = value.span();
            match (key_name, value.get_ref()) {
                ("name", DeValue::String(text)) => {
                    if !is_package_name(text) {
                        self.package_problem(
                            span,
                            "`name` isn't a package name",
                            "a package is named `@scope.name`, both parts lowercase letters, digits and dashes, a letter first: `@acme.billing`",
                        );
                    } else if text.starts_with("@skate.") {
                        self.package_problem(
                            span,
                            "`@skate` is the standard library's",
                            "name the package under a scope of your own, such as `@acme.billing`",
                        );
                    } else {
                        name = Some(text.to_string());
                        name_at = span.clone();
                    }
                }
                ("version", DeValue::String(text)) => match Version::parse(text) {
                    Some(parsed) => version = Some(parsed),
                    None => self.package_problem(
                        span,
                        "`version` isn't a version",
                        "write three numbers, `MAJOR.MINOR.PATCH`, without leading zeros: `1.4.0`",
                    ),
                },
                ("exports", DeValue::Array(items)) => {
                    let mut list = Vec::new();
                    for item in items.iter() {
                        match item.get_ref() {
                            DeValue::String(file) if is_file_path(file) => {
                                list.push(file.to_string())
                            }
                            _ => self.package_problem(
                                item.span(),
                                "an export is a file's dotted path",
                                "list files relative to `source`, without `.sk8`: `'index'`, `'lib.money'`",
                            ),
                        }
                    }
                    if list.is_empty() {
                        self.package_problem(
                            span,
                            "a package exports at least one file",
                            "list the files dependents may import: `exports = ['index']`",
                        );
                    }
                    exports = Some(list);
                }
                ("capabilities", DeValue::Array(items)) => {
                    capabilities = self.capability_list(items, "capabilities");
                }
                (other, _) if PACKAGE_KEYS.contains(&other) => {
                    self.package_problem(
                        span,
                        &format!("`{other}` has the wrong type"),
                        match other {
                            "exports" | "capabilities" => "write a list of text: `['index']`",
                            _ => "write text, in quotes",
                        },
                    );
                }
                (other, _) => self.unknown(key.span(), other, Some("package"), PACKAGE_KEYS),
            }
        }
        let missing: Vec<&str> = [
            ("name", name.is_none()),
            ("version", version.is_none()),
            ("exports", exports.is_none()),
        ]
        .into_iter()
        .filter(|(_, missing)| *missing)
        .map(|(key, _)| key)
        .collect();
        if !missing.is_empty() {
            // Only report keys that are absent, not ones already refused.
            let absent: Vec<&str> = missing
                .into_iter()
                .filter(|key| !table.iter().any(|(k, _)| k.get_ref().as_ref() == *key))
                .collect();
            if !absent.is_empty() {
                let list = absent
                    .iter()
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.package_problem(
                    at.clone(),
                    &format!("`[package]` needs {list}"),
                    "a library says its name, its version and the files it exports: `name = '@acme.billing'`, `version = '1.0.0'`, `exports = ['index']`",
                );
            }
            return;
        }
        if let (Some(name), Some(version), Some(exports)) = (name, version, exports) {
            self.package = Some(PackageSettings {
                name,
                version,
                exports,
                capabilities,
                span: self.span(at),
                name_at: self.span(name_at),
            });
        }
    }

    /// `[dependencies]`: `'@acme.billing' = { git = …, version = …, allow = […] }`.
    pub(crate) fn dependencies(&mut self, table: &DeTable<'_>) {
        for (key, value) in table {
            let name = key.get_ref().as_ref().to_string();
            let key_span = key.span();
            if !is_package_name(&name) {
                self.dependency_problem(
                    key_span,
                    &format!("`{name}` isn't a package name"),
                    "name a package `@scope.name`, in quotes because of the `@`: `'@acme.billing' = { … }`",
                );
                continue;
            }
            if name.starts_with("@skate.") {
                self.dependency_problem(
                    key_span,
                    &format!("`{name}` is part of the standard library"),
                    "remove the entry: `@skate` packages come with Skate and are imported directly",
                );
                continue;
            }
            let DeValue::Table(entry) = value.get_ref() else {
                self.dependency_problem(
                    value.span(),
                    &format!("`{name}` needs a source"),
                    "give its repository and version, `{ git = 'https://…', version = '1.4.0' }`, or its folder, `{ path = '../shared' }` (a registry comes later)",
                );
                continue;
            };
            let mut git = None;
            let mut path = None;
            let mut version = None;
            let mut commit = None;
            let mut allow = Vec::new();
            let mut allow_span = key_span.clone();
            let mut source_span = value.span();
            for (field, field_value) in entry {
                let span = field_value.span();
                match (field.get_ref().as_ref(), field_value.get_ref()) {
                    ("git", DeValue::String(url)) => {
                        if is_git_url(url) {
                            git = Some(url.to_string());
                            source_span = span;
                        } else {
                            self.dependency_problem(
                                span,
                                "`git` is an `https`, `ssh` or `git@host:path` URL",
                                "write the repository's address: `git = 'https://example.com/acme/billing.git'`",
                            );
                        }
                    }
                    ("path", DeValue::String(text)) => match path_problem(text) {
                        None => {
                            path = Some(text.to_string());
                            source_span = span;
                        }
                        Some(problem) => self.dependency_problem(
                            span,
                            problem,
                            "write the library's folder relative to the folder holding this `skate.toml`, with `/` between folders: `path = '../shared'`",
                        ),
                    },
                    ("version", DeValue::String(text)) => match Version::parse(text) {
                        Some(parsed) => version = Some(parsed),
                        None => self.dependency_problem(
                            span,
                            "a dependency's `version` is one exact version",
                            "write three numbers, `MAJOR.MINOR.PATCH`: `version = '1.4.0'` (no ranges or operators)",
                        ),
                    },
                    ("commit", DeValue::String(text)) => {
                        if is_commit_id(text) {
                            commit = Some(text.to_ascii_lowercase());
                        } else {
                            self.dependency_problem(
                                span,
                                "`commit` is a full commit, 40 hexadecimal digits (64 in a SHA-256 repository)",
                                "copy the whole commit id from `git log`; a branch or short id could move",
                            );
                        }
                    }
                    ("allow", DeValue::Array(items)) => {
                        allow_span = span.clone();
                        allow = self.capability_list(items, "allow");
                    }
                    (other, _) => self.unknown(
                        field.span(),
                        other,
                        Some(&name),
                        DEPENDENCY_KEYS,
                    ),
                }
            }
            let has = |key: &str| entry.iter().any(|(k, _)| k.get_ref().as_ref() == key);
            let source = if has("path") {
                if has("git") || has("version") || has("commit") {
                    self.dependency_problem(
                        value.span(),
                        &format!(
                            "`{name}` is read from its folder, so it has no repository or version"
                        ),
                        &format!(
                            "keep `path` and `allow`, and remove `git`, `version` and `commit`: `'{name}' = {{ path = '…' }}`"
                        ),
                    );
                    continue;
                }
                let Some(path) = path else {
                    continue;
                };
                Source::Path(path)
            } else {
                if name.starts_with(&format!("{LOCAL}.")) {
                    self.dependency_problem(
                        key_span.clone(),
                        &format!("`{name}` is never published, so it can't come from a repository"),
                        &format!(
                            "`@local` names code read from a folder: depend on it with `'{name}' = {{ path = '../…' }}`, or use the name its author published it under"
                        ),
                    );
                    continue;
                }
                let Some(git) = git else {
                    if !has("git") {
                        self.dependency_problem(
                            value.span(),
                            &format!("`{name}` has no `git` or `path` source"),
                            "give its repository, `git = 'https://…'`, or its folder, `path = '../shared'` (packages without either will come from the registry, which isn't available yet)",
                        );
                    }
                    continue;
                };
                let at = match (version, commit) {
                    (Some(version), None) => Revision::Version(version),
                    (None, Some(commit)) => Revision::Commit(commit),
                    _ => {
                        self.dependency_problem(
                            value.span(),
                            &format!("`{name}` names one version or one commit"),
                            "write `version = '1.4.0'` (the tag `v1.4.0`) or `commit = '…'`, not both",
                        );
                        continue;
                    }
                };
                Source::Git { git, at }
            };
            self.dependencies.push(Dependency {
                name,
                source,
                allow,
                span: self.span(key_span),
                allow_span: self.span(allow_span),
                source_span: self.span(source_span),
            });
        }
        // The TOML parser sorts a table's keys; keep the file's order.
        self.dependencies.sort_by_key(|d| d.span.start);
    }

    /// `[packages]`.
    pub(crate) fn package_policy(&mut self, table: &DeTable<'_>) {
        for (key, value) in table {
            match (key.get_ref().as_ref(), value.get_ref()) {
                // An age, unlike the runtime's durations, may be nothing:
                // `'0s'` accepts a version of any age.
                ("minimumReleaseAge", DeValue::String(text)) => match minimum_age(text) {
                    Ok(age) => self.package_policy.minimum_release_age = age,
                    Err(problem) => self.invalid(
                        value.span(),
                        "packages.minimumReleaseAge",
                        &problem,
                        "write a duration such as `'7d'`, or `'0s'` to accept any age",
                    ),
                },
                (other, _) => self.unknown(key.span(), other, Some("packages"), PACKAGES_KEYS),
            }
        }
    }

    fn capability_list(&mut self, items: &toml::de::DeArray<'_>, what: &str) -> Vec<String> {
        let mut list = Vec::new();
        for item in items.iter() {
            match item.get_ref() {
                DeValue::String(name) if CAPABILITIES.contains(&name.as_ref()) => {
                    if !list.iter().any(|n: &String| n == name.as_ref()) {
                        list.push(name.to_string());
                    }
                }
                _ => {
                    let names = CAPABILITIES
                        .iter()
                        .map(|c| format!("`{c}`"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let problem = format!("`{what}` lists capabilities");
                    let help = format!("the capabilities are {names}");
                    if what == "allow" {
                        self.dependency_problem(item.span(), &problem, &help);
                    } else {
                        self.package_problem(item.span(), &problem, &help);
                    }
                }
            }
        }
        list
    }

    /// E0712: a mistake in `[package]`.
    fn package_problem(&mut self, at: Range<usize>, message: &str, help: &str) {
        let diagnostic = Diagnostic::error("E0712", message.to_string())
            .primary(self.span(at), "in `[package]`")
            .note("`[package]` makes a project a library: its name, version, the files dependents may import, and the capabilities its code needs.")
            .help(help.to_string());
        self.diagnostics.push(diagnostic);
    }

    /// E0713: a mistake in `[dependencies]`.
    fn dependency_problem(&mut self, at: Range<usize>, message: &str, help: &str) {
        let diagnostic = Diagnostic::error("E0713", message.to_string())
            .primary(self.span(at), "in `[dependencies]`")
            .note("Each dependency is a package name with its source, a git repository and one exact version or commit or a library's folder (`path`), and the capabilities it's allowed.")
            .help(help.to_string());
        self.diagnostics.push(diagnostic);
    }
}

/// `[packages] minimumReleaseAge`: a duration in the forms every setting
/// takes, zero or more.
fn minimum_age(text: &str) -> Result<Duration, String> {
    let micros = skate_duration::parse(text)?;
    if micros < 0 {
        return Err(format!(
            "an age of `{text}` is before nothing: it can't be negative"
        ));
    }
    Ok(Duration::from_micros(micros.unsigned_abs()))
}

/// What's wrong with a path dependency's `path`, if anything: it's
/// relative to the folder holding `skate.toml`, with `/` between folders,
/// so the project means the same on every machine that checks it out.
fn path_problem(text: &str) -> Option<&'static str> {
    if text.is_empty() {
        Some("`path` is empty")
    } else if text.starts_with('/') || text.as_bytes().get(1) == Some(&b':') {
        Some("`path` is relative to this `skate.toml`, not absolute")
    } else if text.starts_with('~') {
        Some("`path` is relative to this `skate.toml`, not to a home folder")
    } else if text.contains('\\') {
        Some("`path` separates folders with `/`")
    } else {
        None
    }
}

/// `base` joined with `path` and tidied without reading the disk: `.`
/// dropped, and `..` taking away the folder before it where there is
/// one. `../shared` from `../app` is `../app/../shared`, which is
/// `../shared`. A path dependency's path in the lock is written this
/// way, relative to the project the lock is beside.
pub fn normalize_path(base: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// `index`, `lib.money`: a file's dotted path.
fn is_file_path(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|part| {
            part.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

/// `https://…`, `ssh://…`, or scp-style `git@host:path`.
fn is_git_url(text: &str) -> bool {
    text.starts_with("https://")
        || text.starts_with("ssh://")
        || (text.contains('@') && text.contains(':') && !text.contains("://"))
        || text.starts_with("file://")
}
