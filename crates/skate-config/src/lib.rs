//! `skate.toml`: a project's settings.
//!
//! [`parse`] reads the file into a [`Config`]: `[project]`, what the
//! program is, and one [`Profile`] per deployment, how it runs. The
//! `development` and `production` profiles exist without being written,
//! every setting with a default; a profile the project declares
//! (`[profiles.qa.server]`) must set every setting itself, so each is a
//! decision its author made.
//!
//! Mistakes are diagnostics in the file:
//!
//! - E0700: TOML that doesn't parse;
//! - E0701: a section or setting that doesn't exist, with the closest
//!   name;
//! - E0702: a value of the wrong type;
//! - E0703: a value that can't be right;
//! - E0704: a runtime setting outside any profile;
//! - E0705: a declared profile that leaves settings out;
//! - E0706: a parameter TOML can hold but the program can't read;
//! - E0707: a URL with a password in it;
//! - E0722: a command that needs a `[daemon]` file the profile doesn't
//!   name, for `skate serve` to report ([`Profile::daemon_refusal`]);
//! - E0723: a `rotateLog` that isn't one of the intervals a log is
//!   rotated at;
//! - E0724: a `rotateLog` without the settings it needs, `keepLogs` and
//!   `logFile`;
//! - E0768: `trustedProxies` or `forwardedHeader` without the other.
//!
//! [`example`] is the annotated file listing every setting, as `skate
//! explain config` prints it.

pub mod cidr;
mod commands;
#[cfg(test)]
mod commands_tests;
#[cfg(test)]
mod package_tests;
mod packages;
mod proxies;
pub mod reference;
mod schema;

pub use commands::{
    CommandEntry, CommandGrants, DEFAULT_MAXIMUM as DEFAULT_COMMANDS_MAXIMUM, command_entry_problem,
};
pub use packages::{
    CAPABILITIES, Dependency, LOCAL, PackagePolicy, PackageSettings, Revision, Source, Version,
    is_commit_id, is_package_name, normalize_path,
};
pub use proxies::{ForwardedHeader, Proxies, ProxyKind, Scheme, TrustedProxy};

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Files, Span};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use schema::{
    DAEMON, DEVELOPMENT, EVENT_STREAMS, Kind, PRODUCTION, PROFILE_SECTIONS, PROFILE_SETTINGS,
    SCRIPT_ENTRYPOINT, SCRIPT_SECTIONS, SCRIPTS, SECTIONS, Section, Setting, WEBSOCKETS,
};

pub use skate_log::Level;

/// The file's name, next to which a project's code lives.
pub const FILE_NAME: &str = "skate.toml";

/// The settings, defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub project: ProjectSettings,
    /// `[package]`: present when the project is a library.
    pub package: Option<PackageSettings>,
    /// `[dependencies]`, in the file's order.
    pub dependencies: Vec<Dependency>,
    /// `[packages]`.
    pub package_policy: PackagePolicy,
    /// `development` and `production` first, then the profiles the file
    /// declares, in its order.
    pub profiles: Vec<Profile>,
    /// `[scripts.<name>]`, in the file's order.
    pub scripts: Vec<Script>,
}

/// `[scripts.<name>]`: a script `skate run` knows by name, with what it
/// may do beyond the program's own grants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// `prune` in `[scripts.prune]`.
    pub name: String,
    /// Its file, as written: relative to `[project] source`.
    pub entrypoint: String,
    /// Where `entrypoint`'s value is written, for a message about it.
    pub entrypoint_at: Range<usize>,
    /// `[scripts.<name>.files]`: files it may open besides the
    /// program's.
    pub files: FileGrants,
    /// `[scripts.<name>.network] destinations`, besides the program's.
    pub destinations: Vec<Destination>,
    /// `[scripts.<name>.commands] run`, besides the program's.
    pub commands: Vec<CommandEntry>,
    /// `[scripts.<name>.daemon]`: where `skate run -d` keeps its files,
    /// as written.
    pub daemon: ScriptDaemon,
}

/// `[scripts.<name>.daemon]`, each file as written: relative to the
/// profile's `workingDirectory`, or absolute.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptDaemon {
    pub log_file: Option<String>,
    pub pid_file: Option<String>,
}

impl Config {
    /// The profile of this name, if there is one.
    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.name == name)
    }

    /// The script declared under this name, if there is one.
    pub fn script(&self, name: &str) -> Option<&Script> {
        self.scripts.iter().find(|script| script.name == name)
    }

    /// The names of every profile, for a message listing them.
    pub fn profile_names(&self) -> Vec<&str> {
        self.profiles.iter().map(|p| p.name.as_str()).collect()
    }
}

/// The profile `skate serve` runs under when none is named: the one that
/// shows the public nothing it shouldn't.
pub const DEFAULT_PROFILE: &str = PRODUCTION;

/// How one deployment runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub server: ServerSettings,
    pub limits: LimitSettings,
    pub websockets: WebSocketSettings,
    pub event_streams: EventStreamSettings,
    pub log: LogSettings,
    pub timers: TimerSettings,
    pub subscriptions: SubscriptionSettings,
    /// `[profiles.<name>.parameters]`: the app's own values for this
    /// profile, read with `ProfileParameters.read()`.
    pub parameters: Parameters,
    /// Where the program may connect: `[network] destinations`, then this
    /// profile's own. Empty means no outbound connections at all.
    pub destinations: Vec<Destination>,
    /// What the program may open while it runs: `[files]`, then this
    /// profile's own. Empty means no file at all.
    pub files: FileGrants,
    /// The programs it may run: `[commands] run`, then this profile's
    /// own, and its `maximum`. Empty means no program at all.
    pub commands: CommandGrants,
    /// Other sites trusted to send requests that change something:
    /// `[http] trustedOrigins`, then this profile's own. Never wildcards.
    pub trusted_origins: Vec<Destination>,
    /// Other sites a page may load scripts and the like from: `[html]
    /// resourceOrigins`, then this profile's own. Each `https`, never
    /// wildcards.
    pub resource_origins: Vec<Destination>,
    /// The host names requests may name: `[http] hosts`, then this
    /// profile's own (`development`'s default to `localhost`,
    /// `127.0.0.1` and `[::1]`). Lowercase; `*.example.com` for its
    /// subdomains. Read with [`match_host`].
    pub hosts: Vec<String>,
    /// `[profiles.<name>.http] trustedProxies`, `forwardedHeader` and
    /// `scheme`: which peers may say who the client is. None by default.
    pub proxies: Proxies,
    /// Clients answered 403 before the program sees them: `[http]
    /// blockedCidrs`, then this profile's own. Empty by default.
    pub blocked_cidrs: Vec<cidr::Cidr>,
    /// `workingDirectory` as written, if it is: resolve it with
    /// [`Profile::working_directory`].
    pub working_directory: Option<String>,
    /// `[daemon]`: where a server in the background keeps its process id
    /// and its log.
    pub daemon: DaemonSettings,
}

/// What a command needs from a profile's `[daemon]`, for
/// [`Profile::daemon_refusal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonNeed {
    /// `skate serve -d`: both files.
    Background,
    /// `skate serve stop` or `skate serve status`, by its name: the pid
    /// file, to find the server by.
    Control(&'static str),
}

/// `[profiles.<name>.daemon]`, each file as written: resolve one with
/// [`Profile::daemon_file`]. Either may be left out, and both are
/// unless the profile runs in the background.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DaemonSettings {
    pub pid_file: Option<String>,
    pub log_file: Option<String>,
    /// `rotateLog` with its `keepLogs`: `None` unless both are written
    /// beside a `logFile` (anything less is refused, E0724).
    pub rotation: Option<LogRotation>,
}

/// `rotateLog` and `keepLogs`: how often a server in the background
/// starts a new `logFile`, and how many old ones it keeps, compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogRotation {
    pub every: LogInterval,
    pub keep: usize,
}

/// How often the log is rotated, on boundaries counted in UTC: hours
/// that divide a day, so every day has the same boundaries, or whole
/// days, counted from 1 January 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogInterval {
    /// One of [`LogInterval::HOURS`].
    Hours(u32),
    /// At least one.
    Days(u32),
}

impl LogInterval {
    /// The hour counts a log may be rotated at: those that divide a day.
    pub const HOURS: [u32; 7] = [1, 2, 3, 4, 6, 8, 12];

    /// `'6h'` or `'1d'`, as `rotateLog` writes it; `Err` says what's
    /// wrong with anything else.
    pub fn parse(text: &str) -> Result<LogInterval, String> {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        let (number, unit) = text.split_at(digits);
        let number: Option<u32> = number.parse().ok().filter(|n| *n > 0);
        match (number, unit) {
            (Some(hours), "h") if LogInterval::HOURS.contains(&hours) => {
                Ok(LogInterval::Hours(hours))
            }
            (Some(days), "d") => Ok(LogInterval::Days(days)),
            _ => Err(format!(
                "`'{text}'` isn't an interval a log can be rotated at"
            )),
        }
    }

    /// The interval's length in seconds.
    pub fn seconds(self) -> i64 {
        match self {
            LogInterval::Hours(hours) => i64::from(hours) * 3600,
            LogInterval::Days(days) => i64::from(days) * 86_400,
        }
    }

    /// Whether the names of rotated files carry the hour.
    pub fn hourly(self) -> bool {
        matches!(self, LogInterval::Hours(_))
    }
}

impl std::fmt::Display for LogInterval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LogInterval::Hours(hours) => write!(f, "{hours}h"),
            LogInterval::Days(days) => write!(f, "{days}d"),
        }
    }
}

/// `[files] read` and `write`, the top-level lists with a profile's own
/// added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileGrants {
    pub read: Vec<FileEntry>,
    pub write: Vec<FileEntry>,
}

impl FileGrants {
    /// What `path`, as a program writes it, may be opened for, read off
    /// the list without the disk: `Some(true)` for writing, `Some(false)`
    /// for reading only, `None` for not at all. Relative entries and a
    /// relative path both start at `directory`; an entry covers its file,
    /// or what's in its folder, by whole components, but not a name in
    /// the folder starting with `.` ([`folder_holds`]). `None` for a path
    /// with a `..` part, which is never opened.
    pub fn allows(&self, directory: &Path, path: &str) -> Option<bool> {
        let clean = |text: &str| clean_path(directory, text);
        let asked = clean(path)?;
        let covers = |entry: &FileEntry| {
            clean(&entry.path).is_some_and(|at| {
                if entry.folder {
                    asked != at && folder_holds(&at, &asked)
                } else {
                    asked == at
                }
            })
        };
        if self.write.iter().any(covers) {
            Some(true)
        } else if self.read.iter().any(covers) {
            Some(false)
        } else {
            None
        }
    }

    /// Whether the folder `path`, as a program writes it, may be listed,
    /// read off the list without the disk: a folder entry, under `read`
    /// or `write`, must be it or hold it. A file entry never lets its
    /// folder be listed, since that would name what isn't granted.
    pub fn allows_listing(&self, directory: &Path, path: &str) -> bool {
        let Some(asked) = clean_path(directory, path) else {
            return false;
        };
        self.read.iter().chain(&self.write).any(|entry| {
            entry.folder
                && clean_path(directory, &entry.path).is_some_and(|at| folder_holds(&at, &asked))
        })
    }

    /// Whether the folder `path`, as a program writes it, may be made,
    /// read off the list without the disk: a folder entry under `write`
    /// must be it or hold it. A file entry never lets a folder be made.
    pub fn allows_creating_folder(&self, directory: &Path, path: &str) -> bool {
        let Some(asked) = clean_path(directory, path) else {
            return false;
        };
        self.write.iter().any(|entry| {
            entry.folder
                && clean_path(directory, &entry.path).is_some_and(|at| folder_holds(&at, &asked))
        })
    }

    /// The folder entry that would hold `path`, as a program writes it,
    /// but for a part after it starting with `.` ([`folder_holds`]), as
    /// written, and that part: `('public/', '.env')` for `public/.env`.
    pub fn find_hiding(&self, directory: &Path, path: &str) -> Option<(String, String)> {
        let asked = clean_path(directory, path)?;
        self.read.iter().chain(&self.write).find_map(|entry| {
            let at = clean_path(directory, &entry.path).filter(|_| entry.folder)?;
            let hidden = hidden_part(&at, &asked)?;
            let part = hidden.file_name()?.to_string_lossy().into_owned();
            Some((entry.text(), part))
        })
    }

    /// Whether `path`, as a program writes it, is the folder an entry
    /// names (under `read` or `write`), which a program never removes.
    pub fn names_folder(&self, directory: &Path, path: &str) -> bool {
        let Some(asked) = clean_path(directory, path) else {
            return false;
        };
        self.read.iter().chain(&self.write).any(|entry| {
            entry.folder && clean_path(directory, &entry.path).is_some_and(|at| asked == at)
        })
    }
}

/// Whether a folder entry at `folder` holds `path`: `path` is the folder
/// or in it, by whole components, and no part of it after the folder
/// starts with `.`. A name like `.env`, `.git` or `.htpasswd` is often
/// a secret deployed by accident, so a folder entry doesn't reach it; an
/// entry that names it does (`'public/.well-known/'`, `'public/.env'`).
pub fn folder_holds(folder: &Path, path: &Path) -> bool {
    path.strip_prefix(folder).is_ok_and(|rest| {
        !rest
            .components()
            .any(|part| part.as_os_str().as_encoded_bytes().starts_with(b"."))
    })
}

/// The first part of `path` after the folder entry at `folder` that
/// starts with `.`, the one [`folder_holds`] refuses `path` for, as the
/// path up to and including it; `None` when `path` isn't in the folder
/// or has no such part.
pub fn hidden_part(folder: &Path, path: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(folder).ok()?;
    let mut upto = folder.to_path_buf();
    for part in rest.components() {
        upto.push(part);
        if part.as_os_str().as_encoded_bytes().starts_with(b".") {
            return Some(upto);
        }
    }
    None
}

/// `text` joined onto `directory`, with its `.` parts dropped; `None`
/// with a `..` part, which is never opened.
fn clean_path(directory: &Path, text: &str) -> Option<PathBuf> {
    use std::path::Component;
    let joined = directory.join(text);
    if joined.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    Some(
        joined
            .components()
            .filter(|c| *c != Component::CurDir)
            .collect(),
    )
}

/// One `[files]` entry: one file, or a folder and everything in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// As written, without a folder's trailing `/`: relative to the
    /// profile's `workingDirectory`, or absolute.
    pub path: String,
    /// Written with a trailing `/`: a folder, covering what's in it.
    pub folder: bool,
    /// Where the entry is written, for a message about it.
    pub at: Range<usize>,
}

impl FileEntry {
    /// As it's written in `skate.toml`.
    pub fn text(&self) -> String {
        if self.folder {
            format!("{}/", self.path)
        } else {
            self.path.clone()
        }
    }
}

/// Why `text` can't be a `[files]` entry, with the help to give, or
/// `None` when it can be.
pub fn file_entry_problem(text: &str) -> Option<(String, String)> {
    let refuse = |what: &str, help: &str| {
        Some((
            format!("`'{text}'` can't be a `[files]` entry: {what}"),
            help.to_string(),
        ))
    };
    if text.is_empty() {
        return refuse(
            "it's empty",
            "write a file, such as `'guestbook.sqlite'`, or a folder ending in `/`, such as `'uploads/'`",
        );
    }
    if text == "/" {
        return refuse(
            "it is every file on the computer",
            "list the folders the program opens, each ending in `/`, such as `'/var/lib/guestbook/'`",
        );
    }
    if text == "./" || text == "." {
        return refuse(
            "it is the whole working directory, the project's own files included",
            "list the files and folders the program opens in it, such as `'guestbook.sqlite'` or `'uploads/'`",
        );
    }
    if text.starts_with('~') {
        return refuse(
            "`~` isn't expanded to a home folder here",
            "write the whole path, such as `'/home/app/data/'`, or one relative to the working directory",
        );
    }
    if text.contains('\0') {
        return refuse("it has a NUL character", "write the path without it");
    }
    if text.contains('\\') {
        return refuse(
            "it has a `\\`",
            "separate folders with `/`, on every computer",
        );
    }
    if text.contains(['*', '?']) {
        return refuse(
            "entries are a file or a folder, not a pattern",
            "allow the folder, ending in `/`, and check the file's name in the code that builds it",
        );
    }
    if let Some(rest) = text.strip_prefix("./") {
        return refuse(
            "it starts with `./`",
            &format!("write it without: `'{rest}'`"),
        );
    }
    if text.split('/').any(|part| part == "..") {
        return refuse(
            "it has a `..` part",
            "write the folder's full path, such as `'/var/lib/shared/'`, or set `workingDirectory` to a folder that holds it",
        );
    }
    if text.split('/').any(|part| part == ".") {
        return refuse("it has a `.` part", "write the path without it");
    }
    if text.trim_end_matches('/').contains("//") {
        return refuse("it has an empty part (`//`)", "write each `/` once");
    }
    let trimmed = text.trim_end_matches('/');
    for system in ["/proc", "/sys", "/dev"] {
        if trimmed == system || trimmed.starts_with(&format!("{system}/")) {
            return refuse(
                &format!(
                    "`{system}` holds the system's devices and processes, not files a program keeps"
                ),
                "list the files the program keeps instead",
            );
        }
    }
    None
}

