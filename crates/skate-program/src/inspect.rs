//! What a built program is and what it may do, as `skate check app.sk8r`
//! reports it: read from the `.sk8r` and the `skate.toml` built into it,
//! so a deployer can see what they're running before they run it.
//!
//! The same facts go out as JSON (the `program` object beside a run's
//! diagnostics) and as text. Only what the file records is reported:
//! what the code can do, the databases and the environment variables it
//! reads aren't recorded in a `.sk8r` yet **(later)**.

use serde::Serialize;
use skate_config::{Config, Destination, FileEntry, Profile, show_duration, show_size};

use crate::compiled::Compiled;

/// The report on one built program.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    /// The Skate that built it.
    pub built_by: String,
    /// The file it starts from, and whether it serves an `app`.
    pub runs: Runs,
    /// The source files compiled into it, the project's and its
    /// packages', as the build named them: those its roots reach.
    pub sources: Vec<String>,
    /// The scripts `skate run` can run from it, by name.
    pub scripts: Vec<ScriptReport>,
    /// The files every profile may open (`[files]`); each profile lists
    /// its own as well.
    pub files: Files,
    /// Where every profile may connect (`[network] destinations`).
    pub destinations: Vec<String>,
    /// The programs every profile may run (`[commands] run`). Skate's
    /// checks don't cover a program once it's started.
    pub commands: Vec<String>,
    pub packages: Vec<Package>,
    pub embedded: Vec<Embedded>,
    /// The languages a translator serves with missing messages that show the
    /// default's text, each the warning logged as the program starts:
    /// its headline, then its lines.
    pub partial_translations: Vec<Vec<String>>,
    pub profiles: Vec<ProfileReport>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Runs {
    pub entrypoint: Option<String>,
    pub serves_app: bool,
}

