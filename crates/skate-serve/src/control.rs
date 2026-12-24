//! `skate serve stop`, `status` and `reload`: the commands for a running
//! server, which find it through the profile's pid file.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use skate_cli::{Format, Output, exit};
use skate_config::DaemonNeed;

use crate::{Control, command, find};

/// `skate serve status`'s exit code for a server that isn't running, as
/// LSB init scripts give it: 0 is running, and 1 is kept for "couldn't
/// tell", as every other skate command uses it.
const NOT_RUNNING: u8 = 3;

/// How much longer than the profile's `shutdown_timeout` `stop` waits:
/// the server gives a request stuck in a native function its own grace
/// beyond its time limit.
const MARGIN: Duration = Duration::from_secs(10);

pub(crate) fn run(control: &Control, profile: &str, output: &Output) -> ExitCode {
    let name = control.name();
    let project = match &control.target().project {
        Some(project) => {
            if let Some(message) =
                skate_cli::refuse_bare_word(&format!("skate serve {name}"), project)
            {
                eprintln!("error: {message}");
                return ExitCode::from(exit::USAGE);
            }
            project.clone()
        }
        None => {
            // `skate serve stop` in a folder holding a project called
            // `stop` could mean either: neither is guessed.
            let here = Path::new(name);
            if here.exists() {
                let what = if here.is_dir() { "folder" } else { "file" };
                eprintln!(
                    "error: `skate serve {name}` could mean two things here: `{name}` is a command of `skate serve`, and there's also a {what} named `{name}` in this directory. To serve that project, write `skate serve ./{name}`; to {} the server of the project here, name it: `skate serve {name} {}`",
                    control.verb(),
                    skate_config::FILE_NAME
                );
                return ExitCode::from(exit::USAGE);
            }
            PathBuf::from(skate_config::FILE_NAME)
        }
    };
    let found = match find(&project) {
        Ok(found) => found,
        Err(message) => return failed(&message),
    };
    let read = &found.read;
    if !read.diagnostics.is_empty() {
        skate_cli::report(&read.diagnostics, &read.files, output);
        return failed(&format!("{} has errors", found.shown));
    }
    let profile = match found.profile(profile) {
        Ok(profile) => profile,
        Err(message) => return failed(&message),
    };
    let need = DaemonNeed::Control(name);
    if let Some(refusal) = profile.daemon_refusal(need, &found.name(), &found.directory) {
        skate_cli::report(&[refusal], &read.files, output);
        return ExitCode::from(exit::FAILURE);
    }
    let Some(written) = &profile.daemon.pid_file else {
        unreachable!("the refusal says when there's no pid file")
    };
    let path = found.daemon_file(&profile, written);
    #[cfg(unix)]
    return match control {
        Control::Status(_) => status(&path, &profile, output),
        Control::Stop(_) => stop(&path, &profile, &project, output),
        Control::Reload(_) => reload(found, &path, &profile, &project, output),
    };
    #[cfg(not(unix))]
    return failed(&format!(
        "`skate serve {name}` works on Linux, macOS, and other Unix systems only. On another system, run the server in the foreground, under a service manager that stops it"
    ));
}

fn failed(message: &str) -> ExitCode {
    eprintln!("error: {message}");
    ExitCode::from(exit::FAILURE)
}