/// One entry of `[network] destinations`: a scheme, a host and a port, with
/// a leading `*.` for every subdomain, or `https://*` for any public
/// HTTPS host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// `http`, `https`, `postgres`, `redis`, or `rediss`.
    pub scheme: String,
    /// Lowercase; `*` for any host, `*.example.com` for its subdomains.
    pub host: String,
    pub port: u16,
    /// Where the entry is written, for a message about it.
    pub at: Range<usize>,
}

impl Destination {
    /// Whether a request to `scheme://host:port` may go here. `https://*`
    /// matches any host by name; whether its address is public is the
    /// client's to check once it's resolved.
    pub fn allows(&self, scheme: &str, host: &str, port: u16) -> bool {
        if self.scheme != scheme || self.port != port {
            return false;
        }
        let host = host.to_ascii_lowercase();
        match self.host.strip_prefix("*.") {
            _ if self.host == "*" => true,
            Some(parent) => host.ends_with(&format!(".{parent}")),
            None => self.host == host,
        }
    }

    /// Whether this is `https://*`, which may reach only public addresses.
    pub fn is_any(&self) -> bool {
        self.host == "*"
    }

    /// As it would be written in `skate.toml`.
    pub fn text(&self) -> String {
        let default = default_port(&self.scheme);
        if self.port == default {
            format!("{}://{}", self.scheme, self.host)
        } else {
            format!("{}://{}:{}", self.scheme, self.host, self.port)
        }
    }
}

/// A scheme's own port: what a destination means when it names none.
pub fn default_port(scheme: &str) -> u16 {
    match scheme {
        "https" => 443,
        "postgres" | "postgresql" => 5432,
        // TLS (`rediss`) is served on the same port as plain text unless
        // the server says otherwise.
        "redis" | "rediss" => 6379,
        _ => 80,
    }
}

/// One `destinations` entry read: `Err` says why it can't be one.
pub fn destination(text: &str) -> Result<(String, String, u16), String> {
    let Some((scheme, rest)) = text.split_once("://") else {
        return Err(format!(
            "`{text}` has no scheme, such as `https://`, `postgres://`, or `redis://`"
        ));
    };
    let scheme = scheme.to_ascii_lowercase();
    let scheme = match scheme.as_str() {
        "postgresql" => "postgres",
        other => other,
    };
    let default = match scheme {
        "https" | "http" | "postgres" | "redis" | "rediss" => default_port(scheme),
        other => {
            return Err(format!(
                "`{other}` isn't `https`, `http`, `postgres`, `redis`, or `rediss`"
            ));
        }
    };
    if rest.contains(['/', '?', '#', '@']) {
        return Err(format!(
            "`{text}` has more than a scheme, a host, and a port: a destination has no path, query, or user name"
        ));
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) if !host.ends_with(']') || rest.starts_with('[') => {
            match port.parse::<u16>() {
                Ok(number) if number > 0 && !port.starts_with('0') => (host, number),
                _ => return Err(format!("`{port}` isn't a port from 1 to 65535")),
            }
        }
        _ => (rest, default),
    };
    if host.is_empty() {
        return Err(format!("`{text}` has no host"));
    }
    if host == "*" && scheme != "https" {
        return Err(
            "`*` is allowed only as `https://*`, which reaches any public HTTPS host".to_string(),
        );
    }
    let named = host.strip_prefix("*.").unwrap_or(host);
    if host != "*"
        && (named.is_empty()
            || named.contains('*')
            || !named
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-.[]:".contains(c)))
    {
        return Err(format!(
            "`{host}` isn't a host: a `*` may only start it, as `*.example.com`"
        ));
    }
    Ok((scheme.to_string(), host.to_ascii_lowercase(), port))
}

/// One `[http] hosts` entry read, lowercase: `Err` gives why it can't
/// be one and the help to give.
pub fn host_entry(text: &str) -> Result<String, (String, String)> {
    let refuse = |what: String, help: &str| Err((what, help.to_string()));
    if text.is_empty() {
        return refuse(
            "an empty entry names no host".to_string(),
            "write a host name, such as `'example.com'`",
        );
    }
    if let Some((_, rest)) = text.split_once("://") {
        let host = rest.split(['/', ':']).next().unwrap_or_default();
        return refuse(
            format!("`{text}` has a scheme: a host is listed as `Host` names it, without one"),
            &format!("write the host alone: `'{host}'`"),
        );
    }
    if text.contains(['/', '?', '#', '@']) {
        return refuse(
            format!("`{text}` has more than a host name: a host has no path, query, or user name"),
            "write the host alone, such as `'example.com'`",
        );
    }
    let lower = text.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix('[') {
        return match inner.split_once(']') {
            Some((address, "")) if address.parse::<std::net::Ipv6Addr>().is_ok() => Ok(lower),
            Some((address, after)) if after.starts_with(':') => refuse(
                format!(
                    "`{text}` has a port: a host is listed without one, and matches on every port"
                ),
                &format!("write the address alone: `'[{address}]'`"),
            ),
            _ => refuse(
                format!("`{text}` isn't an IPv6 address in brackets"),
                "write an IPv6 address as a browser sends it, in brackets: `'[::1]'`",
            ),
        };
    }
    if let Some((host, _)) = lower.split_once(':') {
        return refuse(
            format!("`{text}` has a port: a host is listed without one, and matches on every port"),
            &format!("write the host alone: `'{host}'`"),
        );
    }
    let named = lower.strip_prefix("*.").unwrap_or(&lower);
    if named.is_empty()
        || named.contains('*')
        || !named
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
    {
        return refuse(
            format!("`{text}` isn't a host name: a `*` may only start one, as `*.example.com`"),
            "write a name of letters, digits, `-`, and `.`, such as `'example.com'`, or `'*.example.com'` for every subdomain",
        );
    }
    Ok(lower)
}

/// Whether `host` (as a request names it, without the port) is one of
/// `hosts`, `[http] hosts` entries as [`host_entry`] reads them: equal to
/// one, ignoring case, or a subdomain of one written `*.example.com`.
pub fn match_host(hosts: &[String], host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    hosts.iter().any(|entry| match entry.strip_prefix("*.") {
        Some(parent) => host
            .strip_suffix(parent)
            .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
        None => *entry == host,
    })
}

/// A profile's `parameters` table, its keys in the file's order. A
/// profile that writes none has an empty one, with no `at`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parameters {
    /// Where the table is: its `[profiles.<name>.parameters]` heading
    /// (or the key, for an inline table), for a message about a key it
    /// lacks.
    pub at: Option<Range<usize>>,
    pub entries: Vec<ParameterEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterEntry {
    pub key: String,
    /// Where the key is written.
    pub key_at: Range<usize>,
    pub value: Parameter,
}

/// A parameter's value, as JSON holds it: TOML's typed values without
/// its dates, which [`parse`] refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub kind: ParameterKind,
    /// Where the value is written.
    pub at: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParameterKind {
    String(String),
    /// A whole number in decimal, or a fraction as JSON writes one, so
    /// nothing is rounded before the program's type chooses how to read
    /// it.
    Number(String),
    Boolean(bool),
    Array(Vec<Parameter>),
    Table(Parameters),
}

impl Profile {
    /// The profile as `script` runs under it: its files and destinations
    /// added to the profile's, for that script only.
    pub fn for_script(&self, script: &Script) -> Profile {
        let mut profile = self.clone();
        for (all, own) in [
            (&mut profile.files.read, &script.files.read),
            (&mut profile.files.write, &script.files.write),
        ] {
            for entry in own {
                if !all
                    .iter()
                    .any(|e| e.path == entry.path && e.folder == entry.folder)
                {
                    all.push(entry.clone());
                }
            }
        }
        profile
            .destinations
            .extend(script.destinations.iter().cloned());
        for entry in &script.commands {
            if !profile.commands.lists(&entry.program) {
                profile.commands.run.push(entry.clone());
            }
        }
        profile
    }

    /// Whether this is the built-in `development` profile, the only one
    /// whose error pages show the details: no other profile can turn
    /// them on, so a declared one can't put them in front of the public.
    pub fn is_development(&self) -> bool {
        self.name == DEVELOPMENT
    }

    /// What stops `skate serve` serving under this profile, from its
    /// settings alone: no `[http] hosts` outside `development` (E0779),
    /// and a `limits.body` more than `limits.memory` or than
    /// `limits.bodies` (E0780), each naming both settings.
    pub fn check_serving(&self) -> Vec<Diagnostic> {
        let profile = &self.name;
        let mut refusals = Vec::new();
        if self.hosts.is_empty() && !self.is_development() {
            let heading = if profile == PRODUCTION {
                "[http]".to_string()
            } else {
                format!("[profiles.{profile}.http]")
            };
            refusals.push(
                Diagnostic::error(
                    "E0779",
                    format!(
                        "profile `{profile}` lists no host names in `[http] hosts`, and the server answers only those it lists"
                    ),
                )
                .note("`request.url` is built from the host a request names, which the client chooses: listing the site's names keeps a link built from it on the site.")
                .help(format!(
                    "list the names the site is reached by in {FILE_NAME}:\n    {heading}\n    hosts = ['example.com', 'www.example.com']"
                )),
            );
        }
        let limits = &self.limits;
        let size = |bytes: u64| format!("'{}'", show_size(bytes));
        let heading = format!("[profiles.{profile}.limits]");
        // Against `default`: a body is charged to its request before any
        // code could raise the limit with `setLimits`.
        let memory = limits.memory.default;
        if limits.body > memory {
            let (named, note) = if limits.memory.is_fixed() {
                ("`limits.memory`", "")
            } else {
                (
                    "`limits.memory`'s `default`",
                    " A request starts with `default`, and the body is counted before any code could call `setLimits`.",
                )
            };
            refusals.push(
                Diagnostic::error(
                    "E0780",
                    format!(
                        "profile `{profile}`'s `limits.body` ({}) is more than its {named} ({})",
                        size(limits.body),
                        size(memory)
                    ),
                )
                .note(format!("A request's body counts under its memory, so a body `limits.body` allows could stop its request before it ran.{note}"))
                .help(format!(
                    "lower `limits.body` to at most {named}, or raise {named}:\n    {heading}\n    body = {}",
                    size(memory)
                )),
            );
        }
        if limits.bodies < limits.body {
            refusals.push(
                Diagnostic::error(
                    "E0780",
                    format!(
                        "profile `{profile}`'s `limits.bodies` ({}) is less than its `limits.body` ({})",
                        size(limits.bodies),
                        size(limits.body)
                    ),
                )
                .note("`limits.bodies` is the space every request's body takes at once, so a body `limits.body` allows could never fit in it.")
                .help(format!(
                    "raise `limits.bodies` to at least `limits.body`, or lower `limits.body`:\n    {heading}\n    bodies = {}",
                    size(limits.body)
                )),
            );
        }
        refusals
    }

    /// The folder relative paths start from while the program runs:
    /// `workingDirectory` if it's set (relative to `default`, unless it's
    /// absolute), otherwise `default`, the folder holding `skate.toml` or
    /// the `.sk8r`. Never the process's current directory: `default` is
    /// made absolute from it only when it's relative itself. An empty
    /// `default` is the folder of a bare `skate.toml`: the current
    /// directory, as `.` would be.
    pub fn working_directory(&self, default: &Path) -> PathBuf {
        let default = if default.as_os_str().is_empty() {
            Path::new(".")
        } else {
            default
        };
        let default = std::path::absolute(default).unwrap_or_else(|_| default.to_path_buf());
        match &self.working_directory {
            Some(written) => default.join(written),
            None => default,
        }
    }

    /// A `[daemon]` file as written (`pidFile` or `logFile`), resolved
    /// as the server opens it: from the profile's working directory,
    /// unless it's absolute. `default` is as for
    /// [`working_directory`](Profile::working_directory).
    pub fn daemon_file(&self, written: &str, default: &Path) -> PathBuf {
        self.working_directory(default).join(written)
    }

    /// E0722 when `need` asks for a `[daemon]` file the profile doesn't
    /// name, with the lines to add; `None` when it names what's needed.
    /// `name` names the files suggested: `guestbook` gives
    /// `'guestbook.pid'`, in the working directory, where they work at
    /// once. `default` is as for
    /// [`working_directory`](Profile::working_directory).
    pub fn daemon_refusal(
        &self,
        need: DaemonNeed,
        name: &str,
        default: &Path,
    ) -> Option<Diagnostic> {
        let profile = &self.name;
        let heading = format!("[profiles.{profile}.{DAEMON}]");
        let pid_line = format!("pidFile = '{name}.pid'");
        let log_line = format!("logFile = '{name}.log'");
        let directory = self.working_directory(default);
        let relative = format!(
            "these relative paths start at the working directory, {}",
            directory.display()
        );
        match need {
            DaemonNeed::Background => {
                let (pid, log) = (&self.daemon.pid_file, &self.daemon.log_file);
                let (missing, lines) = match (pid, log) {
                    (Some(_), Some(_)) => return None,
                    (None, None) => (
                        "names neither".to_string(),
                        format!(
                            "add them to {FILE_NAME} ({relative}):\n    {heading}\n    {pid_line}\n    {log_line}"
                        ),
                    ),
                    (Some(_), None) => (
                        "names no `logFile`".to_string(),
                        format!(
                            "add it under `{heading}`, beside `pidFile` ({relative}):\n    {log_line}"
                        ),
                    ),
                    (None, Some(_)) => (
                        "names no `pidFile`".to_string(),
                        format!(
                            "add it under `{heading}`, beside `logFile` ({relative}):\n    {pid_line}"
                        ),
                    ),
                };
                Some(
                    Diagnostic::error(
                        "E0722",
                        format!(
                            "`skate serve -d` needs a pid file and a log file, and profile `{profile}` {missing}"
                        ),
                    )
                    .note("A server in the background has no terminal: it writes its log to `logFile`, and its process id to `pidFile`, where `skate serve stop` and `skate serve status` find it.")
                    .help(lines),
                )
            }
            DaemonNeed::Control(command) => {
                if self.daemon.pid_file.is_some() {
                    return None;
                }
                Some(
                    Diagnostic::error(
                        "E0722",
                        format!(
                            "`skate serve {command}` finds the server through its pid file, and profile `{profile}` names none"
                        ),
                    )
                    .note("A server started before the profile named a pid file can't be found this way: stop it with Ctrl-C, or with `kill` and its process id.")
                    .help(format!(
                        "name one in {FILE_NAME} ({relative}), then start the server again:\n    {heading}\n    {pid_line}"
                    )),
                )
            }
        }
    }

    /// [`working_directory`](Profile::working_directory), if it's a
    /// folder that exists; otherwise why not, and what to do. A program
    /// started in a folder that isn't there would fail later, on the
    /// first file it opened, in a request.
    pub fn usable_working_directory(&self, default: &Path) -> Result<PathBuf, String> {
        let directory = self.working_directory(default);
        let fix = match &self.working_directory {
            Some(_) => format!(
                "create it, or change `workingDirectory` under `[profiles.{}]` in {FILE_NAME}",
                self.name
            ),
            None => "create it".to_string(),
        };
        match std::fs::metadata(&directory) {
            Ok(found) if found.is_dir() => Ok(directory),
            Ok(_) => Err(format!(
                "the working directory {} is a file, not a folder: {fix}",
                directory.display()
            )),
            Err(_) => Err(format!(
                "the working directory {} doesn't exist: {fix}",
                directory.display()
            )),
        }
    }
}

/// `[profiles.<name>.subscriptions]`: the channels a process listens
/// to, each read once as the server starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriptionSettings {
    /// How many channels may be subscribed at once in a process: one
    /// more is a panic in the run that subscribes.
    pub maximum: usize,
    /// Bytes: the largest message delivered; a larger one counts as
    /// lost, and the channel's `onMissed` runs.
    pub message: u64,
    /// Bytes: what may wait for its turn on one channel; past it, what's
    /// waiting is dropped and the channel's `onMissed` runs.
    pub buffer: u64,
}