/// A script a built program holds.
#[derive(Debug, Serialize)]
pub struct ScriptReport {
    pub name: String,
    pub file: String,
    /// How it's run against the `.sk8r`, with its arguments.
    pub usage: String,
    /// The programs it may run besides the program's own
    /// (`[scripts.<name>.commands] run`).
    pub commands: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Files {
    pub read: Vec<String>,
    pub write: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Embedded {
    pub path: String,
    pub bytes: usize,
    /// SHA-256, in hex.
    pub sha256: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileReport {
    pub name: String,
    /// `skate serve` runs it when no `--profile` is given.
    pub default: bool,
    pub address: String,
    /// As written, or `None` for the folder holding the `.sk8r`.
    pub working_directory: Option<String>,
    /// `[daemon] pidFile` as written, if it is.
    pub pid_file: Option<String>,
    /// `[daemon] logFile` as written: where the log goes with `-d`.
    pub log_file: Option<String>,
    /// `[daemon] rotateLog`, as `'1d'` is written: how often the log
    /// file is rotated, with `-d`.
    pub rotate_log: Option<String>,
    /// `[daemon] keepLogs`: how many rotated logs are kept.
    pub keep_logs: Option<usize>,
    /// What a request starts with, and the most `setLimits` may raise
    /// it to when that's more: `30s`, `30s (up to 2m)`.
    pub time_limit: String,
    /// As `time_limit`: `128MB (up to 512MB)`.
    pub memory_limit: String,
    pub shared_limit: String,
    pub body_limit: String,
    /// `[websockets]`.
    pub websockets: WebSocketsReport,
    pub log_level: String,
    pub logs_every_request: bool,
    /// What this profile may open, its own entries and every profile's.
    pub files: Files,
    /// Where this profile may connect, its own and every profile's.
    pub destinations: Vec<String>,
    /// What this profile may run, its own and every profile's.
    pub commands: Vec<String>,
    /// `[commands] maximum`: how many may run at once.
    pub commands_maximum: usize,
}

/// A profile's `[websockets]`, sizes and durations as written.
#[derive(Debug, Serialize)]
pub struct WebSocketsReport {
    pub maximum: usize,
    pub message: String,
    pub state: String,
    pub buffer: String,
    pub ping: String,
}

/// The report on `compiled`, built by the Skate version `built_by`, whose
/// `skate.toml` is `config`: a file named `name` as `skate run` would be
/// given it.
pub fn inspect(compiled: &Compiled, built_by: &str, config: &Config, name: &str) -> Inspection {
    let files = |profile: Option<&Profile>| Files {
        read: profile.map_or_else(Vec::new, |p| entries(&p.files.read)),
        write: profile.map_or_else(Vec::new, |p| entries(&p.files.write)),
    };
    // What every profile has is what the profile with nothing of its own
    // has: the top-level lists. A declared profile may add, never remove,
    // so the common part is what every profile's list starts with.
    let common_files = Files {
        read: common(config, |p| entries(&p.files.read)),
        write: common(config, |p| entries(&p.files.write)),
    };
    let destinations = common(config, |p| texts(&p.destinations));
    let commands = common(config, |p| p.commands.texts());
    Inspection {
        built_by: built_by.to_string(),
        runs: Runs {
            entrypoint: compiled.entrypoint.as_ref().and_then(|module| {
                compiled
                    .files
                    .iter()
                    .find(|(m, _)| m == module)
                    .map(|(_, name)| name.clone())
            }),
            serves_app: compiled.app.is_ok(),
        },
        // The standard library's files are named `<@skate.http>`: part
        // of every program, so not worth listing.
        sources: compiled
            .files
            .iter()
            .map(|(_, name)| name)
            .filter(|name| !name.starts_with('<'))
            .cloned()
            .collect(),
        scripts: compiled
            .scripts
            .iter()
            .filter_map(|script| {
                let script_name = script.name.clone()?;
                Some(ScriptReport {
                    usage: crate::script::usage(script, &format!("{name} {script_name}")),
                    commands: config
                        .script(&script_name)
                        .map(|declared| {
                            declared
                                .commands
                                .iter()
                                .map(|e| e.program.clone())
                                .collect()
                        })
                        .unwrap_or_default(),
                    name: script_name,
                    file: script.file.clone(),
                })
            })
            .collect(),
        files: common_files,
        destinations,
        commands,
        packages: compiled
            .packages
            .iter()
            .map(|p| Package {
                name: p.name.clone(),
                version: p.version.clone(),
                capabilities: p.capabilities.clone(),
            })
            .collect(),
        embedded: compiled
            .code
            .embedded
            .iter()
            .map(|f| Embedded {
                path: f.path.clone(),
                bytes: f.contents.len(),
                sha256: f.hash.iter().map(|b| format!("{b:02x}")).collect(),
            })
            .collect(),
        partial_translations: compiled.code.announcements.clone(),
        // The one `skate serve` runs without `--profile` first.
        profiles: config
            .profiles
            .iter()
            .filter(|p| p.name == skate_config::DEFAULT_PROFILE)
            .chain(
                config
                    .profiles
                    .iter()
                    .filter(|p| p.name != skate_config::DEFAULT_PROFILE),
            )
            .map(|p| ProfileReport {
                name: p.name.clone(),
                default: p.name == skate_config::DEFAULT_PROFILE,
                address: p.server.address.to_string(),
                working_directory: p.working_directory.clone(),
                pid_file: p.daemon.pid_file.clone(),
                log_file: p.daemon.log_file.clone(),
                rotate_log: p.daemon.rotation.map(|r| r.every.to_string()),
                keep_logs: p.daemon.rotation.map(|r| r.keep),
                time_limit: show_limit(p.limits.time, show_duration),
                memory_limit: show_limit(p.limits.memory, show_size),
                shared_limit: show_size(p.limits.shared),
                body_limit: show_size(p.limits.body),
                websockets: WebSocketsReport {
                    maximum: p.websockets.maximum,
                    message: show_size(p.websockets.message),
                    state: show_size(p.websockets.state),
                    buffer: show_size(p.websockets.buffer),
                    ping: show_duration(p.websockets.ping),
                },
                log_level: p.log.minimum_level.name().to_string(),
                logs_every_request: p.log.requests,
                files: files(Some(p)),
                destinations: texts(&p.destinations),
                commands: p.commands.texts(),
                commands_maximum: p.commands.maximum,
            })
            .collect(),
    }
}

/// A `[limits]` `time` or `memory`: `30s`, or `30s (up to 2m)` when a
/// request may raise it.
fn show_limit<T: Copy + PartialEq>(limit: skate_config::Limit<T>, show: fn(T) -> String) -> String {
    if limit.is_fixed() {
        show(limit.default)
    } else {
        format!("{} (up to {})", show(limit.default), show(limit.maximum))
    }
}

fn entries(list: &[FileEntry]) -> Vec<String> {
    list.iter().map(FileEntry::text).collect()
}

fn texts(list: &[Destination]) -> Vec<String> {
    list.iter().map(Destination::text).collect()
}

/// The entries every profile's list has.
fn common(config: &Config, list: impl Fn(&Profile) -> Vec<String>) -> Vec<String> {
    let mut profiles = config.profiles.iter();
    let Some(first) = profiles.next() else {
        return Vec::new();
    };
    let mut shared = list(first);
    for profile in profiles {
        let own = list(profile);
        shared.retain(|entry| own.contains(entry));
    }
    shared
}

impl Inspection {
    /// The report as JSON, for the `program` object.
    pub fn json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("a report encodes")
    }

    /// The report as `skate check` prints it, `name` being the file as
    /// it was named.
    pub fn human(&self, name: &str) -> String {
        let mut out = String::new();
        let mut line = |label: &str, text: &str| {
            out.push_str(&format!("{label:<14} {text}\n"));
        };
        line(
            "Built by",
            &format!(
                "Skate {}. It runs on any Skate {}.",
                self.built_by,
                crate::bundle::minor(&self.built_by)
            ),
        );
        let runs = match (&self.runs.entrypoint, self.runs.serves_app) {
            (Some(file), true) => format!("{file}, serving its `app`"),
            (Some(file), false) => format!("{file}, which exports no `app` to serve"),
            (None, _) => "no entrypoint".to_string(),
        };
        line("Runs", &runs);
        line(
            "Source",
            &if self.sources.is_empty() {
                "none".to_string()
            } else {
                self.sources.join("\n               ")
            },
        );
        if !self.scripts.is_empty() {
            line(
                "Scripts",
                &self
                    .scripts
                    .iter()
                    .map(|script| format!("{}, {}: {}", script.name, script.file, script.usage))
                    .collect::<Vec<_>>()
                    .join("\n               "),
            );
        }
        out.push('\n');
        files_block(&mut out, "Files", &self.files);
        out.push_str(&format!(
            "{:<14} {}\n",
            "Connects to",
            if self.destinations.is_empty() {
                "nowhere: it has no `[network] destinations`".to_string()
            } else {
                self.destinations.join("\n               ")
            }
        ));
        let scripts_run = self.scripts.iter().any(|s| !s.commands.is_empty());
        let profiles_run = self
            .profiles
            .iter()
            .any(|p| p.commands.iter().any(|c| !self.commands.contains(c)));
        out.push_str(&format!(
            "{:<14} {}\n",
            "Runs programs",
            if self.commands.is_empty() {
                "none: it has no `[commands] run`".to_string()
            } else {
                self.commands.join("\n               ")
            }
        ));
        for script in self.scripts.iter().filter(|s| !s.commands.is_empty()) {
            out.push_str(&format!(
                "{:<14} {} also runs {}\n",
                "",
                script.name,
                script.commands.join(", ")
            ));
        }
        if !self.commands.is_empty() || scripts_run || profiles_run {
            out.push_str(&format!(
                "{:<14} Skate's checks don't cover a program once it's started: it can\n{:<14} read any file its user can, and connect anywhere.\n",
                "", ""
            ));
        }
        out.push('\n');
        out.push_str(&format!(
            "{:<14} {}\n",
            "Packages",
            if self.packages.is_empty() {
                "none".to_string()
            } else {
                self.packages
                    .iter()
                    .map(|p| {
                        let can = if p.capabilities.is_empty() {
                            "pure".to_string()
                        } else {
                            p.capabilities.join(", ")
                        };
                        format!("{} {} ({can})", p.name, p.version)
                    })
                    .collect::<Vec<_>>()
                    .join("\n               ")
            }
        ));
        out.push_str(&format!(
            "{:<14} {}\n",
            "Embedded",
            if self.embedded.is_empty() {
                "nothing".to_string()
            } else {
                self.embedded
                    .iter()
                    .map(|f| {
                        format!(
                            "{}   {}   sha256 {}…",
                            f.path,
                            skate_semantics::embed::size(f.bytes as u64),
                            &f.sha256[..16]
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n               ")
            }
        ));
        for (i, lines) in self.partial_translations.iter().enumerate() {
            let label = if i == 0 { "Translations" } else { "" };
            if let Some((headline, _)) = lines.split_first() {
                out.push_str(&format!("{label:<14} {headline}\n"));
            }
        }
        out.push('\n');
        for (i, profile) in self.profiles.iter().enumerate() {
            let label = if i == 0 { "Profiles" } else { "" };
            let default = if profile.default {
                " (the default)"
            } else {
                ""
            };
            out.push_str(&format!("{label:<14} {}{default}\n", profile.name));
            let row = |out: &mut String, what: &str, text: &str| {
                out.push_str(&format!("                 {what:<19} {text}\n"));
            };
            row(&mut out, "listens on", &profile.address);
            row(
                &mut out,
                "working directory",
                &profile
                    .working_directory
                    .clone()
                    .unwrap_or_else(|| format!("the folder holding {name}")),
            );
            row(
                &mut out,
                "limits",
                &format!(
                    "{}, {} memory, {} shared, {} body",
                    profile.time_limit,
                    profile.memory_limit,
                    profile.shared_limit,
                    profile.body_limit
                ),
            );
            let websockets = &profile.websockets;
            row(
                &mut out,
                "websockets",
                &format!(
                    "up to {}, {} a message, {} state, {} buffer, ping after {}",
                    websockets.maximum,
                    websockets.message,
                    websockets.state,
                    websockets.buffer,
                    websockets.ping
                ),
            );
            if let Some(pid_file) = &profile.pid_file {
                row(&mut out, "pid file", pid_file);
            }
            if let Some(log_file) = &profile.log_file {
                row(&mut out, "log file (-d)", log_file);
            }
            if let (Some(every), Some(keep)) = (&profile.rotate_log, profile.keep_logs) {
                row(
                    &mut out,
                    "log rotation",
                    &format!("every {every} (UTC), keeping {keep}"),
                );
            }
            let every = if profile.logs_every_request {
                ", every request"
            } else {
                ""
            };
            row(
                &mut out,
                "log",
                &format!("{} and up{every}", profile.log_level),
            );
            let own_read: Vec<&String> = profile
                .files
                .read
                .iter()
                .filter(|e| !self.files.read.contains(e))
                .collect();
            let own_write: Vec<&String> = profile
                .files
                .write
                .iter()
                .filter(|e| !self.files.write.contains(e))
                .collect();
            if !own_read.is_empty() {
                row(&mut out, "also reads", &join(&own_read));
            }
            if !own_write.is_empty() {
                row(&mut out, "also writes", &join(&own_write));
            }
            let own_destinations: Vec<&String> = profile
                .destinations
                .iter()
                .filter(|d| !self.destinations.contains(d))
                .collect();
            if !own_destinations.is_empty() {
                row(&mut out, "also connects to", &join(&own_destinations));
            }
            let own_commands: Vec<&String> = profile
                .commands
                .iter()
                .filter(|c| !self.commands.contains(c))
                .collect();
            if !own_commands.is_empty() {
                row(&mut out, "also runs", &join(&own_commands));
            }
            if !profile.commands.is_empty() {
                row(
                    &mut out,
                    "programs at once",
                    &profile.commands_maximum.to_string(),
                );
            }
        }
        out
    }
}

fn join(list: &[&String]) -> String {
    list.iter()
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn files_block(out: &mut String, label: &str, files: &Files) {
    let list = |entries: &[String]| {
        if entries.is_empty() {
            "nothing".to_string()
        } else {
            entries.join("\n                       ")
        }
    };
    out.push_str(&format!("{label:<14} read    {}\n", list(&files.read)));
    out.push_str(&format!("{:<14} write   {}\n", "", list(&files.write)));
    if files
        .read
        .iter()
        .chain(&files.write)
        .any(|e| !e.starts_with('/'))
    {
        out.push_str(&format!(
            "{:<14} Relative paths start at the working directory.\n",
            ""
        ));
    }
}
