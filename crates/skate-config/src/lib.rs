//! `skate.toml`: a project's settings.
//!
//! [`parse`] reads the file into a [`Config`], every setting optional
//! with a default, and reports mistakes as diagnostics in the file: TOML
//! that doesn't parse (E0700), a section or setting that doesn't exist
//! (E0701, with the closest name), a value of the wrong type (E0702) and
//! a value that can't be right (E0703). [`example`] is the annotated
//! file listing every setting, as `skate config --example` prints it.

mod schema;

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Files, Span};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use schema::{Kind, SECTIONS, Setting};

/// The file's name, next to which a project's code lives.
pub const FILE_NAME: &str = "skate.toml";

/// The settings, defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub project: ProjectSettings,
    pub server: ServerSettings,
    pub limits: LimitSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSettings {
    /// Relative to the file.
    pub source: String,
    /// Relative to `source`.
    pub entrypoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettings {
    pub address: Address,
    pub workers: Workers,
    pub queue: QueueSettings,
    pub shutdown_timeout: Duration,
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
    pub time: Duration,
    /// Bytes.
    pub memory: u64,
    /// Bytes.
    pub body: u64,
}

impl Default for Config {
    /// The settings of an empty `skate.toml`.
    fn default() -> Self {
        let file = Files::new().add(FILE_NAME, "");
        parse("", file).0
    }
}

/// Reads `text` (the contents of `file`), reporting its mistakes. A
/// setting with a mistake keeps its default.
pub fn parse(text: &str, file: FileId) -> (Config, Vec<Diagnostic>) {
    let mut reader = Reader {
        file,
        values: HashMap::new(),
        diagnostics: Vec::new(),
    };
    match DeTable::parse(text) {
        Ok(table) => reader.top_level(table.get_ref()),
        Err(error) => {
            let at = error.span().unwrap_or(0..0);
            reader.diagnostics.push(
                Diagnostic::error("E0700", format!("{FILE_NAME} isn't valid TOML"))
                    .primary(reader.span(at), error.message().trim().to_string())
                    .note("`skate.toml` is TOML: `[section]` headings, then `name = value` lines, with text in quotes.")
                    .help("`skate config --example` prints a file with every setting"),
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

/// Reads and checks the `skate.toml` at `path`.
pub fn read(path: &Path) -> Result<Read, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text.clone());
    let (config, diagnostics) = parse(&text, file);
    Ok(Read {
        config,
        files,
        file,
        diagnostics,
    })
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
}

struct Reader {
    file: FileId,
    /// By path: `server.queue.wait`.
    values: HashMap<String, Value>,
    diagnostics: Vec<Diagnostic>,
}

impl Reader {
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
            let Some(section) = SECTIONS.iter().find(|s| s.name == name) else {
                let names: Vec<&str> = SECTIONS.iter().map(|s| s.name).collect();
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

    fn settings(&mut self, table: &DeTable<'_>, path: &str, settings: &'static [Setting]) {
        for (key, value) in table {
            let name = key.get_ref().as_ref();
            let Some(setting) = settings.iter().find(|s| s.name == name) else {
                let names: Vec<&str> = settings.iter().map(|s| s.name).collect();
                self.unknown(key.span(), name, Some(path), &names);
                continue;
            };
            let path = format!("{path}.{name}");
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
            if let Some(value) = self.value(setting, value) {
                self.values.insert(path, value);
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
                        self.invalid(at, name, &problem, "write a whole number and a unit (`ms`, `s`, `m` or `h`), such as `'30s'`");
                        None
                    }
                }
            }
            (Kind::Size, DeValue::String(text)) => match size(text) {
                Ok(size) => Some(Value::Size(size)),
                Err(problem) => {
                    self.invalid(at, name, &problem, "write a whole number and a unit (`B`, `KB`, `MB` or `GB`), such as `'128MB'`");
                    None
                }
            },
            (kind, other) => {
                let wanted = match kind {
                    Kind::Path => "a path in quotes, such as `'src'`".to_string(),
                    Kind::Address => "an address in quotes, such as `'127.0.0.1:8080'`".to_string(),
                    Kind::Count => "a whole number, such as `256`".to_string(),
                    Kind::Workers => {
                        "a whole number, such as `8`, or `{ minimum = 2, maximum = 16 }`"
                            .to_string()
                    }
                    Kind::Duration => "a duration in quotes, such as `'30s'`".to_string(),
                    Kind::Size => "a size in quotes, such as `'128MB'`".to_string(),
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

    // ---- diagnostics ----

    /// E0701: a section or setting that doesn't exist.
    fn unknown(&mut self, at: Range<usize>, name: &str, section: Option<&str>, names: &[&str]) {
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
                    diagnostic.help("remove it; `skate config --example` lists every setting");
            }
        }
        self.diagnostics.push(diagnostic);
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
            .push(diagnostic.help("`skate config --example` shows every setting with its default"));
    }

    /// E0703: a value of the right type that can't be right.
    fn invalid(&mut self, at: Range<usize>, name: &str, problem: &str, help: &str) {
        self.diagnostics.push(
            Diagnostic::error("E0703", problem.to_string())
                .primary(self.span(at), format!("the value of `{name}`"))
                .help(help.to_string()),
        );
    }

    // ---- the result ----

    fn config(&self) -> Config {
        let text = |path: &str| match self.get(path) {
            Value::Text(text) => text,
            other => unreachable!("{path} is {other:?}"),
        };
        let duration = |path: &str| match self.get(path) {
            Value::Duration(duration) => duration,
            other => unreachable!("{path} is {other:?}"),
        };
        let size = |path: &str| match self.get(path) {
            Value::Size(size) => size,
            other => unreachable!("{path} is {other:?}"),
        };
        Config {
            project: ProjectSettings {
                source: text("project.source"),
                entrypoint: text("project.entrypoint"),
            },
            server: ServerSettings {
                address: match self.get("server.address") {
                    Value::Address(address) => address,
                    other => unreachable!("{other:?}"),
                },
                workers: match self.values.get("server.workers") {
                    Some(Value::Workers(workers)) => *workers,
                    _ => Workers::Fixed(
                        std::thread::available_parallelism().map_or(4, |count| count.get()),
                    ),
                },
                queue: QueueSettings {
                    capacity: match self.get("server.queue.capacity") {
                        Value::Count(count) => count,
                        other => unreachable!("{other:?}"),
                    },
                    wait: duration("server.queue.wait"),
                },
                shutdown_timeout: duration("server.shutdown_timeout"),
            },
            limits: LimitSettings {
                time: duration("limits.time"),
                memory: size("limits.memory"),
                body: size("limits.body"),
            },
        }
    }

    /// A setting's value, or its default.
    fn get(&self, path: &str) -> Value {
        if let Some(value) = self.values.get(path) {
            return value.clone();
        }
        let mut parts = path.split('.');
        let section = parts.next().unwrap_or_default();
        let mut settings = SECTIONS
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
        let default = setting.default.expect("a default");
        let value = DeValue::parse(default).expect("a valid default");
        let mut reader = Reader {
            file: self.file,
            values: HashMap::new(),
            diagnostics: Vec::new(),
        };
        reader
            .value(setting, &value)
            .unwrap_or_else(|| panic!("the default of {path} is invalid"))
    }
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
        return Err(format!("a {what} of zero leaves nothing"));
    }
    Ok((number, unit))
}

fn duration(text: &str) -> Result<Duration, String> {
    let (number, unit) = amount(text, "duration")?;
    let per = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        _ => return Err(format!("`{unit}` isn't a unit of time")),
    };
    Ok(Duration::from_millis(number.saturating_mul(per)))
}

fn size(text: &str) -> Result<u64, String> {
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

/// Close enough to be a typo of `b`.
fn close_enough(a: &str, b: &str) -> bool {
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