/// `[profiles.<name>.timers]`: the timers a process keeps waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimerSettings {
    /// How many may wait at once, across every `Timers` value: one more
    /// is a panic in the run that sets it. Read as the server starts.
    pub maximum: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogSettings {
    /// Entries below it aren't written.
    pub minimum_level: Level,
    /// Whether every request gets an entry, and every WebSocket one as it
    /// opens and one as it ends, or only requests answered with 500 or
    /// above.
    pub requests: bool,
}

/// A Skate version as a project names it: `MAJOR.MINOR`. A patch
/// release adds nothing a project can depend on, so it has no patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SkateVersion {
    pub major: u32,
    pub minor: u32,
}

impl SkateVersion {
    /// `'0.1'`, `'1.4'`; `Err` says what's wrong with anything else.
    pub fn parse(text: &str) -> Result<SkateVersion, String> {
        let number = |part: &str| -> Option<u32> {
            let canonical = part == "0" || (!part.starts_with('0') && !part.is_empty());
            (canonical && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        };
        let parts: Vec<&str> = text.split('.').collect();
        match parts.as_slice() {
            [major, minor] => match (number(major), number(minor)) {
                (Some(major), Some(minor)) => Ok(SkateVersion { major, minor }),
                _ => Err(format!("`{text}` isn't a Skate version")),
            },
            [_, _, _] if parts.iter().all(|p| number(p).is_some()) => Err(format!(
                "`{text}` names a patch release, and a project names only `MAJOR.MINOR`"
            )),
            _ => Err(format!("`{text}` isn't a Skate version")),
        }
    }

    /// Whether a project written for `self` runs on `running`: an older
    /// Skate never runs it; a newer one does within the same major
    /// version from 1.0, and before 1.0, where each minor version may
    /// change the language, only on the same minor.
    pub fn runs_on(self, running: SkateVersion) -> bool {
        if running < self || running.major != self.major {
            return false;
        }
        self.major > 0 || running.minor == self.minor
    }
}

impl std::fmt::Display for SkateVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// The Skate this is, as a project names it: `0.4` for 0.4.0, from the
/// workspace version. Code and tests that write a project's `skate`
/// line take it from here, so nothing but `Cargo.toml` moves when
/// `make release` starts the next version.
pub fn read_current_minor() -> SkateVersion {
    SkateVersion::parse(&skate_version_text(env!("CARGO_PKG_VERSION")))
        .expect("the workspace version is MAJOR.MINOR.PATCH")
}

fn skate_version_text(full: &str) -> String {
    full.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// A change a project moving to `version` has to make by hand, since
/// moving `skate` alone doesn't make it and `skate check` can't always
/// find where it's needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub version: SkateVersion,
    /// What the version changed, as a sentence.
    pub what: &'static str,
    /// What to do about it.
    pub fix: &'static str,
}

/// Every such change, oldest first.
const CHANGES: [Change; 1] = [Change {
    version: SkateVersion { major: 0, minor: 2 },
    what: "Skate 0.2 lets a program open only the files `skate.toml` lists under `[files]`, and none when it has no `[files]` section.",
    fix: "list each file the program opens under `[files]`, such as `write = ['guestbook.sqlite']`: `skate check` names each database file written in the code (E0719), and a path the program builds while it runs is refused when it's opened",
}];

/// The changes a project moving from `from` to `to` has to make, oldest
/// first: those of every version after `from`, up to and including `to`.
pub fn changes(from: SkateVersion, to: SkateVersion) -> impl Iterator<Item = Change> {
    CHANGES
        .into_iter()
        .filter(move |change| from < change.version && change.version <= to)
}

/// The codes that mean this Skate can't run the project at all: it names
/// another version (E0717) or none (E0718). Every command stops on them
/// before reading any code.
pub const REFUSALS: [&str; 2] = ["E0717", "E0718"];

impl Read {
    /// The diagnostic refusing the project, if this Skate can't run it.
    pub fn refusal(&self) -> Option<&Diagnostic> {
        self.diagnostics
            .iter()
            .find(|d| REFUSALS.contains(&d.code.as_str()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSettings {
    /// The oldest Skate the project runs on; this Skate's own when the
    /// file doesn't say, or says it wrongly (both reported).
    pub skate: SkateVersion,
    /// Relative to the file.
    pub source: String,
    /// Relative to `source`.
    pub entrypoint: String,
    /// Where `skate`'s value is written, when it is: a path dependency's
    /// has to equal its dependent's, and the error shows both.
    pub skate_at: Option<Span>,
    /// Where `source`'s value is written, when it is.
    pub source_at: Option<Span>,
    /// `buildSize`: the largest program `skate build` writes, in bytes,
    /// before it's compressed. At most [`LARGEST_BUILD_SIZE`].
    pub build_size: u64,
}

/// `[project] buildSize`'s default, 256 MB: over a hundred times the docs
/// site, and four files at the embedding limit.
pub const DEFAULT_BUILD_SIZE: u64 = 256 << 20;

/// The most any `buildSize` may be, and any `.sk8r` unpacks to: 4 GB. A
/// server holds the whole program in memory, unpacked, and a process
/// that needs more than this for its code and embedded files should
/// keep the files on the disk.
pub const LARGEST_BUILD_SIZE: u64 = 4 << 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettings {
    pub address: Address,
    pub workers: Workers,
    pub queue: QueueSettings,
    pub connections: ConnectionSettings,
    pub shutdown_timeout: Duration,
}

/// `server.connections`: the connections clients hold open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionSettings {
    /// How many may be open at once; past it, no more are accepted
    /// until one closes.
    pub maximum: usize,
    /// How long a client may leave unread what the server is sending
    /// before its connection is closed.
    pub stall: Duration,
}

/// Where the server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Address {
    /// `host:port`, resolved when the server starts.
    Tcp(String),
    Unix(PathBuf),
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Address::Tcp(address) => write!(f, "{address}"),
            Address::Unix(path) => write!(f, "unix:{}", path.display()),
        }
    }
}

/// How many requests run at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Workers {
    Fixed(usize),
    /// Starts with `minimum`, adding workers up to `maximum` while
    /// requests wait.
    Range {
        minimum: usize,
        maximum: usize,
    },
}

impl Workers {
    pub fn minimum(self) -> usize {
        match self {
            Workers::Fixed(count) => count,
            Workers::Range { minimum, .. } => minimum,
        }
    }

    pub fn maximum(self) -> usize {
        match self {
            Workers::Fixed(count) => count,
            Workers::Range { maximum, .. } => maximum,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueSettings {
    pub capacity: usize,
    pub wait: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitSettings {
    /// Wall-clock time for running a request.
    pub time: Limit<Duration>,
    /// Bytes of the request's values.
    pub memory: Limit<u64>,
    /// Bytes: what the top-level constants may take across every
    /// worker, checked once as the server starts.
    pub shared: u64,
    /// Bytes.
    pub body: u64,
    /// Bytes: what every request's body may take at once.
    pub bodies: u64,
    /// Bytes a second: how fast a body must arrive on average, once
    /// it has been arriving for [`UPLOAD_GRACE`].
    pub minimum_upload_per_second: u64,
}

/// `[limits] time` or `memory`: what each request starts with, and the
/// most it may raise its own to with `setLimits`. One value written in
/// `skate.toml` is both, so nothing may be raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit<T> {
    pub default: T,
    pub maximum: T,
}

impl<T: Copy + PartialEq> Limit<T> {
    /// One value as both: what a scalar in `skate.toml` means.
    pub fn fixed(value: T) -> Limit<T> {
        Limit {
            default: value,
            maximum: value,
        }
    }

    /// Whether no request may raise it.
    pub fn is_fixed(&self) -> bool {
        self.default == self.maximum
    }

    /// As `skate.toml` would write it, each value shown by `show`:
    /// `'30s'`, or `{ default = '30s', maximum = '2m' }`.
    pub fn show(&self, show: impl Fn(T) -> String) -> String {
        if self.is_fixed() {
            format!("'{}'", show(self.default))
        } else {
            format!(
                "{{ default = '{}', maximum = '{}' }}",
                show(self.default),
                show(self.maximum)
            )
        }
    }
}

/// How long a request's body may arrive at any speed before
/// `minimumUploadPerSecond` applies: 30 seconds, long enough for a slow
/// phone to send a small form whatever its speed.
pub const UPLOAD_GRACE: Duration = Duration::from_secs(30);

/// `[profiles.<name>.websockets]`: the WebSocket connections the server
/// holds open, each read once as it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebSocketSettings {
    /// How many may be open at once; one more handshake is answered 503.
    pub maximum: usize,
    /// Bytes: the largest message a client may send, its fragments
    /// joined (over it: close 1009).
    pub message: u64,
    /// Bytes: the largest state a handler may keep between messages
    /// (over it: close 1011).
    pub state: u64,
    /// Bytes: what may wait to be sent to one client (past it: close
    /// 1013).
    pub buffer: u64,
    /// How long a connection may be silent before the server pings it;
    /// silent for as long again, it's closed.
    pub ping: Duration,
}

/// `[profiles.<name>.eventStreams]`: the event streams (server-sent
/// events) the server holds open, each read once as it starts. A
/// stream's state is held to `websockets.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventStreamSettings {
    /// How many may be open at once; one more is answered 503.
    pub maximum: usize,
    /// Bytes: what may wait to be sent to one client (past it, the
    /// stream is ended).
    pub buffer: u64,
    /// How long a stream may go with nothing sent before the server
    /// sends a comment line to keep it open.
    pub ping: Duration,
}

impl Default for Config {
    /// The settings of a `skate.toml` that sets nothing but `skate`.
    fn default() -> Self {
        let file = Files::new().add(FILE_NAME, "");
        parse("", file).0
    }
}

/// Reads `text` (the contents of `file`), reporting its mistakes. A
/// setting with a mistake keeps its default.
pub fn parse(text: &str, file: FileId) -> (Config, Vec<Diagnostic>) {
    parse_as(text, file, read_current_minor())
}

/// [`parse`] as Skate `running` would read it: whether the project's
/// `skate` lets that version run it.
pub fn parse_as(text: &str, file: FileId, running: SkateVersion) -> (Config, Vec<Diagnostic>) {
    let mut reader = Reader::new(file);
    reader.source = text.to_string();
    match DeTable::parse(text) {
        Ok(table) => {
            reader.top_level(table.get_ref());
            reader.complete_profiles();
            reader.distinct_daemon_files();
            reader.rotation_needs();
            reader.proxy_needs();
            reader.blocked_clear_of_proxies();
            reader.check_skate(text, running);
        }
        Err(error) => {
            let at = error.span().unwrap_or(0..0);
            reader.diagnostics.push(
                Diagnostic::error("E0700", format!("{FILE_NAME} isn't valid TOML"))
                    .primary(reader.span(at), error.message().trim().to_string())
                    .note("`skate.toml` is TOML: `[section]` headings, then `name = value` lines, with text in quotes.")
                    .help("`skate explain config` prints a file with every setting"),
            );
        }
    }
    (reader.config(), reader.diagnostics)
}

/// A `skate.toml` read from disk.
pub struct Read {
    pub config: Config,
    /// Holds the file, for showing the diagnostics.
    pub files: Files,
    pub file: FileId,
    pub diagnostics: Vec<Diagnostic>,
}

/// The `skate.toml` of the project that claims `path`, a file or a
/// folder, if any. **A project claims only the files under its `source`
/// folder**, leaving out a folder there holding a `skate.toml` of its
/// own, which is another project; so the search goes up from `path` past
/// every `skate.toml` whose `source` doesn't hold it. `path` is
/// absolute, its symbolic links followed, and needn't exist yet (`skate
/// init` asks about a folder it would make).
pub fn find_claiming_config(path: &Path) -> Result<Option<PathBuf>, String> {
    // The project folders passed on the way up, which leave what's under
    // them out of any project whose `source` holds them.
    let mut passed: Vec<&Path> = Vec::new();
    for folder in path.ancestors() {
        let config = folder.join(FILE_NAME);
        if !config.is_file() {
            continue;
        }
        let read = read(&config)?;
        if read
            .diagnostics
            .iter()
            .any(|d| d.level == skate_diagnostics::Level::Error)
        {
            // Its `source` may be what's wrong: it claims what's under
            // it, so the command that loads it says why.
            return Ok(Some(config));
        }
        let source = folder.join(&read.config.project.source);
        let source = source.canonicalize().unwrap_or(source);
        // As a project lists its files: a project folder below the source
        // folder is left out. One at it isn't looked for: `read` refuses
        // it (E0777), so this project was returned above, to say so.
        let held = path.starts_with(&source)
            && !passed
                .iter()
                .any(|inner| inner.starts_with(&source) && *inner != source);
        if held {
            return Ok(Some(config));
        }
        passed.push(folder);
    }
    Ok(None)
}

/// Reads and checks the `skate.toml` at `path`, and what it says of
/// the folders beside it.
pub fn read(path: &Path) -> Result<Read, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
    let mut read = read_text(&text);
    // A bare `skate.toml`'s parent is the empty path: the current folder.
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if let Some(diagnostic) = check_source_folder(folder, &read.config.project) {
        read.diagnostics.push(diagnostic);
    }
    Ok(read)
}

/// Refuses the source folder of the project in `folder` when it holds a
/// `skate.toml` of its own (E0777), other than the project's own
/// folder: that folder is another project, which claims its files, while
/// this one would list them all and have none of its own. `skate init`
/// refuses to make one with the same code. [`read`] checks it; a tool
/// reading the text in memory ([`parse`]) calls this itself.
pub fn check_source_folder(folder: &Path, project: &ProjectSettings) -> Option<Diagnostic> {
    let source = folder.join(&project.source);
    let inner = source.join(FILE_NAME);
    if !inner.is_file() || source.canonicalize().ok()? == folder.canonicalize().ok()? {
        return None;
    }
    let named = project.source.trim_end_matches('/');
    let mut diagnostic = Diagnostic::error(
        "E0777",
        format!("the source folder `{named}` holds a `{FILE_NAME}` of its own"),
    );
    if let Some(at) = project.source_at {
        diagnostic = diagnostic.primary(
            at,
            format!("`{named}/{FILE_NAME}` makes it another project"),
        );
    }
    Some(
        diagnostic
            .note("A project's source folder holds that project's `.sk8` files, so it can't be another project's folder too: both would claim every file in it.")
            .help(format!(
                "move `{named}/{FILE_NAME}` and its project's files into a folder of their own inside `{named}`, such as `{named}/app/`, or set `source` to a folder that doesn't hold a `{FILE_NAME}`"
            )),
    )
}

/// [`read`] for a `skate.toml` already in hand: the one a `.sk8r`
/// carries.
pub fn read_text(text: &str) -> Read {
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text.to_string());
    let (config, diagnostics) = parse(text, file);
    Read {
        config,
        files,
        file,
        diagnostics,
    }
}

/// The annotated `skate.toml`, listing every setting.
pub fn example() -> String {
    schema::example()
}

/// A checked value.
#[derive(Debug, Clone)]
enum Value {
    Text(String),
    Address(Address),
    Count(usize),
    Workers(Workers),
    Duration(Duration),
    Size(u64),
    TimeLimit(Limit<Duration>),
    MemoryLimit(Limit<u64>),
    Level(Level),
    Boolean(bool),
    Destinations(Vec<Destination>),
    Files(Vec<FileEntry>),
    Commands(Vec<CommandEntry>),
    SkateVersion(SkateVersion),
    Rotation(LogInterval),
    Proxies(Vec<TrustedProxy>),
    ForwardedHeader(ForwardedHeader),
    Scheme(Scheme),
    /// Each entry with where it's written, for a check against the
    /// profile's proxies.
    Blocked(Vec<(cidr::Cidr, Range<usize>)>),
    Hosts(Vec<String>),
}

struct Reader {
    file: FileId,
    /// The file's text, for a fix that moves a line.
    source: String,
    /// Where `[project]`'s heading is, and `skate`'s value, if written.
    project_heading: Option<Range<usize>>,
    skate_at: Option<Range<usize>>,
    /// By path: `profiles.production.server.queue.wait`.
    values: HashMap<String, Value>,
    /// Every setting written, valid or not, by path: a declared profile
    /// is told only about the ones it didn't write at all.
    written: HashSet<String>,
    /// The profiles the file names, with where their names are.
    declared: Vec<(String, Range<usize>)>,
    /// The scripts the file declares, with where their names are.
    scripts: Vec<(String, Range<usize>)>,
    /// Where each setting's value is written, by path, for a check that
    /// reads two settings together.
    value_at: HashMap<String, Range<usize>>,
    /// Each profile's `parameters` table, by profile name.
    parameters: HashMap<String, Parameters>,
    package: Option<PackageSettings>,
    dependencies: Vec<Dependency>,
    package_policy: PackagePolicy,
    diagnostics: Vec<Diagnostic>,
}