/// Checks the project as the server will on SIGHUP, and sends SIGHUP
/// only when nothing found would stop the reload: an error in the code,
/// or a setting in `skate.toml` the server reads only as it starts that
/// differs from the one it started with (in its pid file's record).
/// What can't be checked without running the project, the top-level
/// values and `[limits] shared`, the server's log reports.
#[cfg(unix)]
fn reload(
    found: crate::Found,
    path: &Path,
    profile: &skate_config::Profile,
    project: &Path,
    output: &Output,
) -> ExitCode {
    use crate::reload::{CodeError, compile, fixed, restart_only};
    use skate_daemon::{Probe, hang_up, probe, read_record, record_path};
    let start = command("-d", &profile.name, project);
    let not_running = |why: String| {
        eprintln!(
            "error: not running: {why}, so there's no server to reload. Start one with `{start}`"
        );
        ExitCode::from(NOT_RUNNING)
    };
    let pid = match probe(path) {
        Err(error) => {
            return failed(&format!(
                "couldn't read the pid file {}: {error}",
                path.display()
            ));
        }
        Ok(Probe::Missing) => {
            return not_running(format!("there's no pid file {}", path.display()));
        }
        Ok(Probe::Stale(pid)) => {
            let which = pid.map_or_else(|| "a server".to_string(), |pid| format!("process {pid}"));
            return not_running(format!(
                "the pid file {} was left by {which}, which has stopped",
                path.display()
            ));
        }
        Ok(Probe::Running { pid: None, .. }) => {
            return failed(&format!(
                "the server holding {} is still starting and hasn't written its process id: run `{}` again in a moment",
                path.display(),
                command("reload", &profile.name, project)
            ));
        }
        Ok(Probe::Running { pid: Some(pid), .. }) => pid,
    };
    let mut problems = Vec::new();
    let now = fixed(profile, &found.directory);
    let shown = found.shown.clone();
    let directory = found.directory.clone();
    let found_files = found.read.files.clone();
    match compile(found.source, &skate_std::natives()) {
        Ok(_) => {}
        Err(CodeError::Diagnostics(diagnostics, files)) => {
            skate_cli::report(&diagnostics, &files, output);
            problems.push("the project has errors".to_string());
        }
        Err(CodeError::Unserved(nothing)) => {
            skate_cli::report(&[*nothing], &found_files, output);
            problems.push("there's nothing to serve".to_string());
        }
        Err(CodeError::Said(message)) => problems.push(message),
    }
    let record = read_record(path).filter(|record| record.pid == pid);
    if let Some(record) = &record {
        let changed = restart_only(&record.settings, &now);
        if !changed.is_empty() {
            let (what, it) = if changed.len() == 1 {
                ("a setting", "it")
            } else {
                ("settings", "them")
            };
            problems.push(format!(
                "{shown} changes {what} the server reads only as it starts, under `[profiles.{}]`:\n    {}\n  Restart the server to use {it} (`{}`, then start it as before), or change {it} back to reload the rest",
                profile.name,
                changed.join("\n    "),
                command("stop", &profile.name, project),
            ));
        }
    }
    if !problems.is_empty() {
        for problem in &problems {
            eprintln!("error: {problem}");
        }
        eprintln!(
            "not reloading: nothing was sent to process {pid}, which goes on serving as it was"
        );
        return ExitCode::from(exit::FAILURE);
    }
    match hang_up(pid) {
        Ok(true) => {}
        Ok(false) => return not_running(format!("process {pid} has stopped")),
        Err(error) => {
            return failed(&format!(
                "couldn't send SIGHUP to process {pid}: {error}. Run `{}` as the user the server runs as",
                command("reload", &profile.name, project)
            ));
        }
    }
    if !output.quiet {
        let log = match &profile.daemon.log_file {
            Some(written) => format!(
                "; a server started with `-d` logs to {}",
                profile.daemon_file(written, &directory).display()
            ),
            None => String::new(),
        };
        eprintln!(
            "sent SIGHUP to process {pid}. It goes on serving while it reloads, and its log says when the new version is serving, or why the old one still is{log}"
        );
        if record.is_none() {
            eprintln!(
                "note: {} doesn't say which settings process {pid} started with. The server itself checks for a change that needs a restart, and its log says if there is one",
                record_path(path).display()
            );
        }
    }
    ExitCode::from(exit::SUCCESS)
}

/// Says whether the server is running: on standard output, as lines for
/// people or a JSON document, with the exit code saying it too.
#[cfg(unix)]
fn status(path: &Path, profile: &skate_config::Profile, output: &Output) -> ExitCode {
    use skate_daemon::{Probe, probe};
    let probed = match probe(path) {
        Ok(probed) => probed,
        Err(error) => {
            return failed(&format!(
                "couldn't read the pid file {}: {error}",
                path.display()
            ));
        }
    };
    let (running, pid, since) = match &probed {
        Probe::Running { pid, since } => (true, *pid, since.and_then(timestamp)),
        Probe::Missing | Probe::Stale(_) => (false, None, None),
    };
    // What the server last counted: only a running server's, since a
    // server that was killed leaves its last counts behind, and only its
    // own, since a server that has just started may not have replaced
    // them yet.
    let counts = pid
        .and_then(|pid| crate::status::read(&crate::status::path(path)).filter(|f| f.pid == pid))
        .map(|file| file.counts);
    let address = profile.server.address.to_string();
    match output.format {
        Format::Json => {
            // The document every command writes, with no diagnostics,
            // and the server beside them.
            let document = Document {
                schema_version: skate_diagnostics::SCHEMA_VERSION,
                diagnostics: [],
                server: Server {
                    running,
                    pid,
                    since,
                    profile: &profile.name,
                    address: &address,
                    pid_file: path.display().to_string(),
                    counts: counts.as_ref(),
                },
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&document).expect("a document encodes")
            );
        }
        Format::Human if output.quiet => {}
        Format::Human => {
            let state = match &probed {
                Probe::Running { pid: Some(pid), .. } => match &since {
                    Some(since) => format!("process {pid}, since {since}"),
                    None => format!("process {pid}"),
                },
                Probe::Running { pid: None, .. } => {
                    "starting: it hasn't written its process id yet".to_string()
                }
                Probe::Missing => "there's no pid file, so no server holds it".to_string(),
                Probe::Stale(Some(pid)) => {
                    format!("the pid file names process {pid}, which stopped without removing it")
                }
                Probe::Stale(None) => "the pid file is left from a server that stopped".to_string(),
            };
            let label = if running { "running" } else { "not running" };
            println!("{label:<14} {state}");
            println!("{:<14} {}", "profile", profile.name);
            println!("{:<14} {address}", "address");
            println!("{:<14} {}", "pid file", path.display());
            if running {
                match &counts {
                    Some(counts) => {
                        let age = counts.at.parse::<jiff::Timestamp>().ok().and_then(|at| {
                            let age = jiff::Timestamp::now().duration_since(at);
                            std::time::Duration::try_from(age).ok()
                        });
                        for (label, text) in crate::status::lines(counts, age) {
                            println!("{label:<14} {text}");
                        }
                    }
                    None => println!(
                        "{:<14} none yet: the server writes its counts every {}s, to {}",
                        "counted",
                        crate::status::EVERY.as_secs(),
                        crate::status::path(path).display()
                    ),
                }
            }
        }
    }
    ExitCode::from(if running { exit::SUCCESS } else { NOT_RUNNING })
}