impl Reader {
    fn new(file: FileId) -> Reader {
        Reader {
            file,
            source: String::new(),
            project_heading: None,
            skate_at: None,
            values: HashMap::new(),
            written: HashSet::new(),
            declared: Vec::new(),
            scripts: Vec::new(),
            value_at: HashMap::new(),
            parameters: HashMap::new(),
            package: None,
            dependencies: Vec::new(),
            package_policy: PackagePolicy::default(),
            diagnostics: Vec::new(),
        }
    }

    fn span(&self, range: Range<usize>) -> Span {
        Span {
            file: self.file,
            start: range.start,
            end: range.end,
        }
    }

    fn top_level(&mut self, table: &DeTable<'_>) {
        for (key, value) in table {
            let name = key.get_ref().as_ref();
            if name == "profiles" {
                match value.get_ref() {
                    DeValue::Table(profiles) => self.profiles(profiles),
                    other => self.wrong_type(
                        value.span(),
                        name,
                        "a table of profiles, such as `[profiles.production.server]`",
                        other,
                    ),
                }
                continue;
            }
            if name == SCRIPTS {
                match value.get_ref() {
                    DeValue::Table(scripts) => self.read_scripts(scripts),
                    other => self.wrong_type(
                        value.span(),
                        name,
                        "a table of scripts, such as `[scripts.prune]` with `entrypoint = 'scripts/prune.sk8'` below it",
                        other,
                    ),
                }
                continue;
            }
            if let Some(section) = ["package", "dependencies", "packages"]
                .into_iter()
                .find(|s| *s == name)
            {
                match value.get_ref() {
                    DeValue::Table(inner) => match section {
                        "package" => self.package(inner, key.span()),
                        "dependencies" => self.dependencies(inner),
                        _ => self.package_policy(inner),
                    },
                    other => self.wrong_type(
                        value.span(),
                        name,
                        &format!("a section, `[{name}]`, with its entries below it"),
                        other,
                    ),
                }
                continue;
            }
            // `[network]`, `[files]` and `[http]` are both: top-level
            // sections, and a profile's.
            if !SECTIONS.iter().any(|s| s.name == name)
                && PROFILE_SECTIONS.iter().any(|s| s.name == name)
            {
                self.outside_profile(key.span(), name);
                continue;
            }
            if name == "project" {
                self.project_heading = Some(key.span());
            }
            let Some(section) = SECTIONS.iter().find(|s| s.name == name) else {
                let mut names: Vec<&str> = SECTIONS.iter().map(|s| s.name).collect();
                names.extend(["package", "dependencies", "packages", "profiles", SCRIPTS]);
                self.unknown(key.span(), name, None, &names);
                continue;
            };
            match value.get_ref() {
                DeValue::Table(inner) => self.settings(inner, section.name, section.settings),
                other => self.wrong_type(
                    value.span(),
                    name,
                    &format!("a section, `[{name}]`, with its settings below it"),
                    other,
                ),
            }
        }
    }

    /// `[profiles]`: each key a profile, each holding the sections of
    /// [`PROFILE_SECTIONS`].
    fn profiles(&mut self, table: &DeTable<'_>) {
        for (key, value) in table {
            let name = key.get_ref().as_ref().to_string();
            if !self.declared.iter().any(|(declared, _)| *declared == name) {
                self.declared.push((name.clone(), key.span()));
            }
            let path = format!("profiles.{name}");
            let DeValue::Table(sections) = value.get_ref() else {
                self.wrong_type(
                    value.span(),
                    &name,
                    &format!("a profile's settings, such as `[{path}.server]`"),
                    value.get_ref(),
                );
                continue;
            };
            for (key, value) in sections {
                let section_name = key.get_ref().as_ref();
                if let Some(setting) = PROFILE_SETTINGS.iter().find(|s| s.name == section_name) {
                    let setting_path = format!("{path}.{section_name}");
                    self.written.insert(setting_path.clone());
                    if let Some(value) = self.value(setting, value) {
                        self.values.insert(setting_path, value);
                    }
                    continue;
                }
                if section_name == PARAMETERS {
                    let table_path = format!("{path}.{PARAMETERS}");
                    match value.get_ref() {
                        DeValue::Table(inner) => {
                            let read = self.parameter_table(inner, key.span(), &table_path);
                            self.parameters.insert(name.clone(), read);
                        }
                        other => self.wrong_type(
                            value.span(),
                            section_name,
                            &format!("a table, `[{table_path}]`, with the app's values below it"),
                            other,
                        ),
                    }
                    continue;
                }
                let Some(section) = PROFILE_SECTIONS.iter().find(|s| s.name == section_name) else {
                    let mut names: Vec<&str> = PROFILE_SECTIONS.iter().map(|s| s.name).collect();
                    names.push(PARAMETERS);
                    let table = matches!(value.get_ref(), DeValue::Table(_));
                    self.unknown_section(key.span(), section_name, &path, &names, table);
                    continue;
                };
                let section_path = format!("{path}.{section_name}");
                match value.get_ref() {
                    DeValue::Table(inner) => self.settings(inner, &section_path, section.settings),
                    other => self.wrong_type(
                        value.span(),
                        section_name,
                        &format!("a section, `[{section_path}]`, with its settings below it"),
                        other,
                    ),
                }
            }
        }
    }

    /// `[scripts]`: each key a script, holding its `entrypoint` and the
    /// sections of [`SCRIPT_SECTIONS`].
    fn read_scripts(&mut self, table: &DeTable<'_>) {
        for (key, value) in table {
            let name = key.get_ref().as_ref().to_string();
            if name.is_empty() || name.contains(['.', '/']) {
                let fixed = name.replace(['.', '/'], "-");
                let fixed = if fixed.is_empty() { "prune" } else { &fixed };
                self.diagnostics.push(
                    Diagnostic::error(
                        "E0703",
                        format!("name the script `{fixed}`: a script's name can't hold `.` or `/`"),
                    )
                    .primary(self.span(key.span()), "the script's name")
                    .note("`skate run` reads a name with a `/` or ending in `.sk8` as a path to a file, so a name may hold neither, nor a `.`.")
                    .help(format!("call it `[scripts.{fixed}]`")),
                );
                continue;
            }
            let path = format!("{SCRIPTS}.{name}");
            let DeValue::Table(inner) = value.get_ref() else {
                self.wrong_type(
                    value.span(),
                    &name,
                    &format!("a script's settings, `[{path}]` with `entrypoint = 'scripts/{name}.sk8'` below it"),
                    value.get_ref(),
                );
                continue;
            };
            self.scripts.push((name.clone(), key.span()));
            for (key, value) in inner {
                let setting = key.get_ref().as_ref();
                if setting == SCRIPT_ENTRYPOINT.name {
                    let at = format!("{path}.{setting}");
                    self.written.insert(at.clone());
                    self.value_at.insert(at.clone(), value.span());
                    if let Some(value) = self.value(&SCRIPT_ENTRYPOINT, value) {
                        self.values.insert(at, value);
                    }
                    continue;
                }
                let Some(section) = SCRIPT_SECTIONS.iter().find(|s| s.name == setting) else {
                    let mut names: Vec<&str> = vec![SCRIPT_ENTRYPOINT.name];
                    names.extend(SCRIPT_SECTIONS.iter().map(|s| s.name));
                    self.unknown(key.span(), setting, Some(&path), &names);
                    continue;
                };
                let section_path = format!("{path}.{setting}");
                match value.get_ref() {
                    DeValue::Table(table) => self.settings(table, &section_path, section.settings),
                    other => self.wrong_type(
                        value.span(),
                        setting,
                        &format!("a section, `[{section_path}]`, with its settings below it"),
                        other,
                    ),
                }
            }
            if !self.written.contains(&format!("{path}.entrypoint")) {
                self.diagnostics.push(
                    Diagnostic::error(
                        "E0703",
                        format!("give `[{path}]` its file: `entrypoint = 'scripts/{name}.sk8'`"),
                    )
                    .primary(self.span(key.span()), "no `entrypoint`")
                    .note("A declared script names the file it runs, relative to `[project] source`.")
                    .help(format!("add `entrypoint = 'scripts/{name}.sk8'` under `[{path}]`, naming the script's file")),
                );
            }
        }
    }