/// `skate serve status --format json`.
#[cfg(unix)]
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    schema_version: u32,
    diagnostics: [(); 0],
    server: Server<'a>,
}

/// Whether the server is running, and what it runs as.
#[cfg(unix)]
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Server<'a> {
    running: bool,
    /// `null` when it isn't running, or is starting and hasn't written it.
    pid: Option<u32>,
    /// When it wrote its pid file, as RFC 3339 in UTC.
    since: Option<String>,
    profile: &'a str,
    /// As the profile in `skate.toml` writes it now.
    address: &'a str,
    pid_file: String,
    /// What the server last counted, every five seconds: `null` when it
    /// isn't running, or hasn't counted yet. Added in 0.3.
    counts: Option<&'a crate::status::Counts>,
}

/// An instant as RFC 3339 in UTC, to the second.
#[cfg(unix)]
fn timestamp(time: std::time::SystemTime) -> Option<String> {
    let instant = jiff::Timestamp::try_from(time).ok()?;
    let second = instant
        .round(
            jiff::TimestampRound::new()
                .smallest(jiff::Unit::Second)
                .mode(jiff::RoundMode::Trunc),
        )
        .ok()?;
    Some(second.to_string())
}

/// Sends the server SIGTERM and waits for it to finish its running
/// requests and stop: up to its `shutdown_timeout`, and a margin.
#[cfg(unix)]
fn stop(path: &Path, profile: &skate_config::Profile, project: &Path, output: &Output) -> ExitCode {
    use skate_daemon::{Probe, probe, terminate};
    let say = |message: &str| {
        if !output.quiet {
            eprintln!("{message}");
        }
    };
    let probed = match probe(path) {
        Ok(probed) => probed,
        Err(error) => {
            return failed(&format!(
                "couldn't read the pid file {}: {error}",
                path.display()
            ));
        }
    };
    // Stopping a server that isn't running succeeds, as `stop` does for
    // an LSB init script: what was asked for is true.
    let pid = match probed {
        Probe::Missing => {
            say(&format!(
                "not running: there's no pid file {}, so there's nothing to stop",
                path.display()
            ));
            return ExitCode::from(exit::SUCCESS);
        }
        Probe::Stale(pid) => {
            let which = pid.map_or_else(|| "a server".to_string(), |pid| format!("process {pid}"));
            say(&format!(
                "not running: the pid file {} was left by {which}, which has stopped",
                path.display()
            ));
            return ExitCode::from(exit::SUCCESS);
        }
        Probe::Running { pid: None, .. } => {
            return failed(&format!(
                "the server holding {} is still starting and hasn't written its process id: run `{}` again in a moment",
                path.display(),
                command("stop", &profile.name, project)
            ));
        }
        Probe::Running { pid: Some(pid), .. } => pid,
    };
    match terminate(pid) {
        Ok(true) => {}
        Ok(false) => {
            say(&format!("not running: process {pid} had already stopped"));
            return ExitCode::from(exit::SUCCESS);
        }
        Err(error) => {
            return failed(&format!(
                "couldn't send SIGTERM to process {pid}: {error}. Run `{}` as the user the server runs as",
                command("stop", &profile.name, project)
            ));
        }
    }
    let timeout = profile.server.shutdown_timeout;
    let patience = timeout + MARGIN;
    let started = Instant::now();
    loop {
        // Gone once nothing holds the file, or another server does.
        let gone = match probe(path) {
            Ok(Probe::Running { pid: Some(now), .. }) => now != pid,
            Ok(Probe::Running { pid: None, .. }) => false,
            Ok(Probe::Missing | Probe::Stale(_)) => true,
            Err(_) => false,
        };
        if gone {
            say(&format!("stopped process {pid}"));
            return ExitCode::from(exit::SUCCESS);
        }
        if started.elapsed() >= patience {
            return failed(&format!(
                "process {pid} is still running {} after SIGTERM, and its `shutdown_timeout` gives requests only {} to finish. Its log says what it's doing. To stop it at once, and end the requests it's running, use `kill -KILL {pid}`",
                skate_config::show_duration(patience),
                skate_config::show_duration(timeout)
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