    /// A declared profile must write every setting: tells it which it
    /// didn't. The built-in two have defaults, so they're never told.
    fn complete_profiles(&mut self) {
        let declared = std::mem::take(&mut self.declared);
        for (name, at) in &declared {
            if name == DEVELOPMENT || name == PRODUCTION {
                continue;
            }
            let missing: Vec<(String, &'static Setting)> = leaves(PROFILE_SECTIONS)
                .into_iter()
                .filter(|(path, setting)| {
                    let section = path.split('.').next().unwrap_or_default();
                    schema::must_declare(section, setting)
                })
                .filter(|(path, _)| !self.written.contains(&format!("profiles.{name}.{path}")))
                .collect();
            if !missing.is_empty() {
                self.incomplete(at.clone(), name, &missing);
            }
        }
        self.declared = declared;
    }

    /// E0703 for a profile whose `pidFile` and `logFile` are one file: the
    /// log would be written over the process id, and the next start would
    /// read a log line as one.
    fn distinct_daemon_files(&mut self) {
        let mut names: Vec<String> = vec![DEVELOPMENT.to_string(), PRODUCTION.to_string()];
        for (name, _) in &self.declared {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        for name in names {
            let text = |key: &str| match self.values.get(&format!("profiles.{name}.{DAEMON}.{key}"))
            {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            };
            if let (Some(pid), Some(log)) = (text("pidFile"), text("logFile"))
                && pid == log
                && let Some(at) = self
                    .value_at
                    .get(&format!("profiles.{name}.{DAEMON}.logFile"))
                    .cloned()
            {
                self.invalid(
                    at,
                    "logFile",
                    &format!("`logFile` and `pidFile` are the same file, `{log}`"),
                    &format!(
                        "give each a file of its own, such as `pidFile = '{}'` and `logFile = '{}'`",
                        sibling(&pid, "app.pid"),
                        sibling(&log, "app.log")
                    ),
                );
            }
        }
    }

    /// E0724 for a profile's `rotateLog` without the settings it needs,
    /// `keepLogs` and `logFile`, or a `keepLogs` with nothing to keep.
    fn rotation_needs(&mut self) {
        let mut names: Vec<String> = vec![DEVELOPMENT.to_string(), PRODUCTION.to_string()];
        for (name, _) in &self.declared {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        for name in names {
            let path = |key: &str| format!("profiles.{name}.{DAEMON}.{key}");
            let heading = format!("[profiles.{name}.{DAEMON}]");
            let rotate = self.value_at.get(&path("rotateLog")).cloned();
            let keep = self.value_at.get(&path("keepLogs")).cloned();
            let log_file = self.written.contains(&path("logFile"));
            let every = match self.values.get(&path("rotateLog")) {
                Some(Value::Rotation(every)) => Some(*every),
                _ => None,
            };
            match (rotate, keep) {
                (Some(rotate), keep) => {
                    if keep.is_none() {
                        self.keep_logs_missing(rotate.clone(), &name, &heading, every);
                    }
                    if !log_file {
                        self.log_file_missing(rotate, &name, &heading);
                    }
                }
                (None, Some(keep)) => self.nothing_to_keep(keep, &name, &heading),
                (None, None) => {}
            }
        }
    }

    /// Every `blockedCidrs` entry profile `name` has, the top-level
    /// list's first, each once, with where it's written.
    fn blocked(&self, name: &str) -> Vec<(cidr::Cidr, Range<usize>)> {
        let mut all: Vec<(cidr::Cidr, Range<usize>)> = Vec::new();
        for path in [
            "http.blockedCidrs".to_string(),
            format!("profiles.{name}.http.blockedCidrs"),
        ] {
            if let Some(Value::Blocked(list)) = self.values.get(&path) {
                for (range, at) in list {
                    if !all.iter().any(|(seen, _)| seen == range) {
                        all.push((*range, at.clone()));
                    }
                }
            }
        }
        all
    }

    /// E0703 for a `blockedCidrs` entry holding one of the profile's
    /// trusted proxies, or this machine's loopback address: every client
    /// behind the proxy, or the proxy itself, would be refused.
    fn blocked_clear_of_proxies(&mut self) {
        let mut names: Vec<String> = vec![DEVELOPMENT.to_string(), PRODUCTION.to_string()];
        for (name, _) in &self.declared {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        let loopback = [
            cidr::Cidr::v4([127, 0, 0, 1], 32),
            cidr::Cidr::v6([0, 0, 0, 0, 0, 0, 0, 1], 128),
        ];
        let mut reported: Vec<Range<usize>> = Vec::new();
        for name in names {
            let trusted: Vec<(cidr::Cidr, String)> = match self
                .values
                .get(&format!("profiles.{name}.http.trustedProxies"))
            {
                Some(Value::Proxies(list)) => list
                    .iter()
                    .filter_map(|proxy| match proxy.kind {
                        ProxyKind::Range(range) => Some((range, proxy.text())),
                        ProxyKind::Unix => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for (range, at) in self.blocked(&name) {
                if reported.contains(&at) {
                    continue;
                }
                let held = if let Some(local) = loopback.iter().find(|l| range.overlaps(**l)) {
                    Some((
                        format!("`'{range}'` holds this machine's loopback address, `{}`", local.network()),
                        "a request from this machine, or from a proxy on it that `trustedProxies` doesn't list, would be refused".to_string(),
                    ))
                } else {
                    trusted.iter().find(|(proxy, _)| range.overlaps(*proxy)).map(|(_, text)| {
                        (
                            format!("`'{range}'` holds `'{text}'`, a proxy profile `{name}` trusts"),
                            "a request the proxy sends without naming its client would be refused, and so would every client if the proxy stops naming them".to_string(),
                        )
                    })
                };
                if let Some((problem, why)) = held {
                    reported.push(at.clone());
                    self.diagnostics.push(
                        Diagnostic::error("E0703", problem)
                            .primary(self.span(at), "the value of `blockedCidrs`")
                            .note(format!("Blocking it means {why}."))
                            .help("list only the clients to refuse, such as `'198.51.100.0/24'`: a proxy and this machine are never blocked"),
                    );
                }
            }
        }
    }

    /// E0768 for a profile's `trustedProxies` without `forwardedHeader`,
    /// or the reverse: each is half of one decision.
    fn proxy_needs(&mut self) {
        let mut names: Vec<String> = vec![DEVELOPMENT.to_string(), PRODUCTION.to_string()];
        for (name, _) in &self.declared {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        for name in names {
            let path = |key: &str| format!("profiles.{name}.http.{key}");
            let heading = format!("[profiles.{name}.http]");
            let proxies = match self.values.get(&path("trustedProxies")) {
                Some(Value::Proxies(list)) => Some(list.clone()),
                _ => None,
            };
            let proxies_at = self.value_at.get(&path("trustedProxies")).cloned();
            let header_at = self.value_at.get(&path("forwardedHeader")).cloned();
            let header_written = self.written.contains(&path("forwardedHeader"));
            match (proxies, proxies_at, header_at) {
                (Some(list), Some(at), _) if !list.is_empty() && !header_written => {
                    self.diagnostics.push(
                        Diagnostic::error(
                            "E0768",
                            format!("profile `{name}` trusts proxies, and doesn't say which header they name the client in"),
                        )
                        .primary(self.span(at), "`trustedProxies` needs `forwardedHeader`")
                        .note("Only the one header your proxy sets is read: trusting both would let a client send the one the proxy doesn't overwrite.")
                        .help(format!(
                            "add the header your proxy sets under `{heading}`, beside `trustedProxies` (`'forwarded'` for RFC 7239's):\n    forwardedHeader = 'x-forwarded-for'"
                        )),
                    );
                }
                // An empty list is no proxy; a list with a mistake in it
                // is reported for that already.
                (list, _, Some(at))
                    if list.as_ref().is_some_and(Vec::is_empty)
                        || !self.written.contains(&path("trustedProxies")) =>
                {
                    let header = match self.values.get(&path("forwardedHeader")) {
                        Some(Value::ForwardedHeader(header)) => header.name(),
                        _ => "x-forwarded-for",
                    };
                    self.diagnostics.push(
                        Diagnostic::error(
                            "E0768",
                            format!("profile `{name}` reads `{header}`, and trusts no proxy to send it"),
                        )
                        .primary(self.span(at), "`forwardedHeader` needs `trustedProxies`")
                        .note("Anyone can send the header, so it's read only from a peer the profile trusts; with none, it's never read.")
                        .help(format!(
                            "list the addresses your proxies connect from under `{heading}`, beside `forwardedHeader`, such as nginx on this machine:\n    trustedProxies = ['127.0.0.1']\nor remove `forwardedHeader`"
                        )),
                    );
                }
                _ => {}
            }
            self.scheme_needs(&name);
        }
    }

    /// E0768 for a profile's `trustedProxies` without `scheme`, or
    /// `scheme` with no proxy: behind a proxy, the deployment says how
    /// clients reach it, and without one the connection says.
    fn scheme_needs(&mut self, name: &str) {
        let path = |key: &str| format!("profiles.{name}.http.{key}");
        let heading = format!("[profiles.{name}.http]");
        let trusting = matches!(
            self.values.get(&path("trustedProxies")),
            Some(Value::Proxies(list)) if !list.is_empty()
        );
        let scheme_written = self.written.contains(&path("scheme"));
        if trusting && !scheme_written {
            let at = self
                .value_at
                .get(&path("trustedProxies"))
                .cloned()
                .unwrap_or_default();
            self.diagnostics.push(
                Diagnostic::error(
                    "E0768",
                    format!("profile `{name}` trusts proxies, and doesn't say whether clients reach them over HTTPS"),
                )
                .primary(self.span(at), "`trustedProxies` needs `scheme`")
                .note("No header is read for the scheme, since a client can send one the proxy passes on: behind a proxy, `request.url`'s scheme is the one you write.")
                .help(format!(
                    "add how clients reach your proxy under `{heading}`, beside `trustedProxies`:\n    scheme = 'https'"
                )),
            );
        }
        let untrusting = !self.written.contains(&path("trustedProxies"))
            || matches!(
                self.values.get(&path("trustedProxies")),
                Some(Value::Proxies(list)) if list.is_empty()
            );
        if scheme_written
            && untrusting
            && let Some(at) = self.value_at.get(&path("scheme")).cloned()
        {
            self.diagnostics.push(
                Diagnostic::error(
                    "E0768",
                    format!("profile `{name}` says how clients reach its proxies, and trusts no proxy"),
                )
                .primary(self.span(at), "`scheme` needs `trustedProxies`")
                .note("Without a proxy, a request's scheme is the one it connected with, so the server doesn't need `scheme`.")
                .help(format!(
                    "list the addresses your proxies connect from under `{heading}`, beside `scheme`, such as nginx on this machine:\n    trustedProxies = ['127.0.0.1']\nor remove `scheme`"
                )),
            );
        }
    }

    /// E0704: `[http] trustedProxies`, `forwardedHeader` or `scheme` at the top of
    /// the file, where `[http] trustedOrigins` is: the proxies in front
    /// of a server are the deployment's, so they're set per profile.
    fn proxies_outside_profile(&mut self, at: Range<usize>, name: &str) {
        self.diagnostics.push(
            Diagnostic::error("E0704", format!("`{name}` belongs to a profile"))
                .primary(self.span(at), "under the top-level `[http]`")
                .note("The proxies in front of a server differ by deployment, so they're set per profile: `production` is what `skate serve` runs by default.")
                .help(format!("move it under the profile it's for, such as `[profiles.{PRODUCTION}.http]`")),
        );
    }

    fn settings(&mut self, table: &DeTable<'_>, path: &str, settings: &'static [Setting]) {
        for (key, value) in table {
            let name = key.get_ref().as_ref();
            let Some(setting) = settings.iter().find(|s| s.name == name) else {
                if name == "destinations" && (path == "http" || path.ends_with(".http")) {
                    self.moved_destinations(key.span(), value.span(), path);
                    continue;
                }
                if matches!(name, "trustedProxies" | "forwardedHeader" | "scheme") && path == "http"
                {
                    self.proxies_outside_profile(key.span(), name);
                    continue;
                }
                if name == "maximum" && path == "commands" {
                    self.diagnostics.push(
                        Diagnostic::error("E0704", "`maximum` belongs to a profile")
                            .primary(self.span(key.span()), "under the top-level `[commands]`")
                            .note("How many programs may run at once depends on the machine, so it's set per profile, as a server's workers are.")
                            .help(format!("move it under the profile it's for, such as `[profiles.{PRODUCTION}.commands]`")),
                    );
                    continue;
                }
                let names: Vec<&str> = settings.iter().map(|s| s.name).collect();
                self.unknown(key.span(), name, Some(path), &names);
                continue;
            };
            let path = format!("{path}.{name}");
            if !matches!(setting.kind, Kind::Table(_)) {
                self.written.insert(path.clone());
            }
            if let Kind::Table(inner) = setting.kind {
                match value.get_ref() {
                    DeValue::Table(table) => self.settings(table, &path, inner),
                    other => self.wrong_type(
                        value.span(),
                        name,
                        &format!(
                            "a table, such as `{name} = {}`",
                            setting.default.unwrap_or("{ … }")
                        ),
                        other,
                    ),
                }
                continue;
            }
            if path == "project.skate" {
                self.skate_at = Some(value.span());
            }
            self.value_at.insert(path.clone(), value.span());
            if let Some(read) = self.value(setting, value) {
                if path == "project.buildSize"
                    && let Value::Size(bytes) = read
                    && bytes > LARGEST_BUILD_SIZE
                {
                    let largest = show_size(LARGEST_BUILD_SIZE);
                    self.invalid(
                        value.span(),
                        name,
                        &format!("`buildSize` can be at most `'{largest}'`, and this is `'{}'`", show_size(bytes)),
                        &format!("write `buildSize = '{largest}'` or less, and keep files larger than that on the disk, listed under `[files] read`, rather than embedding them"),
                    );
                    continue;
                }
                self.values.insert(path, read);
            }
        }
    }

    /// One setting's value, checked; `None` after reporting it.
    fn value(&mut self, setting: &Setting, value: &Spanned<DeValue<'_>>) -> Option<Value> {
        let name = setting.name;
        let at = value.span();
        match (setting.kind, value.get_ref()) {
            (Kind::Path, DeValue::String(text)) if !text.is_empty() => {
                Some(Value::Text(text.to_string()))
            }
            (Kind::Path, DeValue::String(_)) => {
                self.invalid(
                    at,
                    name,
                    "a path can't be empty",
                    "write a directory or file name, or remove the line for the default",
                );
                None
            }
            (Kind::Address, DeValue::String(text)) => match address(text) {
                Ok(address) => Some(Value::Address(address)),
                Err(problem) => {
                    self.invalid(at, name, &problem, "write `host:port`, such as `'127.0.0.1:8080'`, or `'unix:/run/app.sock'` for a Unix socket");
                    None
                }
            },
            (Kind::Count, DeValue::Integer(_)) => self.count(value, name).map(Value::Count),
            (Kind::Workers, DeValue::Integer(_)) => self
                .count(value, name)
                .map(|count| Value::Workers(Workers::Fixed(count))),
            (Kind::Workers, DeValue::Table(table)) => self.worker_range(at, table),
            (Kind::Duration, DeValue::String(text)) => {
                match duration(text) {
                    Ok(duration) => Some(Value::Duration(duration)),
                    Err(problem) => {
                        self.invalid(at, name, &problem, "write a whole number and a unit (`ms`, `s`, `m`, or `h`), such as `'30s'`");
                        None
                    }
                }
            }
            (Kind::Size, DeValue::String(text)) => match parse_size(text) {
                Ok(size) => Some(Value::Size(size)),
                Err(problem) => {
                    self.invalid(at, name, &problem, "write a whole number and a unit (`B`, `KB`, `MB`, or `GB`), such as `'128MB'`");
                    None
                }
            },
            (Kind::TimeLimit, DeValue::String(_)) => {
                match self.part(Kind::Duration, value, setting.name)? {
                    Value::Duration(time) => Some(Value::TimeLimit(Limit::fixed(time))),
                    other => unreachable!("{other:?}"),
                }
            }
            (Kind::TimeLimit, DeValue::Table(table)) => {
                let read = |value| match value {
                    Value::Duration(time) => time,
                    other => unreachable!("{other:?}"),
                };
                let show = |time| format!("'{}'", show_duration(time));
                self.limit_table(at, setting.name, table, Kind::Duration, read, show)
                    .map(Value::TimeLimit)
            }
            (Kind::MemoryLimit, DeValue::String(_)) => {
                match self.part(Kind::Size, value, setting.name)? {
                    Value::Size(bytes) => Some(Value::MemoryLimit(Limit::fixed(bytes))),
                    other => unreachable!("{other:?}"),
                }
            }
            (Kind::MemoryLimit, DeValue::Table(table)) => {
                let read = |value| match value {
                    Value::Size(bytes) => bytes,
                    other => unreachable!("{other:?}"),
                };
                let show = |bytes| format!("'{}'", show_size(bytes));
                self.limit_table(at, setting.name, table, Kind::Size, read, show)
                    .map(Value::MemoryLimit)
            }
            (Kind::Level, DeValue::String(text)) => match level(text) {
                Some(level) => Some(Value::Level(level)),
                None => {
                    let close = LEVELS
                        .iter()
                        .find(|l| close_enough(text, l) || l.starts_with(&**text));
                    let help = match close {
                        Some(close) => format!(
                            "did you mean `'{close}'`? The levels are `'debug'`, `'info'`, `'warning'`, and `'error'`"
                        ),
                        None => "write `'debug'`, `'info'`, `'warning'`, or `'error'`".to_string(),
                    };
                    self.invalid(at, name, &format!("`'{text}'` isn't a level"), &help);
                    None
                }
            },
            (Kind::Boolean, DeValue::Boolean(on)) => Some(Value::Boolean(*on)),
            (kind @ (Kind::Destinations | Kind::Origins), DeValue::Array(items)) => {
                let origins = matches!(kind, Kind::Origins);
                let mut list = Vec::new();
                let mut ok = true;
                for item in items.iter() {
                    let at = item.span();
                    let DeValue::String(text) = item.get_ref() else {
                        self.wrong_type(
                            at,
                            name,
                            if origins {
                                "an origin in quotes, such as `'https://admin.example.com'`"
                            } else {
                                "a destination in quotes, such as `'https://api.stripe.com'`"
                            },
                            item.get_ref(),
                        );
                        ok = false;
                        continue;
                    };
                    match destination(text) {
                        Ok((scheme, _, _))
                            if origins && !matches!(scheme.as_str(), "https" | "http") =>
                        {
                            self.invalid(at, name, &format!("`{text}` isn't a site a browser can be on: a browser's origin is `https://` or `http://`"), "list the site as a browser sends it in `Origin`: `'https://admin.example.com'`");
                            ok = false;
                        }
                        // A resource is loaded as the page's own, so
                        // over plain HTTP anyone on the way could change it.
                        Ok((scheme, host, port))
                            if setting.name == "resourceOrigins" && scheme != "https" =>
                        {
                            let port = if port == default_port(&scheme) {
                                443
                            } else {
                                port
                            };
                            let wanted = Destination {
                                scheme: "https".into(),
                                host,
                                port,
                                at: at.clone(),
                            };
                            self.invalid(at, name, &format!("`{text}` isn't `https`: a page loads its resources only over `https`, which no one on the way can change"), &format!("list the site's `https` origin: `'{}'`", wanted.text()));
                            ok = false;
                        }
                        Ok((_, host, _)) if origins && host.contains('*') => {
                            self.invalid(at, name, &format!("`{text}` names more than one site: a trusted origin is one site, as a browser sends it in `Origin`"), "list each site on its own, as a browser sends it in `Origin`: `'https://admin.example.com'`");
                            ok = false;
                        }
                        Ok((scheme, host, port)) => list.push(Destination {
                            scheme,
                            host,
                            port,
                            at,
                        }),
                        Err(problem) if origins => {
                            self.invalid(at, name, &problem, "write a scheme, a host, and a port if it isn't the scheme's own: `'https://admin.example.com'`, `'http://localhost:5173'`");
                            ok = false;
                        }
                        Err(problem) => {
                            self.invalid(at, name, &problem, "write a scheme, a host, and a port if it isn't the scheme's own: `'https://api.stripe.com'`, `'http://localhost:4010'`");
                            ok = false;
                        }
                    }
                }
                ok.then_some(Value::Destinations(list))
            }
            (Kind::Files, DeValue::Array(items)) => {
                let mut list: Vec<FileEntry> = Vec::new();
                let mut ok = true;
                for item in items.iter() {
                    let at = item.span();
                    let DeValue::String(text) = item.get_ref() else {
                        self.wrong_type(
                            at,
                            name,
                            "a file or folder in quotes, such as `'guestbook.sqlite'` or `'uploads/'`",
                            item.get_ref(),
                        );
                        ok = false;
                        continue;
                    };
                    if let Some((problem, help)) = file_entry_problem(text) {
                        self.invalid(at, name, &problem, &help);
                        ok = false;
                        continue;
                    }
                    let folder = text.ends_with('/');
                    let path = text.trim_end_matches('/').to_string();
                    if list.iter().any(|e| e.path == path && e.folder == folder) {
                        self.invalid(
                            at,
                            name,
                            &format!("`'{text}'` is listed twice"),
                            "remove one of them",
                        );
                        ok = false;
                        continue;
                    }
                    list.push(FileEntry { path, folder, at });
                }
                ok.then_some(Value::Files(list))
            }
            (Kind::Commands, DeValue::Array(items)) => {
                let mut list: Vec<CommandEntry> = Vec::new();
                let mut ok = true;
                for item in items.iter() {
                    let at = item.span();
                    let DeValue::String(text) = item.get_ref() else {
                        self.wrong_type(
                            at,
                            name,
                            "a program in quotes, such as `'git'` or `'/usr/bin/convert'`",
                            item.get_ref(),
                        );
                        ok = false;
                        continue;
                    };
                    if let Some((problem, help)) = command_entry_problem(text) {
                        self.invalid(at, name, &problem, &help);
                        ok = false;
                        continue;
                    }
                    if list.iter().any(|e| e.program == **text) {
                        self.invalid(
                            at,
                            name,
                            &format!("`'{text}'` is listed twice"),
                            "remove one of them",
                        );
                        ok = false;
                        continue;
                    }
                    list.push(CommandEntry {
                        program: text.to_string(),
                        at,
                    });
                }
                ok.then_some(Value::Commands(list))
            }
            (Kind::SkateVersion, DeValue::String(text)) => match SkateVersion::parse(text) {
                Ok(version) => Some(Value::SkateVersion(version)),
                Err(problem) => {
                    self.invalid(
                        at,
                        name,
                        &problem,
                        &format!(
                            "write the major and minor version in quotes, such as `skate = '{}'`",
                            read_current_minor()
                        ),
                    );
                    None
                }
            },
            (Kind::Directory, DeValue::String(text)) => {
                let problem = if text.is_empty() {
                    Some((
                        "a folder can't be empty".to_string(),
                        "write a folder, such as `'/var/lib/app'`, or remove the line to use the folder holding `skate.toml`".to_string(),
                    ))
                } else if text.starts_with('~') {
                    Some((
                        format!("`{text}` starts with `~`, which isn't expanded to a home folder here"),
                        "write the whole path, such as `'/home/app/data'`, or a path relative to the folder holding `skate.toml`, such as `'data'`".to_string(),
                    ))
                } else if text.contains('\0') {
                    Some((
                        "a folder's name can't contain a NUL character".to_string(),
                        "write the folder's name without it".to_string(),
                    ))
                } else {
                    None
                };
                match problem {
                    Some((problem, help)) => {
                        self.invalid(at, name, &problem, &help);
                        None
                    }
                    None => Some(Value::Text(text.to_string())),
                }
            }
            (Kind::File(example), DeValue::String(text)) => {
                let problem = if text.is_empty() {
                    Some((
                        "a file's name can't be empty".to_string(),
                        format!("write a file, such as `{name} = '{example}'`, or remove the line"),
                    ))
                } else if text.starts_with('~') {
                    Some((
                        format!(
                            "`{text}` starts with `~`, which isn't expanded to a home folder here"
                        ),
                        format!(
                            "write the whole path, such as `{name} = '{example}'`, or one relative to the profile's `workingDirectory`"
                        ),
                    ))
                } else if text.contains('\0') {
                    Some((
                        "a file's name can't contain a NUL character".to_string(),
                        "write the file's name without it".to_string(),
                    ))
                } else if text.ends_with('/') {
                    Some((
                        format!("`{text}` is a folder, and `{name}` is a file"),
                        format!(
                            "name the file in it, such as `{name} = '{text}{}'`",
                            example.rsplit('/').next().unwrap_or(example)
                        ),
                    ))
                } else {
                    None
                };
                match problem {
                    Some((problem, help)) => {
                        self.invalid(at, name, &problem, &help);
                        None
                    }
                    None => Some(Value::Text(text.to_string())),
                }
            }
            (Kind::Proxies, DeValue::Array(items)) => {
                let mut list: Vec<TrustedProxy> = Vec::new();
                let mut ok = true;
                for item in items.iter() {
                    let at = item.span();
                    let DeValue::String(text) = item.get_ref() else {
                        self.wrong_type(
                            at,
                            name,
                            "an address or a CIDR in quotes, such as `'127.0.0.1'` or `'10.0.0.0/8'`",
                            item.get_ref(),
                        );
                        ok = false;
                        continue;
                    };
                    match proxies::entry(text) {
                        Ok(kind) => list.push(TrustedProxy { kind, at }),
                        Err((problem, help)) => {
                            self.invalid(at, name, &problem, &help);
                            ok = false;
                        }
                    }
                }
                ok.then_some(Value::Proxies(list))
            }
            (Kind::Hosts, DeValue::Array(items)) => {
                let mut list: Vec<String> = Vec::new();
                let mut ok = true;
                for item in items.iter() {
                    let at = item.span();
                    let DeValue::String(text) = item.get_ref() else {
                        self.wrong_type(
                            at,
                            name,
                            "a host name in quotes, such as `'example.com'`",
                            item.get_ref(),
                        );
                        ok = false;
                        continue;
                    };
                    match host_entry(text) {
                        Ok(host) => list.push(host),
                        Err((problem, help)) => {
                            self.invalid(at, name, &problem, &help);
                            ok = false;
                        }
                    }
                }
                ok.then_some(Value::Hosts(list))
            }
            (Kind::Scheme, DeValue::String(text)) => match Scheme::parse(text) {
                Some(scheme) => Some(Value::Scheme(scheme)),
                None => {
                    let lower = text.to_ascii_lowercase();
                    let help = match Scheme::parse(lower.trim_end_matches("://")) {
                        Some(scheme) => format!("write `scheme = '{}'`", scheme.name()),
                        None => "write how clients reach your proxy: `'https'`, or `'http'` if it serves plain HTTP".to_string(),
                    };
                    self.invalid(
                        at,
                        name,
                        &format!("`'{text}'` isn't a scheme the server serves"),
                        &help,
                    );
                    None
                }
            },
            (Kind::Blocked, DeValue::Array(items)) => {
                let mut list = Vec::new();
                let mut ok = true;
                for item in items.iter() {
                    let at = item.span();
                    let DeValue::String(text) = item.get_ref() else {
                        self.wrong_type(
                            at,
                            name,
                            "a CIDR in quotes, such as `'198.51.100.0/24'` or `'203.0.113.7/32'`",
                            item.get_ref(),
                        );
                        ok = false;
                        continue;
                    };
                    match proxies::range_entry(text, proxies::List::Blocked) {
                        Ok(range) => list.push((range, at)),
                        Err((problem, help)) => {
                            self.invalid(at, name, &problem, &help);
                            ok = false;
                        }
                    }
                }
                ok.then_some(Value::Blocked(list))
            }
            (Kind::ForwardedHeader, DeValue::String(text)) => match ForwardedHeader::parse(text) {
                Some(header) => Some(Value::ForwardedHeader(header)),
                None => {
                    let lower = text.to_ascii_lowercase();
                    let help = match ForwardedHeader::parse(&lower) {
                        Some(header) => format!(
                            "write it in lowercase: `forwardedHeader = '{}'`",
                            header.name()
                        ),
                        None => "write the header your proxy sets: `'x-forwarded-for'` (nginx's `proxy_add_x_forwarded_for`, HAProxy's `option forwardfor`) or `'forwarded'` (RFC 7239)".to_string(),
                    };
                    self.invalid(
                        at,
                        name,
                        &format!("`'{text}'` isn't a header the server reads the client from"),
                        &help,
                    );
                    None
                }
            },
            (Kind::Rotation, DeValue::String(text)) => match LogInterval::parse(text) {
                Ok(every) => Some(Value::Rotation(every)),
                Err(problem) => {
                    self.not_an_interval(at, text, &problem);
                    None
                }
            },
            (kind, other) => {
                let wanted = match kind {
                    Kind::Directory => "a folder in quotes, such as `'/var/lib/app'`".to_string(),
                    Kind::File(example) => format!("a file in quotes, such as `'{example}'`"),
                    Kind::SkateVersion => {
                        format!("a version in quotes, such as `'{}'`", read_current_minor())
                    }
                    Kind::Path => "a path in quotes, such as `'src'`".to_string(),
                    Kind::Address => "an address in quotes, such as `'127.0.0.1:8080'`".to_string(),
                    Kind::Count => "a whole number, such as `256`".to_string(),
                    Kind::Workers => {
                        "a whole number, such as `8`, or `{ minimum = 2, maximum = 16 }`"
                            .to_string()
                    }
                    Kind::Duration => "a duration in quotes, such as `'30s'`".to_string(),
                    Kind::Size => "a size in quotes, such as `'128MB'`".to_string(),
                    Kind::TimeLimit => {
                        "a duration in quotes, such as `'30s'`, or `{ default = '30s', maximum = '2m' }`"
                            .to_string()
                    }
                    Kind::MemoryLimit => {
                        "a size in quotes, such as `'128MB'`, or `{ default = '128MB', maximum = '512MB' }`"
                            .to_string()
                    }
                    Kind::Level => "a level in quotes, such as `'info'`".to_string(),
                    Kind::Boolean => "`true` or `false`".to_string(),
                    Kind::Destinations => {
                        "a list of destinations, such as `['https://api.stripe.com']`".to_string()
                    }
                    Kind::Files => {
                        "a list of files and folders, such as `['guestbook.sqlite', 'uploads/']`"
                            .to_string()
                    }
                    Kind::Commands => "a list of programs, such as `['git']`".to_string(),
                    Kind::Origins => {
                        "a list of origins, such as `['https://admin.example.com']`".to_string()
                    }
                    Kind::Rotation => "an interval in quotes, such as `'1d'`".to_string(),
                    Kind::Proxies => {
                        "a list of addresses and CIDRs, such as `['127.0.0.1', '10.0.0.0/8']`"
                            .to_string()
                    }
                    Kind::ForwardedHeader => {
                        "a header's name in quotes, `'x-forwarded-for'` or `'forwarded'`"
                            .to_string()
                    }
                    Kind::Hosts => "a list of host names, such as `['example.com']`".to_string(),
                    Kind::Scheme => "a scheme in quotes, `'https'` or `'http'`".to_string(),
                    Kind::Blocked => {
                        "a list of CIDRs, such as `['198.51.100.0/24', '203.0.113.7/32']`"
                            .to_string()
                    }
                    Kind::Table(_) => unreachable!("tables are read by `settings`"),
                };
                self.wrong_type(at, name, &wanted, other);
                None
            }
        }
    }

    fn count(&mut self, value: &Spanned<DeValue<'_>>, name: &str) -> Option<usize> {
        let DeValue::Integer(integer) = value.get_ref() else {
            return None;
        };
        let digits = integer.as_str().replace('_', "");
        match usize::from_str_radix(digits.trim_start_matches('+'), integer.radix()) {
            Ok(count) if count >= 1 => Some(count),
            _ => {
                self.invalid(
                    value.span(),
                    name,
                    "this must be a whole number of at least 1",
                    "write a positive whole number",
                );
                None
            }
        }
    }

    fn worker_range(&mut self, at: Range<usize>, table: &DeTable<'_>) -> Option<Value> {
        let (mut minimum, mut maximum) = (None, None);
        let mut ok = true;
        for (key, value) in table {
            let name = key.get_ref().as_ref();
            let slot = match name {
                "minimum" => &mut minimum,
                "maximum" => &mut maximum,
                _ => {
                    self.unknown(
                        key.span(),
                        name,
                        Some("server.workers"),
                        &["minimum", "maximum"],
                    );
                    ok = false;
                    continue;
                }
            };
            match value.get_ref() {
                DeValue::Integer(_) => {
                    *slot = self.count(value, name);
                    ok &= slot.is_some();
                }
                other => {
                    self.wrong_type(value.span(), name, "a whole number, such as `2`", other);
                    ok = false;
                }
            }
        }
        if !ok {
            return None;
        }
        let (Some(minimum), Some(maximum)) = (minimum, maximum) else {
            self.invalid(
                at,
                "workers",
                "a range of workers needs both `minimum` and `maximum`",
                "write `workers = { minimum = 2, maximum = 16 }`, or a number for a fixed count",
            );
            return None;
        };
        if minimum > maximum {
            self.invalid(
                at,
                "workers",
                &format!("`minimum` ({minimum}) is more than `maximum` ({maximum})"),
                "make `maximum` at least `minimum`",
            );
            return None;
        }
        Some(Value::Workers(Workers::Range { minimum, maximum }))
    }

    /// A value of `kind` that's part of a setting (`default` in `time =
    /// { default, maximum }`), read as a setting of its own named `name`.
    fn part(
        &mut self,
        kind: Kind,
        value: &Spanned<DeValue<'_>>,
        name: &'static str,
    ) -> Option<Value> {
        let setting = Setting {
            name,
            kind,
            default: None,
            development: None,
            doc: "",
            details: "",
        };
        self.value(&setting, value)
    }

    /// `[limits] time` or `memory` (`name`) as `{ default = …, maximum =
    /// … }`: each part a value of `kind`, taken out by `take` and shown
    /// by `show`.
    fn limit_table<T: Copy + PartialOrd>(
        &mut self,
        at: Range<usize>,
        name: &str,
        table: &DeTable<'_>,
        kind: Kind,
        take: impl Fn(Value) -> T,
        show: impl Fn(T) -> String,
    ) -> Option<Limit<T>> {
        let (mut default, mut maximum) = (None, None);
        let mut ok = true;
        for (key, value) in table {
            let (slot, part) = match key.get_ref().as_ref() {
                "default" => (&mut default, "default"),
                "maximum" => (&mut maximum, "maximum"),
                other => {
                    self.unknown(
                        key.span(),
                        other,
                        Some(&format!("limits.{name}")),
                        &["default", "maximum"],
                    );
                    ok = false;
                    continue;
                }
            };
            let read = self.part(kind, value, part).map(&take);
            ok &= read.is_some();
            *slot = read;
        }
        if !ok {
            return None;
        }
        let example = match kind {
            Kind::Duration => ("'30s'", "'2m'"),
            _ => ("'128MB'", "'512MB'"),
        };
        let (Some(default), Some(maximum)) = (default, maximum) else {
            let written = default.or(maximum).map(&show);
            let one = written.as_deref().unwrap_or(example.0);
            self.invalid(
                at,
                name,
                &format!("`{name}` written as a table needs both `default` and `maximum`"),
                &format!(
                    "write both, such as `{name} = {{ default = {}, maximum = {} }}`: `default` is what each request starts with, and `maximum` the most `setLimits` may raise it to. Or write one value, `{name} = {one}`, when no request may raise it",
                    example.0, example.1
                ),
            );
            return None;
        };
        if maximum < default {
            self.invalid(
                at,
                name,
                &format!(
                    "`{name}`'s `maximum` ({}) is less than its `default` ({})",
                    show(maximum),
                    show(default)
                ),
                &format!(
                    "make `maximum` at least `default`, such as `{name} = {{ default = {}, maximum = {} }}`: `default` is what each request starts with, and `maximum` the most `setLimits` may raise it to",
                    show(maximum),
                    show(default)
                ),
            );
            return None;
        }
        Some(Limit { default, maximum })
    }

    /// A `parameters` table, or a table inside one: each value kept as
    /// JSON would hold it. What JSON has no word for is reported and left
    /// out, so the program's own check names what's missing too.
    fn parameter_table(&mut self, table: &DeTable<'_>, at: Range<usize>, path: &str) -> Parameters {
        let mut entries = Vec::new();
        for (key, value) in table {
            let name = key.get_ref().as_ref();
            let key_path = format!("{path}.{name}");
            if let Some(value) = self.parameter(value, &key_path) {
                entries.push(ParameterEntry {
                    key: name.to_string(),
                    key_at: key.span(),
                    value,
                });
            }
        }
        // The parser's tables are sorted by key; a program reading `keys`
        // gets them as written.
        entries.sort_by_key(|entry| entry.key_at.start);
        Parameters {
            at: Some(at),
            entries,
        }
    }

    fn parameter(&mut self, value: &Spanned<DeValue<'_>>, path: &str) -> Option<Parameter> {
        let at = value.span();
        let kind = match value.get_ref() {
            DeValue::String(text) => {
                if has_url_password(text) {
                    self.password_in_url(at, path);
                    return None;
                }
                ParameterKind::String(text.to_string())
            }
            DeValue::Integer(integer) => {
                let digits = integer.as_str().replace('_', "");
                let (negative, digits) = match digits.strip_prefix('-') {
                    Some(rest) => (true, rest.to_string()),
                    None => (false, digits.trim_start_matches('+').to_string()),
                };
                // TOML's integers are 64-bit, so this can't overflow.
                let magnitude = i128::from_str_radix(&digits, integer.radix()).unwrap_or(0);
                ParameterKind::Number((if negative { -magnitude } else { magnitude }).to_string())
            }
            DeValue::Float(float) => {
                let text = float.as_str().replace('_', "");
                let text = text.trim_start_matches('+');
                if text.ends_with("inf") || text.ends_with("nan") {
                    self.no_parameter(at, path, &format!("`{text}` isn't a number a program can read"), "write a finite number, or leave the key out and make the field `float | null`");
                    return None;
                }
                ParameterKind::Number(text.to_string())
            }
            DeValue::Boolean(on) => ParameterKind::Boolean(*on),
            DeValue::Datetime(_) => {
                self.no_parameter(
                    at,
                    path,
                    "a parameter can't be a TOML date or time yet",
                    "write the instant as text in RFC 3339 with `Z`, such as `'2026-11-10T09:00:00Z'`, and read it into a `Timestamp` field",
                );
                return None;
            }
            DeValue::Array(items) => {
                let mut read = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    read.push(self.parameter(item, &format!("{path}[{i}]"))?);
                }
                ParameterKind::Array(read)
            }
            DeValue::Table(table) => {
                ParameterKind::Table(self.parameter_table(table, at.clone(), path))
            }
        };
        Some(Parameter { kind, at })
    }

    // ---- diagnostics ----

    /// E0706: a parameter the program couldn't read.
    fn no_parameter(&mut self, at: Range<usize>, path: &str, problem: &str, help: &str) {
        self.diagnostics.push(
            Diagnostic::error("E0706", problem.to_string())
                .primary(self.span(at), format!("the value of `{path}`"))
                .help(help.to_string()),
        );
    }

    /// E0707: a password written into a URL, in a file that's committed.
    fn password_in_url(&mut self, at: Range<usize>, path: &str) {
        self.diagnostics.push(
            Diagnostic::error("E0707", format!("`{path}` has a password in it"))
                .primary(self.span(at), "a URL with a password")
                .note("`skate.toml` is committed, so a secret in it is in every copy of the repository, and stays in its history.")
                .help("read the URL from an environment variable instead, with `Environment.decode`, and remove it from here"),
        );
    }

    /// E0723: a `rotateLog` that isn't an hour count dividing a day or a
    /// whole number of days.
    fn not_an_interval(&mut self, at: Range<usize>, text: &str, problem: &str) {
        let hours: Vec<String> = LogInterval::HOURS
            .iter()
            .map(|hours| format!("`'{hours}h'`"))
            .collect();
        // A whole number of days written in hours: say it in days.
        let days = text
            .strip_suffix('h')
            .and_then(|hours| hours.parse::<u32>().ok())
            .filter(|hours| *hours > 0 && hours % 24 == 0)
            .map(|hours| hours / 24);
        let mut diagnostic = Diagnostic::error("E0723", problem.to_string())
            .primary(self.span(at.clone()), "the value of `rotateLog`")
            .note("The log is rotated on boundaries counted in UTC from midnight, so an interval in hours has to divide a day evenly; a longer one is a whole number of days.");
        diagnostic = match days {
            Some(days) => diagnostic.suggest(
                format!("write it in days: `rotateLog = '{days}d'`"),
                [Edit::replace(self.span(at), format!("'{days}d'"))],
                Applicability::Mechanical,
            ),
            None => diagnostic.help(format!(
                "write one of {}, or a whole number of days such as `'1d'` or `'7d'`",
                hours.join(", ")
            )),
        };
        self.diagnostics.push(diagnostic);
    }

    /// E0724: `rotateLog` without `keepLogs`, with the line to add:
    /// two weeks' worth at the profile's interval.
    fn keep_logs_missing(
        &mut self,
        at: Range<usize>,
        profile: &str,
        heading: &str,
        every: Option<LogInterval>,
    ) {
        let fortnight = 14 * 86_400;
        let keep = every.map_or(14, |every| {
            let seconds = every.seconds();
            ((fortnight + seconds - 1) / seconds).max(1)
        });
        self.diagnostics.push(
            Diagnostic::error(
                "E0724",
                format!("profile `{profile}` rotates its log, and doesn't say how many old logs to keep"),
            )
            .primary(self.span(at), "`rotateLog` needs `keepLogs`")
            .note("Each rotation leaves a compressed file beside the log, and with no number to keep they would fill the disk; `keepLogs` deletes the older ones.")
            .help(format!(
                "add it under `{heading}`, beside `rotateLog`, to keep two weeks of logs:\n    keepLogs = {keep}"
            )),
        );
    }

    /// E0724: `rotateLog` with no `logFile` to rotate.
    fn log_file_missing(&mut self, at: Range<usize>, profile: &str, heading: &str) {
        self.diagnostics.push(
            Diagnostic::error(
                "E0724",
                format!("profile `{profile}` rotates its log file, and names none"),
            )
            .primary(self.span(at), "`rotateLog` rotates `logFile`")
            .note("A server started with `-d` writes its log to `logFile`; in the foreground the log goes to standard error, for a supervisor such as systemd to keep.")
            .help(format!(
                "name the file under `{heading}`, beside `rotateLog`:\n    logFile = '/var/log/app/app.log'"
            )),
        );
    }

    /// E0724: `keepLogs` without `rotateLog`.
    fn nothing_to_keep(&mut self, at: Range<usize>, profile: &str, heading: &str) {
        self.diagnostics.push(
            Diagnostic::error(
                "E0724",
                format!("`keepLogs` says how many rotated logs to keep, and profile `{profile}` doesn't rotate its log"),
            )
            .primary(self.span(at), "nothing rotated to keep")
            .note("`keepLogs` belongs to `rotateLog`, the server's own rotation. A log that logrotate rotates is kept by logrotate's own `rotate` count.")
            .help(format!(
                "to rotate the log every day at midnight UTC, add this under `{heading}`, beside `keepLogs`:\n    rotateLog = '1d'\nor remove `keepLogs`"
            )),
        );
    }

    /// E0701: a section or setting of a profile that doesn't exist.
    /// `table` says that what's written is a section
    /// (`[profiles.qa.servr]`), not a setting (`workDirectory = …`).
    fn unknown_section(
        &mut self,
        at: Range<usize>,
        name: &str,
        profile: &str,
        names: &[&str],
        table: bool,
    ) {
        let quoted = |names: &[&str]| {
            names
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let own: Vec<&str> = PROFILE_SETTINGS.iter().map(|s| s.name).collect();
        let (what, label) = if table {
            ("section", "unknown section")
        } else {
            ("setting", "unknown setting")
        };
        let mut diagnostic =
            Diagnostic::error("E0701", format!("`[{profile}]` has no {what} `{name}`"))
                .primary(self.span(at.clone()), label)
                .note(format!(
                    "A profile's sections are {}, and its one setting outside them is {}.",
                    quoted(names),
                    quoted(&own)
                ));
        let candidates: &[&str] = if table { names } else { &own };
        match candidates.iter().find(|n| close_enough(name, n)) {
            Some(close) => {
                diagnostic = diagnostic.suggest(
                    format!("did you mean `{close}`?"),
                    [Edit::replace(self.span(at), *close)],
                    Applicability::NeedsReview,
                );
            }
            None => {
                diagnostic =
                    diagnostic.help("remove it; `skate explain config` lists every setting");
            }
        }
        self.diagnostics.push(diagnostic);
    }

    /// E0701 for `[http] destinations`, which moved to `[network]`: the
    /// fix moves the line, granting nothing new.
    fn moved_destinations(&mut self, key: Range<usize>, value: Range<usize>, path: &str) {
        let to = match path.strip_suffix("http") {
            Some(prefix) => format!("{prefix}network"),
            None => "network".to_string(),
        };
        let mut diagnostic = Diagnostic::error(
            "E0701",
            format!("`destinations` has moved from `[{path}]` to `[{to}]`"),
        )
        .primary(self.span(key.clone()), "written in its old place")
        .note("`[network] destinations` lists everywhere the program may connect, HTTP and databases alike, so it has a section of its own; `[http]` keeps `trustedOrigins`.");
        let text = self.source.clone();
        let line_start = text[..key.start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = text[value.end..]
            .find('\n')
            .map_or(text.len(), |at| value.end + at + 1);
        let own_line = text[line_start..key.start].trim().is_empty()
            && text[value.end..line_end].trim().is_empty();
        if own_line {
            let value_text = &text[value.clone()];
            let lead = if text.ends_with('\n') { "\n" } else { "\n\n" };
            let section = format!("{lead}[{to}]\ndestinations = {value_text}\n");
            diagnostic = diagnostic.suggest(
                format!("move it to `[{to}]`"),
                [
                    Edit::delete(self.span(line_start..line_end)),
                    Edit::insert(self.span(text.len()..text.len()), section),
                ],
                Applicability::Mechanical,
            );
        } else {
            diagnostic = diagnostic.help(format!(
                "write it under `[{to}]` instead: `[{to}]`, then `destinations = […]`"
            ));
        }
        self.diagnostics.push(diagnostic);
    }

    /// E0701: a section or setting that doesn't exist.
    fn unknown(&mut self, at: Range<usize>, name: &str, section: Option<&str>, names: &[&str]) {
        if let Some((old, new)) = RENAMED.iter().find(|(old, _)| *old == name)
            && names.contains(new)
        {
            // Written, so a declared profile isn't told to add it too.
            if let Some(section) = section {
                self.written.insert(format!("{section}.{new}"));
            }
            self.diagnostics.push(
                Diagnostic::error("E0701", format!("the setting `{old}` is now `{new}`"))
                    .primary(self.span(at.clone()), "written with its old name")
                    .suggest(
                        format!("rename it to `{new}`"),
                        [Edit::replace(self.span(at), *new)],
                        Applicability::Mechanical,
                    ),
            );
            return;
        }
        let (message, label) = match section {
            None => (
                format!("{FILE_NAME} has no section `[{name}]`"),
                "unknown section",
            ),
            Some(section) => (
                format!("`[{section}]` has no setting `{name}`"),
                "unknown setting",
            ),
        };
        let listed = names
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut diagnostic = Diagnostic::error("E0701", message)
            .primary(self.span(at.clone()), label)
            .note(match section {
                None => format!(
                    "The sections are {}.",
                    names
                        .iter()
                        .map(|n| format!("`[{n}]`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Some(section) => format!("The settings in `[{section}]` are {listed}."),
            });
        match names.iter().find(|n| close_enough(name, n)) {
            Some(close) => {
                diagnostic = diagnostic.suggest(
                    format!("did you mean `{close}`?"),
                    [Edit::replace(self.span(at), *close)],
                    Applicability::NeedsReview,
                );
            }
            None => {
                diagnostic =
                    diagnostic.help("remove it; `skate explain config` lists every setting");
            }
        }
        self.diagnostics.push(diagnostic);
    }

    /// E0704: a runtime setting's section at the top of the file, where
    /// it would apply to no profile in particular.
    fn outside_profile(&mut self, at: Range<usize>, name: &str) {
        self.diagnostics.push(
            Diagnostic::error(
                "E0704",
                format!("`[{name}]` belongs to a profile"),
            )
            .primary(self.span(at), "not in any profile")
            .note("How the program runs is set per profile, so each deployment's settings are read in one place: `production` (what `skate serve` runs by default) and `development` (`--profile development`).")
            .help(format!("move it under the profile it's for, such as `[profiles.{PRODUCTION}.{name}]`, and repeat it under `[profiles.{DEVELOPMENT}.{name}]` if development should have it too")),
        );
    }

    /// E0705: a declared profile that leaves settings out.
    fn incomplete(&mut self, at: Range<usize>, name: &str, missing: &[(String, &Setting)]) {
        let count = missing.len();
        let setting_word = if count == 1 { "setting" } else { "settings" };
        let mut lines = String::new();
        for (path, setting) in missing {
            let default = match setting.default {
                Some(default) => default.to_string(),
                None => std::thread::available_parallelism()
                    .map_or(4, |count| count.get())
                    .to_string(),
            };
            lines.push_str(&format!("\n    {path} = {default}"));
        }
        let mut diagnostic = Diagnostic::error(
            "E0705",
            format!("profile `{name}` doesn't set {count} {setting_word}"),
        )
        .primary(self.span(at.clone()), format!("{count} {setting_word} missing"))
        .note(format!("A profile you declare sets every setting itself, so each one is a decision you made; only `{DEVELOPMENT}` and `{PRODUCTION}` have defaults."));
        if let Some(close) = [DEVELOPMENT, PRODUCTION]
            .iter()
            .find(|b| close_enough(name, b))
        {
            diagnostic = diagnostic.suggest(
                format!("did you mean `{close}`?"),
                [Edit::replace(self.span(at), *close)],
                Applicability::NeedsReview,
            );
        }
        self.diagnostics.push(diagnostic.help(format!(
            "set each of these in `[profiles.{name}]`; the values shown are production's defaults:{lines}"
        )));
    }

    /// E0702: a value of the wrong type.
    fn wrong_type(&mut self, at: Range<usize>, name: &str, wanted: &str, found: &DeValue<'_>) {
        let with_unit = wanted.contains("duration") || wanted.contains("size");
        let found = match found {
            DeValue::String(_) => "text",
            DeValue::Integer(_) => "a whole number",
            DeValue::Float(_) => "a fraction",
            DeValue::Boolean(_) => "a boolean",
            DeValue::Datetime(_) => "a date",
            DeValue::Array(_) => "an array",
            DeValue::Table(_) => "a table",
        };
        let mut diagnostic = Diagnostic::error("E0702", format!("`{name}` is {wanted}"))
            .primary(self.span(at), format!("this is {found}"));
        if with_unit {
            diagnostic = diagnostic.note("Durations and sizes are text with a unit (`'30s'`, `'128MB'`), so the unit is always written.");
        }
        self.diagnostics
            .push(diagnostic.help("`skate explain config` shows every setting with its default"));
    }

    /// E0718 when the file doesn't say which Skate the project is for;
    /// E0717 when it names one `running` doesn't run. Malformed values
    /// were reported as they were read.
    fn check_skate(&mut self, text: &str, running: SkateVersion) {
        if self.written.contains("project.skate") {
            if let (Some(Value::SkateVersion(wanted)), Some(at)) =
                (self.values.get("project.skate"), self.skate_at.clone())
            {
                let wanted = *wanted;
                if !wanted.runs_on(running) {
                    self.toolchain_refused(at, wanted, running);
                }
            }
            return;
        }
        let line = format!("skate = '{running}'");
        let mut diagnostic = Diagnostic::error(
            "E0718",
            format!("{FILE_NAME} doesn't say which Skate the project is written for"),
        )
        .note("`[project] skate` names the oldest Skate that runs the project, so an older one refuses it with a clear message instead of failing on code it can't read.");
        // Under `[project]` when the file has that heading, or a new one at
        // the top.
        let heading = self.project_heading.clone().and_then(|at| {
            let start = text[..at.start].rfind('\n').map_or(0, |i| i + 1);
            let end = text[at.end..].find('\n').map_or(text.len(), |i| at.end + i);
            text[start..end]
                .trim_start()
                .starts_with('[')
                .then_some(start..end)
        });
        diagnostic = match heading {
            Some(heading) => {
                let after = heading.end;
                let insert = if after == text.len() {
                    format!("\n{line}\n")
                } else {
                    format!("\n{line}")
                };
                diagnostic
                    .primary(self.span(heading), "no `skate` setting here")
                    .suggest(
                        format!("say this Skate's version: `{line}`"),
                        [Edit::insert(self.span(after..after), insert)],
                        Applicability::Mechanical,
                    )
            }
            None => diagnostic
                .primary(self.span(0..0), "no `[project] skate` in the file")
                .suggest(
                    format!("say this Skate's version: `[project]` and `{line}`"),
                    [Edit::insert(
                        self.span(0..0),
                        format!("[project]\n{line}\n\n"),
                    )],
                    Applicability::Mechanical,
                ),
        };
        self.diagnostics.push(diagnostic);
    }

    /// E0717: the project names a Skate `running` isn't.
    fn toolchain_refused(&mut self, at: Range<usize>, wanted: SkateVersion, running: SkateVersion) {
        let diagnostic = if running < wanted {
            Diagnostic::error(
                "E0717",
                format!("this project needs Skate {wanted} or later, and this is Skate {running}"),
            )
            .primary(self.span(at), format!("needs Skate {wanted}"))
            .note("A project names the oldest Skate that runs it, and an older one stops here rather than failing on code it can't read.")
            .help(format!("install Skate {wanted} or later, and run the project with it"))
        } else {
            let why = if wanted.major == 0 {
                "Before 1.0, each minor version of Skate may change the language, so a project runs only on the minor version it names."
            } else {
                "A new major version of Skate may change the language, so a project runs only on the major version it names."
            };
            // What moving makes the project do by hand is said here, where
            // the move is offered, as well as by `--write` once it's made.
            let mut diagnostic = Diagnostic::error(
                "E0717",
                format!("this project is written for Skate {wanted}, and this is Skate {running}"),
            )
            .primary(self.span(at.clone()), format!("written for Skate {wanted}"))
            .note(why);
            for change in changes(wanted, running) {
                diagnostic = diagnostic
                    .note(change.what)
                    .help(format!("after moving it, {}", change.fix));
            }
            diagnostic.suggest(
                format!("move the project to Skate {running}: `skate = '{running}'`; `skate check` then reports any code that has to change"),
                [Edit::replace(self.span(at), format!("'{running}'"))],
                Applicability::Mechanical,
            )
        };
        self.diagnostics.push(diagnostic);
    }

    fn invalid(&mut self, at: Range<usize>, name: &str, problem: &str, help: &str) {
        self.diagnostics.push(
            Diagnostic::error("E0703", problem.to_string())
                .primary(self.span(at), format!("the value of `{name}`"))
                .help(help.to_string()),
        );
    }

    // ---- the result ----

    fn config(&self) -> Config {
        let project = ProjectSettings {
            skate: match self.values.get("project.skate") {
                Some(Value::SkateVersion(version)) => *version,
                _ => read_current_minor(),
            },
            source: self.text("project.source", None),
            entrypoint: self.text("project.entrypoint", None),
            skate_at: self.skate_at.clone().map(|at| self.span(at)),
            source_at: self
                .value_at
                .get("project.source")
                .map(|at| self.span(at.clone())),
            build_size: match self.get("project.buildSize", None) {
                Value::Size(size) => size,
                other => unreachable!("buildSize is {other:?}"),
            },
        };
        let mut names = vec![DEVELOPMENT.to_string(), PRODUCTION.to_string()];
        for (name, _) in &self.declared {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        let profiles = names.into_iter().map(|name| self.profile(name)).collect();
        // In the file's order, whatever order the table gives.
        let mut declared = self.scripts.clone();
        declared.sort_by_key(|(_, at)| at.start);
        let scripts = declared
            .iter()
            .filter_map(|(name, _)| {
                let path = |rest: &str| format!("{SCRIPTS}.{name}.{rest}");
                let Some(Value::Text(entrypoint)) = self.values.get(&path("entrypoint")) else {
                    return None;
                };
                let files = |access: &str| match self.values.get(&path(&format!("files.{access}")))
                {
                    Some(Value::Files(list)) => list.clone(),
                    _ => Vec::new(),
                };
                Some(Script {
                    name: name.clone(),
                    entrypoint: entrypoint.clone(),
                    entrypoint_at: self
                        .value_at
                        .get(&path("entrypoint"))
                        .cloned()
                        .unwrap_or_default(),
                    files: FileGrants {
                        read: files("read"),
                        write: files("write"),
                    },
                    destinations: match self.values.get(&path("network.destinations")) {
                        Some(Value::Destinations(list)) => list.clone(),
                        _ => Vec::new(),
                    },
                    commands: match self.values.get(&path("commands.run")) {
                        Some(Value::Commands(list)) => list.clone(),
                        _ => Vec::new(),
                    },
                    daemon: {
                        let file =
                            |key: &str| match self.values.get(&path(&format!("{DAEMON}.{key}"))) {
                                Some(Value::Text(text)) => Some(text.clone()),
                                _ => None,
                            };
                        ScriptDaemon {
                            log_file: file("logFile"),
                            pid_file: file("pidFile"),
                        }
                    },
                })
            })
            .collect();
        Config {
            project,
            package: self.package.clone(),
            dependencies: self.dependencies.clone(),
            package_policy: self.package_policy.clone(),
            profiles,
            scripts,
        }
    }

    fn profile(&self, name: String) -> Profile {
        let get = |path: &str| self.get(&format!("profiles.{name}.{path}"), Some(&name));
        let duration = |path: &str| match get(path) {
            Value::Duration(duration) => duration,
            other => unreachable!("{path} is {other:?}"),
        };
        let size = |path: &str| match get(path) {
            Value::Size(size) => size,
            other => unreachable!("{path} is {other:?}"),
        };
        Profile {
            server: ServerSettings {
                address: match get("server.address") {
                    Value::Address(address) => address,
                    other => unreachable!("{other:?}"),
                },
                workers: match self.values.get(&format!("profiles.{name}.server.workers")) {
                    Some(Value::Workers(workers)) => *workers,
                    _ => Workers::Fixed(
                        std::thread::available_parallelism().map_or(4, |count| count.get()),
                    ),
                },
                queue: QueueSettings {
                    capacity: match get("server.queue.capacity") {
                        Value::Count(count) => count,
                        other => unreachable!("{other:?}"),
                    },
                    wait: duration("server.queue.wait"),
                },
                connections: ConnectionSettings {
                    maximum: match get("server.connections.maximum") {
                        Value::Count(count) => count,
                        other => unreachable!("{other:?}"),
                    },
                    stall: duration("server.connections.stall"),
                },
                shutdown_timeout: duration("server.shutdownTimeout"),
            },
            limits: LimitSettings {
                time: match get("limits.time") {
                    Value::TimeLimit(limit) => limit,
                    other => unreachable!("{other:?}"),
                },
                memory: match get("limits.memory") {
                    Value::MemoryLimit(limit) => limit,
                    other => unreachable!("{other:?}"),
                },
                shared: size("limits.shared"),
                body: size("limits.body"),
                bodies: size("limits.bodies"),
                minimum_upload_per_second: size("limits.minimumUploadPerSecond"),
            },
            websockets: WebSocketSettings {
                maximum: match get(&format!("{WEBSOCKETS}.maximum")) {
                    Value::Count(count) => count,
                    other => unreachable!("{other:?}"),
                },
                message: size(&format!("{WEBSOCKETS}.message")),
                state: size(&format!("{WEBSOCKETS}.state")),
                buffer: size(&format!("{WEBSOCKETS}.buffer")),
                ping: duration(&format!("{WEBSOCKETS}.ping")),
            },
            event_streams: EventStreamSettings {
                maximum: match get(&format!("{EVENT_STREAMS}.maximum")) {
                    Value::Count(count) => count,
                    other => unreachable!("{other:?}"),
                },
                buffer: size(&format!("{EVENT_STREAMS}.buffer")),
                ping: duration(&format!("{EVENT_STREAMS}.ping")),
            },
            parameters: self.parameters.get(&name).cloned().unwrap_or_default(),
            destinations: {
                let mut all = match self.get("network.destinations", None) {
                    Value::Destinations(list) => list,
                    other => unreachable!("{other:?}"),
                };
                if let Some(Value::Destinations(own)) = self
                    .values
                    .get(&format!("profiles.{name}.network.destinations"))
                {
                    all.extend(own.iter().cloned());
                }
                all
            },
            files: {
                let list = |access: &str| {
                    let mut all = match self.get(&format!("files.{access}"), None) {
                        Value::Files(list) => list,
                        other => unreachable!("{other:?}"),
                    };
                    if let Some(Value::Files(own)) =
                        self.values.get(&format!("profiles.{name}.files.{access}"))
                    {
                        for entry in own {
                            if !all
                                .iter()
                                .any(|e| e.path == entry.path && e.folder == entry.folder)
                            {
                                all.push(entry.clone());
                            }
                        }
                    }
                    all
                };
                FileGrants {
                    read: list("read"),
                    write: list("write"),
                }
            },
            commands: {
                let mut run = match self.get("commands.run", None) {
                    Value::Commands(list) => list,
                    other => unreachable!("{other:?}"),
                };
                if let Some(Value::Commands(own)) =
                    self.values.get(&format!("profiles.{name}.commands.run"))
                {
                    for entry in own {
                        if !run.iter().any(|e| e.program == entry.program) {
                            run.push(entry.clone());
                        }
                    }
                }
                CommandGrants {
                    run,
                    maximum: match get("commands.maximum") {
                        Value::Count(count) => count,
                        other => unreachable!("{other:?}"),
                    },
                }
            },
            trusted_origins: {
                let mut all = match self.get("http.trustedOrigins", None) {
                    Value::Destinations(list) => list,
                    other => unreachable!("{other:?}"),
                };
                if let Some(Value::Destinations(own)) = self
                    .values
                    .get(&format!("profiles.{name}.http.trustedOrigins"))
                {
                    all.extend(own.iter().cloned());
                }
                all
            },
            resource_origins: {
                let mut all = match self.get("html.resourceOrigins", None) {
                    Value::Destinations(list) => list,
                    other => unreachable!("{other:?}"),
                };
                if let Some(Value::Destinations(own)) = self
                    .values
                    .get(&format!("profiles.{name}.html.resourceOrigins"))
                {
                    all.extend(own.iter().cloned());
                }
                all
            },
            hosts: {
                let mut all = match self.get("http.hosts", None) {
                    Value::Hosts(list) => list,
                    other => unreachable!("{other:?}"),
                };
                // The profile's own, or `development`'s default.
                if let Value::Hosts(own) = get("http.hosts") {
                    for host in own {
                        if !all.contains(&host) {
                            all.push(host);
                        }
                    }
                }
                all
            },
            proxies: Proxies {
                trusted: match self
                    .values
                    .get(&format!("profiles.{name}.http.trustedProxies"))
                {
                    Some(Value::Proxies(list)) => list.clone(),
                    _ => Vec::new(),
                },
                header: match self
                    .values
                    .get(&format!("profiles.{name}.http.forwardedHeader"))
                {
                    Some(Value::ForwardedHeader(header)) => Some(*header),
                    _ => None,
                },
                scheme: match self.values.get(&format!("profiles.{name}.http.scheme")) {
                    Some(Value::Scheme(scheme)) => Some(*scheme),
                    _ => None,
                },
            }
            .checked(),
            blocked_cidrs: self
                .blocked(&name)
                .into_iter()
                .map(|(range, _)| range)
                .collect(),
            working_directory: match self
                .values
                .get(&format!("profiles.{name}.workingDirectory"))
            {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            },
            daemon: {
                let file =
                    |key: &str| match self.values.get(&format!("profiles.{name}.{DAEMON}.{key}")) {
                        Some(Value::Text(text)) => Some(text.clone()),
                        _ => None,
                    };
                let every = match self
                    .values
                    .get(&format!("profiles.{name}.{DAEMON}.rotateLog"))
                {
                    Some(Value::Rotation(every)) => Some(*every),
                    _ => None,
                };
                let keep = match self
                    .values
                    .get(&format!("profiles.{name}.{DAEMON}.keepLogs"))
                {
                    Some(Value::Count(keep)) => Some(*keep),
                    _ => None,
                };
                let log_file = file("logFile");
                DaemonSettings {
                    pid_file: file("pidFile"),
                    rotation: match (every, keep, &log_file) {
                        (Some(every), Some(keep), Some(_)) => Some(LogRotation { every, keep }),
                        _ => None,
                    },
                    log_file,
                }
            },
            log: LogSettings {
                minimum_level: match get("log.minimumLevel") {
                    Value::Level(level) => level,
                    other => unreachable!("{other:?}"),
                },
                requests: match get("log.requests") {
                    Value::Boolean(on) => on,
                    other => unreachable!("{other:?}"),
                },
            },
            timers: TimerSettings {
                maximum: match get("timers.maximum") {
                    Value::Count(count) => count,
                    other => unreachable!("{other:?}"),
                },
            },
            subscriptions: SubscriptionSettings {
                maximum: match get("subscriptions.maximum") {
                    Value::Count(count) => count,
                    other => unreachable!("{other:?}"),
                },
                message: size("subscriptions.message"),
                buffer: size("subscriptions.buffer"),
            },
            name,
        }
    }

    fn text(&self, path: &str, profile: Option<&str>) -> String {
        match self.get(path, profile) {
            Value::Text(text) => text,
            other => unreachable!("{path} is {other:?}"),
        }
    }

    /// A setting's value, or its default: the `development` profile's own
    /// where it has one, otherwise the schema's (production's), which a
    /// declared profile only falls back to while it's being reported for
    /// leaving the setting out.
    fn get(&self, path: &str, profile: Option<&str>) -> Value {
        if let Some(value) = self.values.get(path) {
            return value.clone();
        }
        let (sections, rest) = match profile {
            Some(profile) => (
                PROFILE_SECTIONS,
                path.strip_prefix(&format!("profiles.{profile}."))
                    .unwrap_or_else(|| panic!("{path} isn't in profile {profile}")),
            ),
            None => (SECTIONS, path),
        };
        let mut parts = rest.split('.');
        let section = parts.next().unwrap_or_default();
        let mut settings = sections
            .iter()
            .find(|s| s.name == section)
            .map_or(&[][..], |s| s.settings);
        let mut setting = None;
        for part in parts {
            let found = settings.iter().find(|s| s.name == part);
            if let Some(Setting {
                kind: Kind::Table(inner),
                ..
            }) = found
            {
                settings = inner;
            }
            setting = found;
        }
        let setting = setting.unwrap_or_else(|| panic!("no setting {path}"));
        let default = match (profile, setting.development) {
            (Some(DEVELOPMENT), Some(development)) => development,
            _ => setting.default.expect("a default"),
        };
        let value = DeValue::parse(default).expect("a valid default");
        let mut reader = Reader::new(self.file);
        reader
            .value(setting, &value)
            .unwrap_or_else(|| panic!("the default of {path} is invalid"))
    }
}

/// `path` with its file's name replaced by `name`: the file beside it.
fn sibling(path: &str, name: &str) -> String {
    match path.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{name}"),
        None => name.to_string(),
    }
}

/// Every setting that holds a value, by its path within the sections.
fn leaves(sections: &'static [Section]) -> Vec<(String, &'static Setting)> {
    fn walk(prefix: &str, settings: &'static [Setting], out: &mut Vec<(String, &'static Setting)>) {
        for setting in settings {
            let path = format!("{prefix}.{}", setting.name);
            match setting.kind {
                Kind::Table(inner) => walk(&path, inner, out),
                _ => out.push((path, setting)),
            }
        }
    }
    let mut out = Vec::new();
    for section in sections {
        walk(section.name, section.settings, &mut out);
    }
    out
}

const LEVELS: [&str; 4] = ["debug", "info", "warning", "error"];

/// The section of a profile that holds the app's own values, rather than
/// the runtime's settings.
const PARAMETERS: &str = "parameters";

/// Whether `text` is a URL with a password in it:
/// `postgres://app:hunter2@db/app`. An empty password (`app:@db`) isn't
/// a secret.
fn has_url_password(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    let scheme_ok = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let password = authority
        .rsplit_once('@')
        .and_then(|(userinfo, _)| userinfo.split_once(':'))
        .map(|(_, password)| password);
    scheme_ok && password.is_some_and(|p| !p.is_empty())
}

fn level(text: &str) -> Option<Level> {
    Some(match text {
        "debug" => Level::Debug,
        "info" => Level::Info,
        "warning" => Level::Warning,
        "error" => Level::Error,
        _ => return None,
    })
}

fn address(text: &str) -> Result<Address, String> {
    if let Some(path) = text.strip_prefix("unix:") {
        if path.is_empty() {
            return Err("a Unix socket needs a path after `unix:`".into());
        }
        return Ok(Address::Unix(PathBuf::from(path)));
    }
    let Some((host, port)) = text.rsplit_once(':') else {
        return Err(format!("`{text}` has no port"));
    };
    if host.is_empty() {
        return Err(format!("`{text}` has no host"));
    }
    if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
        return Err("an IPv6 address is written in brackets, such as `[::1]:8080`".into());
    }
    if port.parse::<u16>().is_err() {
        return Err(format!("`{port}` isn't a port (0 to 65535)"));
    }
    Ok(Address::Tcp(text.to_string()))
}

/// A whole number followed by a unit, with nothing between.
fn amount<'a>(text: &'a str, what: &str) -> Result<(u64, &'a str), String> {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let (number, unit) = text.split_at(digits);
    let number: u64 = number
        .parse()
        .map_err(|_| format!("`{text}` isn't a {what}: it doesn't start with a whole number"))?;
    if number == 0 {
        return Err(format!("a {what} must be more than zero"));
    }
    Ok((number, unit))
}

/// A duration as `skate.toml` writes it, in the largest unit that holds
/// it whole: `'30s'`, `'1500ms'`, `'2m'`. For a message naming a setting's
/// value.
pub fn show_duration(duration: Duration) -> String {
    let ms = duration.as_millis();
    for (per, unit) in [
        (86_400_000, "d"),
        (3_600_000, "h"),
        (60_000, "m"),
        (1_000, "s"),
    ] {
        if ms > 0 && ms.is_multiple_of(per) {
            return format!("{}{unit}", ms / per);
        }
    }
    format!("{ms}ms")
}

/// A size as `skate.toml` writes it, in the largest unit that holds it
/// whole: `'8MB'`, `'1536KB'`, `'10B'`.
pub fn show_size(bytes: u64) -> String {
    for (per, unit) in [(1u64 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")] {
        if bytes > 0 && bytes.is_multiple_of(per) {
            return format!("{}{unit}", bytes / per);
        }
    }
    format!("{bytes}B")
}

/// An amount of memory for reading, to the nearest: `900B`, `12KB`,
/// `3.1MB`, `26MB`.
pub fn show_bytes(bytes: u64) -> String {
    shown(bytes, |n, per| (n + per / 2) / per)
}

/// [`show_bytes`] rounded up, for a total set against a limit: one just
/// over can't read as equal to it.
pub fn show_bytes_up(bytes: u64) -> String {
    shown(bytes, u64::div_ceil)
}

fn shown(bytes: u64, round: impl Fn(u64, u64) -> u64) -> String {
    const KB: u64 = 1 << 10;
    const MB: u64 = 1 << 20;
    let bytes = bytes.min(u64::MAX / 10);
    if bytes < KB {
        format!("{bytes}B")
    } else if bytes < MB {
        format!("{}KB", round(bytes, KB))
    } else if bytes < 10 * MB {
        let tenths = round(bytes * 10, MB);
        format!("{}.{}MB", tenths / 10, tenths % 10)
    } else {
        format!("{}MB", round(bytes, MB))
    }
}

/// A setting's duration, in the same two forms `Duration.parse` reads
/// (`'30s'`, `'14d'`, `'1h30m'`, `'PT30S'`). A setting is a length of
/// time to wait or keep, so it must be more than zero.
fn duration(text: &str) -> Result<Duration, String> {
    let micros = skate_duration::parse(text)?;
    if micros <= 0 {
        return Err(format!(
            "`{text}` is too short: a duration must be more than zero"
        ));
    }
    Ok(Duration::from_micros(micros.unsigned_abs()))
}

/// A size as `skate.toml` writes it (`'128MB'`), in bytes: for a flag
/// that takes one, read the way a setting is.
pub fn parse_size(text: &str) -> Result<u64, String> {
    let (number, unit) = amount(text, "size")?;
    let per: u64 = match unit {
        "B" => 1,
        "KB" => 1 << 10,
        "MB" => 1 << 20,
        "GB" => 1 << 30,
        _ => return Err(format!("`{unit}` isn't a unit of size")),
    };
    Ok(number.saturating_mul(per))
}

/// Settings that a version of Skate renamed: the old name and the new.
const RENAMED: &[(&str, &str)] = &[
    ("minimum_level", "minimumLevel"),
    ("shutdown_timeout", "shutdownTimeout"),
];

/// Whether `a` is close enough to `b` to be offered as a "did you mean".
pub fn close_enough(a: &str, b: &str) -> bool {
    let limit = if b.len() <= 4 { 1 } else { 2 };
    a != b && edit_distance(&a.to_lowercase(), b) <= limit
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(ca != *cb);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests;
