//! The `skate serve` program: runs a project as a web server, in the
//! foreground or in the background, and stops a running one or says
//! whether it's running.

mod control;
#[cfg(unix)]
use skate_daemon as daemon;
mod problem;
mod reload;
#[cfg(unix)]
mod rotate;
#[cfg(unix)]
mod status;
mod watch;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use clap::{Parser, Subcommand};
use skate_cli::{CommonArgs, Output, exit};
use skate_config::{DaemonNeed, Profile};
use skate_diagnostics::{Diagnostic, Files};
use skate_log::{Entry, Level, Log};
use skate_program::{LoadError, Loaded};
use skate_runtime::{
    Current, Event, EventKind, EventReply, Handler, Hold, Listening, Outcome, Reply, Request,
    Response, ServeError, Settings, Task,
};
use skate_semantics::Project;
use skate_vm::Limits;

use problem::Problem;
use rotate::Clock as _;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Run a project as a web server
///
/// Loads every file the entrypoint reaches, computes the top-level
/// values, and serves HTTP on the profile's address in `skate.toml` (by
/// default 127.0.0.1:8080). The profile is `production` unless
/// `--profile` names another. The server doesn't start when the project
/// has errors, or when its top-level constants would take more memory
/// across the workers than the profile's `[limits] shared` allows.
///
/// By default the server runs in the foreground and logs to standard
/// error, as a supervisor such as systemd expects. With `-d` it runs in
/// the background: `skate serve -d` returns once the server is serving,
/// or fails and says why the server couldn't start. `-d` needs `pidFile`
/// and `logFile` under the profile's `[daemon]` in `skate.toml`. If the
/// profile names a `pidFile`, a server in the foreground writes it too.
///
/// SIGHUP reloads the server. It reads `skate.toml` again, compiles the
/// project, and computes the top-level constants. Then the new version
/// serves new requests, and running requests finish on the old version.
/// If the reload fails, the old version keeps serving, and the log says
/// why. The same happens if the reload changes a setting the server
/// reads only as it starts: any under `server`, `websockets`,
/// `eventStreams`, `subscriptions`, or `commands`; `limits.time`,
/// `limits.body`, `limits.bodies`, or `limits.minimumUploadPerSecond`;
/// `timers.maximum`; `workingDirectory`; or the `[daemon]` files.
///
/// Under the `development` profile the server watches `skate.toml`, the
/// project's `.sk8` files, and the files `embedFile`, `embedFiles`, and
/// `addMessages` read. When one changes, the server reloads in the same way. While the latest build
/// fails, every request gets a page that shows why. Under `production`
/// the server never watches files.
///
/// SIGTERM or Ctrl-C stops the server, and running requests have up to
/// the profile's `shutdown_timeout` to finish. SIGUSR1 opens `logFile`
/// again, after another program's log rotation has moved it. With
/// `rotateLog` under `[daemon]`, a server started with `-d` rotates
/// `logFile` itself.
///
/// `stop`, `status`, and `reload` find the server through the profile's
/// `pidFile`, so give them the same `--profile` and project as the
/// server was started with. `reload` checks the project first, as the
/// server would, and sends SIGHUP only when it finds nothing wrong.
/// `status` exits with 0 when the server is running, 3 when it isn't (as
/// LSB init scripts do), and 1 when it can't tell. `reload` also exits
/// with 3 when there's no server to reload. Write the project as a path
/// (`./guestbook`, `./stop`). A bare word is read as one of these
/// commands, and any other is refused: Skate keeps it for naming an app
/// later.
#[derive(Parser)]
#[command(
    name = "skate serve",
    bin_name = "skate serve",
    version,
    disable_help_flag = true,
    disable_help_subcommand = true
)]
struct Args {
    #[command(subcommand)]
    control: Option<Control>,

    /// The project's `skate.toml` (or its directory), or a `.sk8r` that
    /// `skate build` wrote, which runs without the source and uses the
    /// `skate.toml` built into it [default: skate.toml]
    project: Option<PathBuf>,

    /// The profile to run under: its settings in `skate.toml`, and for
    /// `development`, detailed error pages
    #[arg(
        long,
        value_name = "NAME",
        default_value = skate_config::DEFAULT_PROFILE,
        global = true
    )]
    profile: String,

    /// Run in the background, returning once the server is serving. Needs
    /// `pidFile` and `logFile` under the profile's `[daemon]`
    #[arg(short = 'd', long)]
    daemonize: bool,

    /// Replaced by `--profile development`; refused with that fix.
    #[arg(long, hide = true)]
    dev: bool,

    #[command(flatten)]
    common: CommonArgs,
}

/// The commands for a running server, found through its pid file.
#[derive(Subcommand, Clone)]
enum Control {
    /// Stop the server: SIGTERM, then wait while its running requests
    /// finish
    Stop(Target),
    /// Say whether the server is running: exits with 0 if it is, 3 if it
    /// isn't, 1 if it can't tell
    Status(Target),
    /// Reload the server's code and settings: checks the project as the
    /// server would, then sends the server SIGHUP; exits with 3 if it
    /// isn't running
    Reload(Target),
}

impl Control {
    fn name(&self) -> &'static str {
        match self {
            Control::Stop(_) => "stop",
            Control::Status(_) => "status",
            Control::Reload(_) => "reload",
        }
    }

    /// What the command does to the server, for a sentence.
    fn verb(&self) -> &'static str {
        match self {
            Control::Stop(_) => "stop",
            Control::Status(_) => "ask about",
            Control::Reload(_) => "reload",
        }
    }

    fn target(&self) -> &Target {
        match self {
            Control::Stop(target) | Control::Status(target) | Control::Reload(target) => target,
        }
    }
}

#[derive(clap::Args, Clone)]
struct Target {
    /// The project the server was started from, as `skate serve` was
    /// given it [default: skate.toml]
    project: Option<PathBuf>,

    /// Print help
    #[arg(short = 'h', long, action = clap::ArgAction::HelpLong)]
    help: Option<bool>,
}

/// Where the program and its settings come from.
enum Source {
    /// A `.sk8r`, read: it carries the `skate.toml` it was built with.
    Built(Box<skate_program::Compiled>),
    /// A project's source, with its `skate.toml` here.
    Project(PathBuf),
}

/// The settings a run uses, and where they came from.
struct Found {
    read: skate_config::Read,
    /// Where the settings are, for messages and the startup line.
    shown: String,
    /// Where relative paths start from when the profile doesn't say.
    directory: PathBuf,
    source: Source,
    /// Why a `skate.toml` beside a `.sk8r` isn't read, when it says
    /// something else: written once the profile's log is open.
    ignored: Option<String>,
    /// A short name for the project, for the files a fix suggests: the
    /// folder holding `skate.toml`, or the `.sk8r`'s own name.
    name: String,
}

/// The last part of `path`, made absolute first, or `app` for one with
/// none: a name for the files a fix suggests.
fn short_name(path: &Path, stem: bool) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let part = if stem {
        path.file_stem()
    } else {
        path.file_name()
    };
    part.map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "app".to_string())
}

impl Found {
    fn name(&self) -> String {
        self.name.clone()
    }

    /// The profile named `name`, or why there's none, listing the ones
    /// there are.
    fn profile(&self, name: &str) -> Result<Profile, String> {
        let config = &self.read.config;
        config.profile(name).cloned().ok_or_else(|| {
            let names = config
                .profile_names()
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{} has no profile `{name}`; its profiles are {names}. Declare one as `[profiles.{name}.server]` and any other settings it needs, or use one of those",
                self.shown
            )
        })
    }

    /// Where the profile keeps a `[daemon]` file written as `written`.
    fn daemon_file(&self, profile: &Profile, written: &str) -> PathBuf {
        profile.daemon_file(written, &self.directory)
    }
}

/// The settings of the project or `.sk8r` named on the command line. A
/// `.sk8r` uses only the `skate.toml` built into it; one beside it that
/// says something else is ignored, with a warning saying so.
fn find(project: &Path) -> Result<Found, String> {
    if project.extension().is_some_and(|e| e == "sk8r") {
        let bytes = std::fs::read(project)
            .map_err(|error| format!("couldn't read {}: {error}", project.display()))?;
        let compiled =
            skate_program::Compiled::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
                .map_err(|error| format!("{}: {error}", project.display()))?;
        let Some(config) = compiled.config.clone() else {
            return Err(format!(
                "{} carries no `skate.toml`: build it again with `skate build`",
                project.display()
            ));
        };
        let folder = match project.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let beside = folder.join(skate_config::FILE_NAME);
        let ignored = std::fs::read_to_string(&beside)
            .is_ok_and(|text| text != config.text)
            .then(|| {
                format!(
                    "ignoring {}: {} runs under the `skate.toml` it was built with, and this one is different. To use this one, build the program again with it",
                    beside.display(),
                    project.display()
                )
            });
        Ok(Found {
            read: skate_config::read_text(&config.text),
            shown: format!("the `skate.toml` built into {}", project.display()),
            directory: folder,
            source: Source::Built(Box::new(compiled)),
            ignored,
            name: short_name(project, true),
        })
    } else {
        let path = if project.is_dir() {
            project.join(skate_config::FILE_NAME)
        } else {
            project.to_path_buf()
        };
        let read = skate_config::read(&path)?;
        let directory = match path.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
            _ => PathBuf::from("."),
        };
        Ok(Found {
            read,
            shown: path.display().to_string(),
            name: short_name(&directory, false),
            directory,
            source: Source::Project(path),
            ignored: None,
        })
    }
}

/// `skate serve` as a command to type, with this subcommand or flag
/// (`stop`, `-d`), the profile and the project, each when it isn't the
/// default: for a message that tells someone what to run.
fn command(what: &str, profile: &str, project: &Path) -> String {
    let mut text = String::from("skate serve");
    if !what.is_empty() {
        text.push(' ');
        text.push_str(what);
    }
    if profile != skate_config::DEFAULT_PROFILE {
        text.push_str(&format!(" --profile {profile}"));
    }
    if project != Path::new(skate_config::FILE_NAME) {
        text.push_str(&format!(" {}", project.display()));
    }
    text
}

/// The time limit on computing the top-level constants, at startup and on
/// each reload. It's fixed, not the profile's `[limits] time`, which is
/// for a request: a program that takes longer to load would make every
/// start of the server that slow.
const LOADING_TIME: Duration = Duration::from_secs(60);

/// The lowest memory limit for computing the top-level constants.
const LOADING_MEMORY: u64 = 512 << 20;

/// The limits on computing the top-level constants under `profile`, at
/// startup and on each reload. The values are kept under `[limits]
/// shared`, one copy per worker, so one copy may take at most `shared`.
/// The load's memory limit is therefore `shared`, and raising it lets a
/// larger program load. The limit is never less than [`LOADING_MEMORY`],
/// because a load also makes values that it doesn't keep. A smaller
/// `shared` is checked once the values are made (E0720).
fn loading_limits(profile: &Profile) -> Limits {
    Limits {
        time: Some(LOADING_TIME),
        memory: usize::try_from(profile.limits.shared.max(LOADING_MEMORY)).ok(),
        ..Limits::default()
    }
}

/// For a load stopped by its memory limit, what raises it.
fn loading_help(trap: &skate_vm::Trap, profile: &Profile) -> Option<String> {
    (trap.kind == skate_vm::TrapKind::MemoryLimit).then(|| {
        format!(
            "help: the memory limit for computing the top-level constants is `[limits] shared` ({}), or {} if that's more. Keep less in the values, or raise `shared` under `[profiles.{}.limits]` in `skate.toml`",
            skate_config::show_size(profile.limits.shared),
            skate_config::show_size(LOADING_MEMORY),
            profile.name
        )
    })
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    if args.dev {
        Log::stderr(Level::Error).line(
            Level::Error,
            "not starting: `--dev` is now `--profile development`: run `skate serve --profile development`",
        );
        return ExitCode::from(exit::FAILURE);
    }
    match &args.control {
        Some(control) => {
            let name = control.name();
            if let Some(project) = &args.project {
                // Shown as a path, since a bare word is refused there too.
                let shown = if skate_cli::is_written_as_path(project) {
                    project.display().to_string()
                } else {
                    format!("./{}", project.display())
                };
                eprintln!(
                    "error: the project goes after the command: `skate serve {name} {shown}`"
                );
                return ExitCode::from(exit::USAGE);
            }
            if args.daemonize {
                eprintln!(
                    "error: `-d` starts a server in the background, and `skate serve {name}` doesn't take it: run `skate serve {name}`"
                );
                return ExitCode::from(exit::USAGE);
            }
            control::run(control, &args.profile, &output)
        }
        None => {
            if let Some(message) = args
                .project
                .as_deref()
                .and_then(|project| skate_cli::refuse_bare_word("skate serve", project))
            {
                eprintln!("error: {message}");
                return ExitCode::from(exit::USAGE);
            }
            let project = args
                .project
                .clone()
                .unwrap_or_else(|| PathBuf::from(skate_config::FILE_NAME));
            serve(&args, &project, &output)
        }
    }
}

/// Where a server that can't start says why: the terminal it was started
/// in, or for one in the background, its log file and, through the pipe,
/// the terminal the process that started it is waiting in.
struct Startup {
    output: Output,
    log: Arc<Log>,
    #[cfg(unix)]
    background: Option<daemon::Starting>,
}

/// Diagnostics to show, and the files they point into.
type Report<'a> = Option<(&'a [Diagnostic], &'a Files)>;

impl Startup {
    /// Says why the server isn't starting: `report`'s diagnostics, then
    /// `message` (and `detail`) as an error in the log.
    fn refuse(&mut self, report: Report<'_>, message: &str, detail: &[String]) -> ExitCode {
        let entry = Entry::new(Level::Error, message).detail(detail);
        #[cfg(unix)]
        if let Some(starting) = self.background.take() {
            // The log file gets it without colour, and the terminal as
            // the foreground would have shown it.
            if let Some((diagnostics, files)) = report {
                let plain = Output {
                    color: false,
                    ..self.output
                };
                let (stdout, stderr) = skate_cli::rendered(diagnostics, files, &plain);
                print!("{stdout}");
                eprint!("{stderr}");
            }
            self.log.write(&entry);
            let (stdout, mut stderr) = report
                .map(|(diagnostics, files)| skate_cli::rendered(diagnostics, files, &self.output))
                .unwrap_or_default();
            stderr.push_str(&skate_log::format(jiff::Timestamp::now(), &entry));
            starting.refused(&stdout, &stderr);
            return ExitCode::from(exit::FAILURE);
        }
        if let Some((diagnostics, files)) = report {
            skate_cli::report(diagnostics, files, &self.output);
        }
        self.log.write(&entry);
        ExitCode::from(exit::FAILURE)
    }

    /// [`refuse`](Startup::refuse) with a message alone.
    fn say(&mut self, message: &str) -> ExitCode {
        self.refuse(None, message, &[])
    }

    /// [`refuse`](Startup::refuse) for a program that couldn't be loaded.
    fn load_failed(&mut self, error: LoadError, profile: &Profile) -> ExitCode {
        match error {
            LoadError::Diagnostics { diagnostics, files } => self.refuse(
                Some((&diagnostics, &files)),
                "not starting: the project has errors",
                &[],
            ),
            LoadError::Refused { diagnostics, files } => self.refuse(
                Some((&diagnostics, &files)),
                "not starting: computing the top-level constants stopped",
                &[],
            ),
            LoadError::Trap(trap) => {
                let (first, mut detail) = problem::lines(&trap);
                detail.extend(loading_help(&trap, profile));
                self.refuse(
                    None,
                    &format!("not starting: computing the top-level constants stopped: {first}"),
                    &detail,
                )
            }
            error => self.say(&format!(
                "not starting: the project couldn't be loaded: {error}"
            )),
        }
    }
}

/// `skate serve`, in the foreground or, with `-d`, the background.
fn serve(args: &Args, project: &Path, output: &Output) -> ExitCode {
    // Until the profile is read, what can go wrong is an error: written
    // at any minimum level a profile could have.
    let mut startup = Startup {
        output: *output,
        log: Arc::new(Log::stderr(Level::Error)),
        #[cfg(unix)]
        background: None,
    };
    let found = match find(project) {
        Ok(found) => found,
        Err(message) => return startup.say(&format!("not starting: {message}")),
    };
    let read = &found.read;
    if !read.diagnostics.is_empty() {
        return startup.refuse(
            Some((&read.diagnostics, &read.files)),
            &format!("not starting: {} has errors", found.shown),
            &[],
        );
    }
    let profile = match found.profile(&args.profile) {
        Ok(profile) => profile,
        Err(message) => return startup.say(&format!("not starting: {message}")),
    };
    let log = Arc::new(Log::stderr(profile.log.minimum_level));
    startup.log = Arc::clone(&log);
    let directory = match profile.usable_working_directory(&found.directory) {
        Ok(directory) => directory,
        Err(message) => {
            if let Some(ignored) = &found.ignored {
                log.line(Level::Warning, ignored);
            }
            return startup.say(&format!("not starting: {message}"));
        }
    };
    // Says which settings and which folder the server uses, before an
    // error in the code can stop it. A server in the background says it
    // again in its own log.
    let announce = || {
        if let Some(ignored) = &found.ignored {
            log.line(Level::Warning, ignored);
        }
        log.line(
            Level::Info,
            &format!(
                "settings from {}, profile `{}`; working directory {}",
                found.shown,
                profile.name,
                directory.display()
            ),
        );
    };
    if args.daemonize {
        if !cfg!(unix) {
            return startup.say(
                "not starting: `-d` runs the server in the background, which works on Linux, macOS, and other Unix systems only. Run it in the foreground, under a service manager",
            );
        }
        if let Some(refusal) =
            profile.daemon_refusal(DaemonNeed::Background, &found.name(), &found.directory)
        {
            return startup.refuse(
                Some((&[refusal], &read.files)),
                "not starting: the profile names no files for a server in the background",
                &[],
            );
        }
    }
    // Settings no request could be served under: no host names (E0779),
    // or a body the other limits can't hold (E0780). A library has
    // nothing to serve, which is said once it's compiled.
    let refusals = profile.check_serving();
    if !refusals.is_empty() && read.config.package.is_none() {
        return startup.refuse(
            Some((&refusals, &read.files)),
            &format!(
                "not starting: profile `{}` can't be served with these settings",
                profile.name
            ),
            &[],
        );
    }
    announce();
    if !args.daemonize && profile.daemon.rotation.is_some() {
        log.line(Level::Info, FOREGROUND_ROTATION);
    }
    // Each connection is an open file. If the limit on open files is too
    // low, the server refuses to start and names the fix; otherwise a
    // connection would fail later, inside `accept` (decisions:
    // *WebSockets and pub/sub*, 14). A server in the background inherits
    // the limit raised here.
    let files =
        skate_runtime::open_files(&profile.server, &profile.websockets, &profile.event_streams);
    let (before, limit) = files.raise();
    if let Some(refusal) = files.refusal(limit, &profile.name) {
        return startup.refuse(
            Some((&[refusal], &read.files)),
            "not starting: the process may open too few files for the connections the profile allows",
            &[],
        );
    }
    if limit > before {
        log.line(
            Level::Info,
            &format!(
                "raised the limit on open files from {before} to {limit}: the server needs up to {}",
                files.need()
            ),
        );
    }
    // Each program it may run is found now, on the `PATH` it was started
    // with, and never looked up again: a reload keeps them.
    let commands = match skate_std::Commands::resolve(&read.config, &profile) {
        Ok((commands, found)) => {
            for line in &found {
                log.line(Level::Info, line);
            }
            commands
        }
        Err(reason) => return startup.refuse(None, &format!("not starting: {reason}"), &[]),
    };
    skate_std::set_commands(commands, false);
    let grants = Grants::of(&read.config, &profile, &directory, 1);
    grants.apply_to_process();
    // Read as the server starts, as the workers are.
    skate_std::timers::set_maximum(profile.timers.maximum, false);
    skate_std::sql::set_pooled(profile.server.workers.maximum());
    skate_std::websocket::set_settings(profile.websockets, false);
    skate_std::event_stream::set_settings(profile.event_streams, false);
    skate_std::channel::set_limits(
        skate_std::channel::Limits::of(&profile.subscriptions),
        false,
    );
    // Worked out here, where relative paths start from where the server
    // was started, as a reload's own reading of `skate.toml` does.
    let fixed = reload::fixed(&profile, &found.directory);

    // The pid file, held from here to the end, so a second server with
    // the same file stops before compiling anything.
    #[cfg(unix)]
    let mut pid_lock = match &profile.daemon.pid_file {
        Some(written) => {
            let path = found.daemon_file(&profile, written);
            match daemon::PidLock::lock(&path) {
                Ok(lock) => {
                    if let Some(pid) = lock.stale {
                        log.line(
                            Level::Info,
                            &format!(
                                "replacing the pid file {}, left by process {pid}, which isn't running",
                                path.display()
                            ),
                        );
                    }
                    Some(lock)
                }
                Err(daemon::LockError::Held(pid)) => {
                    let which = match pid {
                        Some(pid) => format!("process {pid}"),
                        None => "a server that's still starting".to_string(),
                    };
                    return startup.say(&format!(
                        "not starting: {which} is already running with this profile's pid file, {}. Stop it with `{}`, or give this profile a `pidFile` of its own",
                        path.display(),
                        command("stop", &profile.name, project)
                    ));
                }
                Err(daemon::LockError::Io(error)) => {
                    return startup.say(&format!(
                        "not starting: {}",
                        file_problem("pid file", "pidFile", &path, &error, &profile.name)
                    ));
                }
            }
        }
        None => None,
    };
    #[cfg(unix)]
    if !args.daemonize
        && let Some(lock) = &mut pid_lock
        && let Err(error) = lock.write_pid(&fixed)
    {
        return startup.say(&format!(
            "not starting: couldn't write the pid file: {error}"
        ));
    }
    // The server's counts, beside the pid file, for `skate serve status`.
    #[cfg(unix)]
    let counts = profile
        .daemon
        .pid_file
        .as_ref()
        .map(|written| status::path(&found.daemon_file(&profile, written)));
    #[cfg(not(unix))]
    let counts: Option<PathBuf> = None;
    // A server in the background writes to its log file from the start,
    // so a log file it can't open stops it here, in the terminal.
    #[cfg(unix)]
    let log_file = match (args.daemonize, &profile.daemon.log_file) {
        (true, Some(written)) => {
            let path = found.daemon_file(&profile, written);
            // A log an earlier run left with entries from before this
            // period is rotated first, so it holds only its own.
            if let Some(rotation) = profile.daemon.rotation
                && let Err(error) =
                    rotate::rotate_stale(&path, rotation.every, rotate::SystemClock.now())
            {
                log.line(
                    Level::Warning,
                    &format!(
                        "couldn't rotate the log file {}, left by an earlier run, as the server starts: {error}. The server adds to that file, and rotates it when the next rotation is due",
                        path.display()
                    ),
                );
            }
            match daemon::open_log(&path) {
                Ok(file) => Some((file, path)),
                Err(error) => {
                    return startup.say(&format!(
                        "not starting: {}",
                        file_problem("log file", "logFile", &path, &error, &profile.name)
                    ));
                }
            }
        }
        _ => None,
    };

    let built = matches!(found.source, Source::Built(_));
    // Under the development profile, what the files hold as they're
    // compiled, read first: a save while they compile is a change.
    let mut watching = None;
    let (compiled, program) = match found.source {
        Source::Built(compiled) => {
            if profile.is_development() {
                log.line(
                    Level::Info,
                    &format!(
                        "not watching for changes: {} is a built program, with no source to watch. To reload on each change, serve the project's `skate.toml` instead",
                        project.display()
                    ),
                );
            }
            (*compiled, None)
        }
        Source::Project(path) => match Project::from_config(&path) {
            Ok(project) => {
                if profile.is_development() {
                    watching = watch::Start::before_build(&path);
                }
                match skate_program::compile_to_run(&project) {
                    Ok((compiled, program)) => (compiled, Some(program)),
                    Err(error) => return startup.load_failed(error, &profile),
                }
            }
            Err(message) => return startup.say(&message),
        },
    };
    let watching = watching.map(|start| start.built(watch::embedded(program.as_ref(), &compiled)));
    let natives = skate_std::natives();
    if let Err(error) = skate_program::validate(&compiled.code, &natives) {
        return startup.load_failed(error, &profile);
    }
    let app = match &compiled.app {
        Ok(app) => *app,
        // A library has no `app`, and adding one isn't the fix.
        Err(_) if read.config.package.is_some() => {
            let name = read.config.package.as_ref().map(|p| p.name.as_str());
            return startup.say(&format!(
                "not starting: this project is a library, `{0}`, so there's no `app` to serve. Run its tests with `skate test`; a web app uses it after `skate package add {0} <git url>`",
                name.unwrap_or_default()
            ));
        }
        Err(nothing) => {
            return startup.refuse(
                Some((&[nothing.diagnostic()], &read.files)),
                "not starting: there's nothing to serve",
                &[],
            );
        }
    };
    let listening = match skate_runtime::bind(&profile.server.address) {
        Ok(listening) => listening,
        Err(ServeError::InUse(message)) => {
            return startup.say(&format!(
                "not starting: {message}. Another server is listening there: stop it, or give this profile another address in {}, under `[profiles.{}.server]`: `address = '{}'`",
                skate_config::FILE_NAME,
                profile.name,
                suggest_address(&profile.server.address),
            ));
        }
        Err(error) => return startup.say(&format!("not starting: {error}")),
    };

    // In the background: the process that was started waits here for
    // the server to say how starting went, and exits with that.
    #[cfg(unix)]
    let background = match log_file {
        Some((file, path)) => match daemon::fork() {
            Err(problem) => {
                listening.close();
                return startup.say(&format!("not starting in the background: {problem}"));
            }
            Ok(daemon::Side::Parent(waiting)) => {
                if let Some(lock) = pid_lock {
                    lock.disown();
                }
                return waited(waiting.wait(), &log, &path);
            }
            Ok(daemon::Side::Child(starting)) => {
                let detached = starting.detach(file, &directory);
                startup.background = Some(starting);
                if let Err(problem) = detached {
                    listening.close();
                    return startup.say(&format!("not starting: {problem}"));
                }
                if let Some(lock) = &mut pid_lock
                    && let Err(error) = lock.write_pid(&fixed)
                {
                    listening.close();
                    return startup.say(&format!(
                        "not starting: couldn't write the pid file: {error}"
                    ));
                }
                announce();
                Some(Background {
                    log_file: path,
                    restart: format!(
                        "`{}`, then `{}`",
                        command("stop", &profile.name, project),
                        command("-d", &profile.name, project)
                    ),
                })
            }
        },
        None => None,
    };
    #[cfg(not(unix))]
    let background: Option<Background> = None;

    let started = reload::Started {
        // Absolute, made before a server in the background changed
        // directory: a reload reads it again from wherever it runs.
        project: std::path::absolute(project).unwrap_or_else(|_| project.to_path_buf()),
        fixed,
        restart: background.as_ref().map(|b| b.restart.clone()),
        code: compiled.version(),
        replaced: Arc::new(AtomicBool::new(false)),
        failing: watching
            .as_ref()
            .map(|_| Arc::new(reload::Failing::default())),
    };
    let served = run(
        &mut startup,
        listening,
        Code {
            compiled,
            program,
            natives,
            app,
        },
        profile,
        directory,
        if built { Some(project) } else { None },
        &read.files,
        background,
        grants,
        started,
        counts,
        watching,
    );
    // A program a request still waits for, past `shutdown_timeout`,
    // doesn't outlive the server.
    skate_std::command::stop_all();
    // The pid file goes before the last line, so a script waiting for
    // the line finds it gone.
    #[cfg(unix)]
    drop(pid_lock);
    if served == ExitCode::from(exit::SUCCESS) {
        log.line(Level::Info, "stopped");
    }
    served
}

/// What the process that started a server in the background says once
/// the server has said how starting went.
#[cfg(unix)]
fn waited(outcome: daemon::Outcome, log: &Log, log_file: &Path) -> ExitCode {
    match outcome {
        daemon::Outcome::Ready { pid, address } => {
            log.line(
                Level::Info,
                &format!(
                    "started in the background as process {pid}, listening on {address}; its log is {}",
                    log_file.display()
                ),
            );
            ExitCode::from(exit::SUCCESS)
        }
        daemon::Outcome::Refused { stdout, stderr } => {
            print!("{stdout}");
            eprint!("{stderr}");
            ExitCode::from(exit::FAILURE)
        }
        daemon::Outcome::Gone => {
            log.line(
                Level::Error,
                &format!(
                    "not starting: the server stopped before it was serving, and didn't say why. Its log may say more: {}",
                    log_file.display()
                ),
            );
            ExitCode::from(exit::FAILURE)
        }
    }
}

/// Why a `[daemon]` file couldn't be opened, and what to do about it.
#[cfg(unix)]
fn file_problem(
    what: &str,
    key: &str,
    path: &Path,
    error: &std::io::Error,
    profile: &str,
) -> String {
    let folder = path
        .parent()
        .map_or_else(|| ".".to_string(), |folder| folder.display().to_string());
    let fix = match error.kind() {
        std::io::ErrorKind::NotFound => format!("create the folder {folder}"),
        std::io::ErrorKind::PermissionDenied => {
            format!("let the user the server runs as write to {folder}")
        }
        _ => "check the path".to_string(),
    };
    format!(
        "couldn't open the {what} {}: {error}. To fix it, {fix}, or change `{key}` under `[profiles.{profile}.daemon]` in {}",
        path.display(),
        skate_config::FILE_NAME
    )
}

/// Computes the top-level constants and starts the application, then serves
/// on `listening` until a signal stops the server. In the background,
/// this runs in the server process, which says through `startup` once
/// it's serving.
#[allow(clippy::too_many_arguments)]
fn run(
    startup: &mut Startup,
    listening: Listening,
    code: Code,
    profile: Profile,
    directory: PathBuf,
    built: Option<&Path>,
    files: &Files,
    background: Option<Background>,
    grants: Grants,
    started: reload::Started,
    counts: Option<PathBuf>,
    watching: Option<watch::Start>,
) -> ExitCode {
    let log = Arc::clone(&startup.log);
    let Code {
        compiled,
        program,
        natives,
        app,
    } = code;
    // The program's timers fall due by the clock from here, each run on
    // the version that set it; the first version's top level and
    // `onStart` may set some.
    let versions = Versions::new();
    let dispatching = Arc::clone(&versions);
    if let Err(error) = skate_std::timers::serve(Box::new(move |due| dispatching.dispatch(due))) {
        listening.close();
        return startup.say(&format!(
            "not starting: couldn't start a thread for the program's timers: {error}"
        ));
    }
    // Its channels' messages likewise, each run on the version that
    // subscribed, once that version's `onStart` has returned.
    let delivering = Arc::clone(&versions);
    if let Err(error) = skate_std::channel::serve::serve(
        Box::new(move |delivery| delivering.deliver(delivery)),
        Arc::clone(&log),
        skate_std::channel::Limits::of(&profile.subscriptions),
    ) {
        listening.close();
        return startup.say(&format!(
            "not starting: couldn't start a thread for the program's channel messages: {error}"
        ));
    }
    let announcements = compiled.code.announcements.clone();
    let loaded = match skate_program::load_compiled(
        compiled,
        program,
        natives,
        loading_limits(&profile),
        &profile.parameters,
        directory.clone(),
    ) {
        Ok(loaded) => loaded,
        Err(error) => {
            listening.close();
            return startup.load_failed(error, &profile);
        }
    };
    // Warns of each language with missing messages, where a page shows
    // the default language's text.
    for lines in &announcements {
        if let Some((headline, detail)) = lines.split_first() {
            log.write(&Entry::new(Level::Warning, headline).detail(detail));
        }
    }
    // Checks what the workers will keep between requests, once, before
    // a request can run out of room for it.
    match loaded.check_shared(&profile) {
        Ok(shared) => {
            log.line(Level::Info, &shared.summary(profile.limits.shared));
            let workers = profile.server.workers.maximum();
            skate_std::shared::set_budget(1, loaded.shared_budget(&profile, workers));
            log.line(
                Level::Info,
                &skate_runtime::websocket::summary(&profile.websockets),
            );
            log.line(
                Level::Info,
                &skate_runtime::event_stream::summary(&profile.event_streams, &profile.websockets),
            );
        }
        Err(refusal) => {
            let mut refusal = *refusal;
            if let Some(file) = built {
                refusal = refusal.help(format!(
                    "the `skate.toml` these settings come from is built into {}: change the project's `skate.toml`, then build the program again with `skate build`",
                    file.display()
                ));
            }
            listening.close();
            return startup.refuse(
                Some((&[refusal], files)),
                "not starting: the top-level constants would take more memory than `[limits] shared` allows",
                &[],
            );
        }
    }
    // Before the first request, and before a server in the background
    // says it's ready, so a failure stops it in the terminal.
    if let Err(trap) = start(&loaded, app, &profile, &log) {
        listening.close();
        // A check that refused the program there is said as one at the
        // top level is: `onStart` is part of the start.
        return match loaded.describe_stop(trap) {
            LoadError::Refused { diagnostics, files } => startup.refuse(
                Some((&diagnostics, &files)),
                "not starting: the application's `onStart` refused the program",
                &[],
            ),
            LoadError::Trap(trap) => {
                let (first, detail) = problem::lines(&trap);
                startup.refuse(None, &format!("not starting: {first}"), &detail)
            }
            error => startup.say(&format!("not starting: {error}")),
        };
    }
    let mut handler = Program::new(
        loaded,
        app,
        &profile,
        Arc::clone(&log),
        1,
        grants,
        Arc::clone(&started.replaced),
    );
    handler.failing = started.failing.clone();
    let code = started.code.clone();
    let current = Current::new(Box::new(handler));
    versions.serve_on(&current);
    versions.serving(1, &current.handler());
    // `onStart` returned `ok`: what it registered goes live.
    skate_std::timers::go_live(1);
    skate_std::channel::serve::serving(1);
    skate_std::channel::serve::go_live(1);
    // A server in the background rotates its log, if the profile says
    // to, or once a reload does.
    let rotator = background.as_ref().and_then(|background| {
        rotate::Rotator::start(
            background.log_file.clone(),
            profile.daemon.rotation,
            Arc::clone(&log),
            Box::new(rotate::SystemClock),
            daemon::reopen_log,
        )
        .map_err(|error| {
            log.line(
                Level::Error,
                &format!("not rotating the log: couldn't start a thread for it: {error}. Restart the server to try again"),
            );
        })
        .ok()
    });
    let reloader = reload::Reloader::new(
        Arc::clone(&current),
        Arc::clone(&log),
        profile.clone(),
        directory,
        started,
        rotator,
        versions,
    );
    // On the server's own process, a server in the background's
    // included: no thread survives the fork.
    if let Some(start) = watching {
        watch::start(start, Arc::clone(&reloader), Arc::clone(&log));
    }
    let workers = match profile.server.workers {
        skate_config::Workers::Fixed(count) => format!("{count} workers"),
        skate_config::Workers::Range { minimum, maximum } => {
            format!("{minimum} to {maximum} workers")
        }
    };
    let mode = profile.name.clone();
    let development = profile.is_development();
    let settings = Settings {
        server: profile.server,
        // How long to wait for a worker's answer: a request may raise its
        // own limit up to the maximum, and the I/O threads can't see
        // whether it has.
        time: profile.limits.time.maximum,
        body: profile.limits.body,
        bodies: profile.limits.bodies,
        minimum_upload_per_second: profile.limits.minimum_upload_per_second,
        websockets: profile.websockets,
        event_streams: profile.event_streams,
        clock: skate_runtime::Clock::System,
        log: Arc::clone(&log),
    };
    // Taken by the first of `ready` and a failure to start serving.
    #[cfg(unix)]
    let starting = Cell::new(startup.background.take());
    let signals_log = Arc::clone(&log);
    // Counting starts once the server listens, and stops before the pid
    // file goes.
    #[cfg(unix)]
    let counting: Cell<Option<status::Writer>> = Cell::new(None);
    #[cfg(unix)]
    let counted = Arc::clone(&current);
    let served = skate_runtime::serve_on(
        listening,
        settings,
        current,
        move || signals(signals_log, background, reloader),
        |bound| {
            log.line(
                Level::Info,
                &format!("listening on {bound} ({workers}, {mode}; version 1, code {code})"),
            );
            if let skate_runtime::Bound::Tcp(address) = bound
                && development
                && !address.ip().is_loopback()
            {
                log.line(
                Level::Warning,
                &format!("the development profile is listening on {address}, which other machines may reach: error pages show source code and values to anyone who can connect"),
            );
            }
            #[cfg(unix)]
            if let Some(path) = counts {
                match status::Writer::start(path, counted) {
                    Ok(writer) => counting.set(Some(writer)),
                    Err(error) => log.line(
                        Level::Warning,
                        &format!(
                            "not counting for `skate serve status`: couldn't start a thread for it: {error}"
                        ),
                    ),
                }
            }
            #[cfg(unix)]
            if let Some(starting) = starting.take() {
                starting.ready(&bound.to_string());
            }
        },
    );
    #[cfg(unix)]
    drop(counting.take());
    match served {
        Ok(()) => ExitCode::from(exit::SUCCESS),
        Err(error) => {
            #[cfg(unix)]
            {
                startup.background = starting.take();
            }
            startup.say(&format!("not starting: {error}"))
        }
    }
}

/// Said once by a server in the foreground whose profile rotates its log:
/// the same profile may run either way, so it isn't refused.
const FOREGROUND_ROTATION: &str = "not rotating the log: `rotateLog` rotates `logFile`, which only a server started with `-d` writes. In the foreground the log goes to standard error, for the supervisor to keep";

/// What a server in the background does differently with signals.
struct Background {
    /// Opened again on SIGUSR1.
    log_file: PathBuf,
    /// The commands that restart it, for a reload that needs a restart.
    restart: String,
}

/// Installs the server's signal handlers, and completes on SIGTERM or
/// Ctrl-C. Called inside the runtime before the socket listens, so a
/// signal sent as soon as a connection is accepted, or the server says
/// it's serving, finds the handler there rather than the default action.
/// SIGHUP reloads, in the foreground too (a supervisor sends it to
/// reload, as systemd's `ExecReload` does); in the background, SIGUSR1
/// opens the log file again.
fn signals(
    log: Arc<Log>,
    background: Option<Background>,
    reloader: Arc<reload::Reloader>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    use tokio::signal::unix::{Signal, SignalKind, signal};
    let interrupt = signal(SignalKind::interrupt()).ok();
    let terminate = signal(SignalKind::terminate()).ok();
    let user = signal(SignalKind::user_defined1()).ok();
    let hangup = signal(SignalKind::hangup()).ok();
    async fn next(signal: &mut Option<Signal>) -> Option<()> {
        match signal {
            Some(signal) => signal.recv().await,
            None => std::future::pending().await,
        }
    }
    async move {
        let (mut interrupt, mut terminate, mut user, mut hangup) =
            (interrupt, terminate, user, hangup);
        loop {
            tokio::select! {
                Some(()) = next(&mut interrupt) => break,
                Some(()) = next(&mut terminate) => break,
                Some(()) = next(&mut user) => match &background {
                    Some(Background { log_file: path, .. }) => match daemon::reopen_log(path) {
                        Ok(()) => log.line(
                            Level::Info,
                            &format!("opened the log file {} again (SIGUSR1)", path.display()),
                        ),
                        Err(error) => log.line(
                            Level::Error,
                            &format!(
                                "couldn't open the log file {} again (SIGUSR1), so the log still goes to the file that was there: {error}",
                                path.display()
                            ),
                        ),
                    },
                    None => log.line(
                        Level::Warning,
                        "ignoring SIGUSR1: it opens `logFile` again, and this server logs to standard error. Only a server started with `-d` writes to its `logFile`",
                    ),
                },
                Some(()) = next(&mut hangup) => reloader.request(),
                else => std::future::pending::<()>().await,
            }
        }
        log.line(Level::Info, "shutting down");
        // The channels' connections close first, then nothing falls due:
        // what each version had registered is said once, and the
        // messages that were waiting their turn are counted.
        let channels = skate_std::channel::serve::stop();
        let mut dropped: std::collections::BTreeMap<u64, skate_std::timers::Dropped> =
            skate_std::timers::stop().into_iter().collect();
        for (version, subscriptions) in channels.subscriptions {
            dropped.entry(version).or_default().subscriptions = subscriptions;
        }
        for (version, dropped) in dropped {
            if let Some(line) = dropped.line(version) {
                log.line(Level::Info, &line);
            }
        }
        if channels.discarded > 0 {
            log.line(
                Level::Info,
                &format!(
                    "{} channel {} waiting {} dropped",
                    channels.discarded,
                    if channels.discarded == 1 {
                        "message that was"
                    } else {
                        "messages that were"
                    },
                    if channels.discarded == 1 {
                        "was"
                    } else {
                        "were"
                    }
                ),
            );
        }
    }
}

/// The application's `onStart`, once for a version before its first
/// request (decisions: *Application value*): as a run of its own under
/// the request limits, logging to the server's log, its locks and
/// connections given back as it ends. What it fails with is why the
/// version doesn't load.
fn start(
    loaded: &Loaded,
    app: u32,
    profile: &Profile,
    log: &Arc<Log>,
) -> Result<(), skate_vm::Trap> {
    let mut run = loaded.run(request_limits(profile));
    run.vm_mut().set_logging(skate_vm::Logging::To {
        log: Arc::clone(log),
        reference: None,
    });
    run.on_start(app)
}

/// An address to offer in place of one that's taken: the next port on
/// the same host, or, for a Unix socket, another file beside it.
fn suggest_address(taken: &skate_config::Address) -> String {
    match taken {
        skate_config::Address::Tcp(address) => match address.rsplit_once(':') {
            Some((host, port)) => match port.parse::<u16>().ok().and_then(|p| p.checked_add(1)) {
                Some(next) => format!("{host}:{next}"),
                None => format!("{host}:8081"),
            },
            None => "127.0.0.1:8081".to_string(),
        },
        skate_config::Address::Unix(path) => {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("app");
            format!(
                "unix:{}",
                path.with_file_name(format!("{stem}-2.sock")).display()
            )
        }
    }
}

/// What one run starts with under a profile: a request's, and
/// `onStart`'s. `setLimits` may raise it to the profile's maximum
/// ([`Grants`]).
fn request_limits(profile: &Profile) -> Limits {
    Limits {
        time: Some(profile.limits.time.default),
        memory: usize::try_from(profile.limits.memory.default).ok(),
        ..Limits::default()
    }
}

/// Runs requests on the loaded program: the application's `onRequest`
/// on a VM of the request's own.
struct Program {
    loaded: Arc<Loaded>,
    /// The constant holding the application.
    app: u32,
    /// Each request's limits.
    limits: Limits,
    /// Detailed error responses: the built-in `development` profile
    /// only.
    dev: bool,
    /// Whether every request gets an entry, or only those answered with
    /// 500 or above.
    requests: bool,
    log: Arc<Log>,
    /// Which load this is: 1 at startup, and one more for each reload
    /// that serves.
    version: u64,
    /// What the natives may reach under this version's settings.
    grants: Grants,
    /// The peers trusted to say who the client is, under this version's
    /// settings.
    proxies: skate_config::Proxies,
    /// The host names requests may name, under this version's settings
    /// (`[http] hosts`).
    hosts: Vec<String>,
    /// The clients answered 403 before the program sees them, under
    /// this version's settings (`[http] blockedCidrs`).
    blocked: Vec<skate_config::cidr::Cidr>,
    /// Set once a reload has replaced this version: dropping it, after
    /// its last request, then releases what it kept.
    replaced: Arc<AtomicBool>,
    /// While the server watches its files (the development profile):
    /// the latest build's failure, which every request is answered with
    /// in place of the program.
    failing: Option<Arc<reload::Failing>>,
}

/// Whether a forwarding header from an untrusted peer has been logged
/// since the server started: once is enough to say why, and a reload
/// doesn't say it again.
static IGNORED_FORWARDING: AtomicBool = AtomicBool::new(false);

/// Whether the development server has said that `setBody` sandboxes
/// `text/html`: the first time is enough.
static HTML_BODY_WARNED: AtomicBool = AtomicBool::new(false);

/// The warning for a forwarding `header` ignored from `peer`, with the
/// lines under `[profiles.<profile>.http]` that would trust it.
fn ignored_forwarding(
    header: &str,
    peer: skate_runtime::Peer,
    proxies: &skate_config::Proxies,
    profile: &str,
) -> String {
    let (from, entry, client) = match peer {
        skate_runtime::Peer::Ip(address) => (
            address.to_string(),
            address.to_string(),
            format!("the client is {address}"),
        ),
        skate_runtime::Peer::Unix => (
            "the server's Unix socket".to_string(),
            "unix".to_string(),
            "the request has no client address".to_string(),
        ),
    };
    let mut trusted = proxies.texts();
    trusted.push(entry);
    let list = trusted
        .iter()
        .map(|entry| format!("'{entry}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let lines = match proxies.header {
        Some(_) => format!("`trustedProxies = [{list}]`"),
        None => {
            let named = match header {
                "forwarded" => "forwarded",
                _ => "x-forwarded-for",
            };
            format!("`trustedProxies = [{list}]` and `forwardedHeader = '{named}'`")
        }
    };
    format!(
        "ignored `{header}` from {from}, which isn't a trusted proxy, so {client}; if that's your proxy, write {lines} under `[profiles.{profile}.http]` (said once)"
    )
}

thread_local! {
    /// The version whose [`Grants`] this worker thread has taken up.
    static GRANTED: Cell<u64> = const { Cell::new(0) };
}

impl Program {
    fn new(
        loaded: Loaded,
        app: u32,
        profile: &Profile,
        log: Arc<Log>,
        version: u64,
        grants: Grants,
        replaced: Arc<AtomicBool>,
    ) -> Program {
        Program {
            app,
            loaded: Arc::new(loaded),
            limits: request_limits(profile),
            dev: profile.is_development(),
            requests: profile.log.requests,
            log,
            version,
            grants,
            proxies: profile.proxies.clone(),
            hosts: profile.hosts.clone(),
            blocked: profile.blocked_cidrs.clone(),
            replaced,
            failing: None,
        }
    }

    /// Who sent `request`, from its peer and, if that's a trusted proxy,
    /// the header it names the client in. The first forwarding header
    /// ignored since the server started is logged, once, with the
    /// settings that would trust its peer: it's how an operator finds
    /// out why every client is the proxy.
    fn arrival(&self, request: &Request) -> skate_std::http::Arrival {
        let sender =
            skate_runtime::forwarded::sender(request.peer, &request.headers, &self.proxies);
        if let Some(header) = sender.ignored
            && !IGNORED_FORWARDING.swap(true, Ordering::SeqCst)
        {
            let message =
                ignored_forwarding(header, request.peer, &self.proxies, &self.grants.profile);
            self.log
                .write(&Entry::new(Level::Warning, &message).reference(&request.reference));
        }
        skate_std::http::Arrival {
            client: sender.client,
            https: sender.https,
            host: sender.host,
        }
    }

    /// Why `request` isn't for this program, with the status to answer:
    /// 400 when a trusted proxy forwarded something that isn't a host
    /// and a port, 421 for a host `[http] hosts` doesn't list. The host
    /// is `arrival.host`, which a trusted proxy forwarded, or else the
    /// `Host` header, which the I/O threads have already checked.
    fn misdirected(
        &self,
        request: &Request,
        arrival: &skate_std::http::Arrival,
    ) -> Option<(u16, String)> {
        let (named, from) = match &arrival.host {
            Some(forwarded) => (forwarded.as_str(), "the host its proxy forwarded"),
            None => (
                request
                    .headers
                    .iter()
                    .find(|(name, _)| name == "host")
                    .map_or("", |(_, value)| value.as_str()),
                "its `Host`",
            ),
        };
        let host = match skate_hub::host::parse_authority(named) {
            Ok(authority) => authority.host,
            Err(why) => {
                return Some((
                    400,
                    format!("{from}, {named:?}, isn't a host and port: {why}"),
                ));
            }
        };
        if skate_config::match_host(&self.hosts, host) {
            return None;
        }
        Some((
            421,
            format!(
                "{from}, {host:?}, isn't one of the hosts `[http] hosts` lists for profile `{}`",
                self.grants.profile
            ),
        ))
    }

    /// The `blockedCidrs` entry holding the request's client, the one
    /// the program would see as `request.clientAddress`.
    fn blocked_by(&self, arrival: &skate_std::http::Arrival) -> Option<skate_config::cidr::Cidr> {
        let client = arrival.client?;
        self.blocked
            .iter()
            .find(|range| range.contains(client))
            .copied()
    }

    /// The request's entry, written once it's answered: `GET /entries
    /// 200 3ms`. A status of 500 or above is always written, at `error`,
    /// because it has the request id a proxy's log can't have; below
    /// that, only when every request gets one.
    fn answered(&self, request: &Request, status: u16) {
        let level = if status >= 500 {
            Level::Error
        } else if self.requests {
            Level::Info
        } else {
            return;
        };
        let message = format!(
            "{} {status} {}ms",
            request.line(),
            request.arrived.elapsed().as_millis()
        );
        self.log
            .write(&Entry::new(level, &message).reference(&request.reference));
    }
}

/// Why a response's headers can't be sent, or `None` when they can:
/// the first that the server couldn't write, or that it writes itself
/// ([`skate_hub::headers::SERVER_OWNED`]). A WebSocket's 101 carries
/// the `upgrade` and `connection` its handshake needs, which the runtime
/// writes again; only its names and values are checked.
fn refused_header(headers: &[(String, String)], hold: Option<&Hold>) -> Option<String> {
    use skate_hub::headers::{check_name, check_response_header, check_value};
    let websocket = hold.is_some_and(|hold| matches!(hold.kind, skate_runtime::Kind::WebSocket));
    headers.iter().find_map(|(name, value)| {
        let checked = if websocket {
            check_name(name).and_then(|()| check_value(value))
        } else {
            check_response_header(name, value)
        };
        checked.err().map(|fault| fault.describe(name))
    })
}

impl Handler for Program {
    fn handle(&self, mut request: Request, mut reply: Reply) {
        // A host the profile doesn't list: answered before anything of
        // the program, the development error page included, is shown
        // to it.
        let arrival = self.arrival(&request);
        // A client `[http] blockedCidrs` lists: refused before
        // anything else, its host included, is looked at.
        if let Some(range) = self.blocked_by(&arrival) {
            reply.send(Response::text(403, "Forbidden\n"));
            let client = arrival.client.map(|c| c.to_string()).unwrap_or_default();
            let message = format!(
                "{} 403 {}ms: the client, {client}, is in `{range}`, which `[http] blockedCidrs` lists for profile `{}`",
                request.line(),
                request.arrived.elapsed().as_millis(),
                self.grants.profile
            );
            self.log
                .write(&Entry::new(Level::Warning, &message).reference(&request.reference));
            return;
        }
        if let Some((status, reason)) = self.misdirected(&request, &arrival) {
            let body = match status {
                421 => "Misdirected Request\n",
                _ => "Bad Request\n",
            };
            reply.send(Response::text(status, body));
            let message = format!(
                "{} {status} {}ms: {reason}",
                request.line(),
                request.arrived.elapsed().as_millis()
            );
            self.log
                .write(&Entry::new(Level::Warning, &message).reference(&request.reference));
            return;
        }
        // The latest build failed: whatever was asked for, the page
        // saying why, until a save fixes it.
        if let Some(broken) = self.failing.as_ref().and_then(|failing| failing.now()) {
            reply.send(problem::broken(&request, &broken));
            let message = format!(
                "{} 500 {}ms: answered with the error page, since the latest build failed",
                request.line(),
                request.arrived.elapsed().as_millis()
            );
            self.log
                .write(&Entry::new(Level::Error, &message).reference(&request.reference));
            return;
        }
        // Only methods `Method` names reach `onRequest` (RFC 9110: 501 for
        // a method the server doesn't recognise).
        if !skate_std::http::METHODS.contains(&request.method.as_str()) {
            reply.send(Response::text(501, "Not Implemented\n"));
            self.answered(&request, 501);
            return;
        }
        // The thread's first request of this version: the files it may
        // open and where it may connect are this version's from here,
        // so a request running on the old version keeps the old ones.
        if GRANTED.get() != self.version {
            self.grants.apply_here();
            GRANTED.set(self.version);
        }
        let mut run = self.loaded.run(self.limits);
        run.vm_mut().set_logging(skate_vm::Logging::To {
            log: Arc::clone(&self.log),
            reference: Some(request.reference.clone()),
        });
        // The body is the run's, uncopied, and counted under its memory
        // limit as though the run had made it, as a WebSocket message is.
        let before = skate_vm::heap::used();
        let value = skate_std::http::request(
            run.vm(),
            &request.method,
            &request.target,
            &request.headers,
            std::mem::take(&mut request.body),
            arrival,
        );
        run.vm_mut()
            .charge_next_run(skate_vm::heap::used().wrapping_sub(before));
        // `onRequest` is handed an initial response carrying the server's
        // defaults and returns the one to send, so there is no way to
        // answer twice and no way to answer not at all.
        let initial = skate_std::http::initial_response(run.vm());
        let result = run.on_request(self.app, value, initial);
        // The request's temporary folders go at its response, not after it.
        skate_std::remove_temporary_folders(run.vm_mut());
        for blocked in run.take_blocked_urls() {
            let at = &blocked.at;
            let message = format!(
                "blocked a URL in `{}` at {}:{}:{} (in `{}`): {:?}",
                blocked.attribute, at.file, at.line, at.column, at.function, blocked.value
            );
            self.log
                .write(&Entry::new(Level::Warning, &message).reference(&request.reference));
        }
        // A page sent through `setBody` is sandboxed and runs no script,
        // which looks like a bug in the page: development says why, once.
        if let Some(at) = run.take_html_body()
            && self.dev
            && !HTML_BODY_WARNED.swap(true, Ordering::Relaxed)
        {
            let message = format!(
                "`setBody` sent `text/html` at {}:{}:{} (in `{}`), so the page carries `Content-Security-Policy: sandbox` and runs no script: send a page the program makes with `response.setHtml(page)`",
                at.file, at.line, at.column, at.function
            );
            self.log
                .write(&Entry::new(Level::Warning, &message).reference(&request.reference));
        }
        // Bodies refused for their content type. The client gets a 415,
        // but without this entry the operator would see nothing, and a
        // missing `content-type` is the commonest reason a `curl` or a
        // `fetch` doesn't work. The level is `debug`, so development
        // shows the entry and production drops it: there, any client
        // could fill the log with them.
        for refused in run.take_refused_bodies() {
            let at = &refused.at;
            let found = match &refused.found {
                Some(found) => format!("it said `{found}`"),
                None => String::from("it said nothing"),
            };
            let message = format!(
                "the body wasn't read as `{}` because {found}, at {}:{}:{} (in `{}`)",
                refused.expected, at.file, at.line, at.column, at.function
            );
            self.log
                .write(&Entry::new(Level::Debug, &message).reference(&request.reference));
        }
        let problem = match result {
            Err(trap) => Problem::Stopped(trap),
            Ok(value) => {
                // An event stream is the response `setEventStream` made,
                // its body still the stream's: taken before the body is.
                let stream = skate_std::event_stream::take_stream(run.vm(), &value);
                let answer = skate_std::http::sent(run.vm(), value);
                let status = answer.status;
                // A 101 is a WebSocket `upgrade` accepted, and the
                // connection is held with what it kept.
                let hold = if let Some(kept) = stream {
                    Some(Hold {
                        held: Arc::new(kept),
                        kind: skate_runtime::Kind::EventStream,
                    })
                } else if status == 101 {
                    match skate_std::websocket::take_upgrade(&answer.headers) {
                        Some(kept) => Some(Hold {
                            held: Arc::new(kept),
                            kind: skate_runtime::Kind::WebSocket,
                        }),
                        None => {
                            let message = format!(
                                "{} 500 {}ms: `onRequest` answered 101 Switching Protocols without `upgrade`: a WebSocket is accepted with `response.upgrade(request, handler, context)`",
                                request.line(),
                                request.arrived.elapsed().as_millis()
                            );
                            self.log.write(
                                &Entry::new(Level::Error, &message).reference(&request.reference),
                            );
                            reply.send(Response::text(500, "Internal Server Error\n"));
                            return;
                        }
                    }
                } else {
                    None
                };
                match refused_header(&answer.headers, hold.as_ref()) {
                    // A response that got past `setHeader`'s checks, by
                    // being written as a record, fails as `setHeader`
                    // would have: a 500 and the reason in the log, never
                    // a response the server can't frame.
                    Some(why) => Problem::Stopped(skate_vm::Trap::new(
                        skate_vm::TrapKind::Panic,
                        format!("the response `onRequest` returned wasn't sent, since {why}"),
                    )),
                    None => {
                        // A connection to hold gets its line from the
                        // runtime, once it holds it: it may yet refuse
                        // the handshake.
                        let held = hold.is_some();
                        // A held connection's `onOpen` may start on
                        // another worker as soon as the reply is sent. So
                        // this run ends before the reply is sent, and what
                        // it made (such as `ConnectionGroups` put in the
                        // context) is always gone when `onOpen` starts.
                        // Otherwise that would depend on timing.
                        if held {
                            drop(run);
                        }
                        reply.send(Response {
                            status,
                            headers: answer.headers,
                            body: answer.body,
                            hold,
                        });
                        if !held {
                            self.answered(&request, status);
                        }
                        return;
                    }
                }
            }
        };
        let response = problem::response(&request, &problem, self.dev, &self.loaded);
        reply.send(response);
        // The request's entry and the failure in one: what stopped it on
        // the first line, then the trace.
        let Problem::Stopped(trap) = &problem;
        let (first, detail) =
            problem::report_lines(trap, &self.loaded, &self.grants.profile, self.grants.limits);
        let message = format!(
            "{} 500 {}ms: {first}",
            request.line(),
            request.arrived.elapsed().as_millis()
        );
        self.log.write(
            &Entry::new(Level::Error, &message)
                .reference(&request.reference)
                .detail(&detail),
        );
    }

    /// An idle worker after a reload: its copies of the old version's
    /// constants go now, and this version's are made by the first
    /// request here that reads them.
    fn settle(&self) {
        self.loaded.globals.enter();
    }

    fn version(&self) -> u64 {
        self.version
    }

    fn logs_requests(&self) -> bool {
        self.requests
    }

    /// An event of a WebSocket this version accepted: its handler's
    /// function runs as a run of its own under the request limits, its
    /// log entries under the handshake's reference (decisions:
    /// *WebSockets and pub/sub*, 1 and 4). A failure is logged with its
    /// trace, and the runtime closes the connection with 1011; a message
    /// of a kind the handler has no function for closes it with 1003.
    fn event(&self, event: Event, mut reply: EventReply) {
        if GRANTED.get() != self.version {
            self.grants.apply_here();
            GRANTED.set(self.version);
        }
        if let Some(kept) = event.held.downcast_ref::<skate_std::event_stream::Kept>() {
            self.stream_event(kept, &event, reply);
            return;
        }
        let Some(kept) = event.held.downcast_ref::<skate_std::websocket::Kept>() else {
            reply.send(Outcome::Failed);
            return;
        };
        let happened = match event.kind {
            EventKind::Opened => skate_std::websocket::Happened::Opened,
            EventKind::Text(text) => skate_std::websocket::Happened::Text(text),
            EventKind::Binary(data) => skate_std::websocket::Happened::Binary(data),
            EventKind::Closed { code, reason } => {
                skate_std::websocket::Happened::Closed { code, reason }
            }
        };
        let ran = {
            let mut run = self.loaded.run(self.limits);
            run.vm_mut().set_logging(skate_vm::Logging::To {
                log: Arc::clone(&self.log),
                reference: Some(event.reference.clone()),
            });
            run.on_event(
                kept,
                happened,
                &event.outbound,
                &event.connection.to_string(),
            )
        };
        match ran {
            Ok(skate_std::websocket::Ran::Continue(kept)) => {
                reply.send(Outcome::Continue(Arc::new(kept)));
            }
            Ok(skate_std::websocket::Ran::Unhandled(what)) => {
                let line = skate_std::websocket::unhandled_line(kept, what);
                self.log
                    .write(&Entry::new(Level::Warning, &line).reference(&event.reference));
                event.outbound.close(1003, "");
                reply.send(Outcome::Continue(Arc::clone(&event.held)));
            }
            Err(trap) => {
                let (first, detail) = problem::report_lines(
                    &trap,
                    &self.loaded,
                    &self.grants.profile,
                    self.grants.limits,
                );
                self.log.write(
                    &Entry::new(Level::Error, &format!("{}: {first}", kept.line))
                        .reference(&event.reference)
                        .detail(&detail),
                );
                reply.send(Outcome::Failed);
            }
        }
    }

    /// A timer of this version that fell due, or a turn of one of its
    /// channels' queues.
    fn run(&self, work: Box<dyn std::any::Any + Send>) {
        let work = match work.downcast::<Fire>() {
            Ok(mut fire) => {
                if let Some(due) = fire.0.take() {
                    self.fire(due);
                }
                return;
            }
            Err(work) => work,
        };
        if let Ok(mut deliver) = work.downcast::<Deliver>()
            && let Some(delivery) = deliver.0.take()
        {
            self.deliver(delivery);
        }
    }
}

impl Program {
    /// An event of an event stream this version accepted: its handler's
    /// `onOpen` or `onClose` runs as a run of its own under the request
    /// limits, its log entries under the stream's request's reference
    /// (decisions: *WebSockets and pub/sub*, 30). A failure is logged
    /// with its trace, and the runtime ends the stream.
    fn stream_event(
        &self,
        kept: &skate_std::event_stream::Kept,
        event: &Event,
        mut reply: EventReply,
    ) {
        let happened = match event.kind {
            EventKind::Opened => skate_std::event_stream::Happened::Opened,
            _ => skate_std::event_stream::Happened::Closed,
        };
        let ran = {
            let mut run = self.loaded.run(self.limits);
            run.vm_mut().set_logging(skate_vm::Logging::To {
                log: Arc::clone(&self.log),
                reference: Some(event.reference.clone()),
            });
            run.on_stream_event(
                kept,
                happened,
                &event.outbound,
                &event.connection.to_string(),
            )
        };
        match ran {
            Ok(kept) => reply.send(Outcome::Continue(Arc::new(kept))),
            Err(trap) => {
                let (first, detail) = problem::report_lines(
                    &trap,
                    &self.loaded,
                    &self.grants.profile,
                    self.grants.limits,
                );
                self.log.write(
                    &Entry::new(Level::Error, &format!("{}: {first}", kept.line))
                        .reference(&event.reference)
                        .detail(&detail),
                );
                reply.send(Outcome::Failed);
            }
        }
    }

    /// Runs a timer that fell due, as a run of its own under the request
    /// limits, on this version (decisions: *WebSockets and pub/sub*, 19
    /// and 27). A failure is logged with the timer's key, under the run's
    /// own reference, and nothing is set again. One set again or
    /// cancelled while it waited for a worker doesn't run.
    fn fire(&self, due: skate_std::timers::Due) {
        if !skate_std::timers::begin(&due) {
            skate_std::timers::finished(&due);
            return;
        }
        if GRANTED.get() != self.version {
            self.grants.apply_here();
            GRANTED.set(self.version);
        }
        let reference = skate_log::Reference::new();
        let ran = {
            let mut run = self.loaded.run(self.limits);
            run.vm_mut().set_logging(skate_vm::Logging::To {
                log: Arc::clone(&self.log),
                reference: Some(reference.clone()),
            });
            run.on_timer(&due.key, &due.run, &due.context)
        };
        // After the run has given back its locks and connections, so the
        // key's next run finds them free.
        skate_std::timers::finished(&due);
        if let Err(trap) = ran {
            let (first, detail) = problem::report_lines(
                &trap,
                &self.loaded,
                &self.grants.profile,
                self.grants.limits,
            );
            self.log.write(
                &Entry::new(Level::Error, &first)
                    .reference(&reference)
                    .detail(&detail),
            );
        }
    }
}

impl Program {
    /// Runs one turn of a channel's queue on this version: a message for
    /// `onMessage`, or `onMissed`, as a run of its own under the request
    /// limits (decisions: *WebSockets and pub/sub*, 22 to 25). A failure
    /// is logged with the channel, under the run's own reference, and the
    /// queue's next turn runs all the same; nothing is tried again.
    fn deliver(&self, delivery: skate_std::channel::serve::Delivery) {
        let Some(item) = skate_std::channel::serve::take(&delivery) else {
            skate_std::channel::serve::finished(&delivery);
            return;
        };
        if GRANTED.get() != self.version {
            self.grants.apply_here();
            GRANTED.set(self.version);
        }
        let reference = skate_log::Reference::new();
        let ran = {
            let mut run = self.loaded.run(self.limits);
            run.vm_mut().set_logging(skate_vm::Logging::To {
                log: Arc::clone(&self.log),
                reference: Some(reference.clone()),
            });
            run.on_channel(&item)
        };
        // After the run has given back its locks and connections, so the
        // queue's next turn finds them free.
        skate_std::channel::serve::finished(&delivery);
        if let Err(trap) = ran {
            let (first, detail) = problem::report_lines(
                &trap,
                &self.loaded,
                &self.grants.profile,
                self.grants.limits,
            );
            self.log.write(
                &Entry::new(Level::Error, &first)
                    .reference(&reference)
                    .detail(&detail),
            );
        }
    }
}

/// A turn of a channel's queue, on its way to a worker. One dropped
/// before it ran (the queue was full, or its version was being let go
/// of) is handed back, its messages waiting in the queue meanwhile.
struct Deliver(Option<skate_std::channel::serve::Delivery>);

impl Drop for Deliver {
    fn drop(&mut self) {
        if let Some(delivery) = self.0.take() {
            skate_std::channel::serve::give_back(delivery);
        }
    }
}

/// A timer that fell due, on its way to a worker. One dropped before it
/// ran (the queue was full, or its version was being released) is
/// handed back, to fall due again shortly.
struct Fire(Option<skate_std::timers::Due>);

impl Drop for Fire {
    fn drop(&mut self) {
        if let Some(due) = self.0.take() {
            skate_std::timers::give_back(due);
        }
    }
}

/// The versions a server serves, by number, for a timer to run on the
/// one that set it: each from when it starts serving until it's let go
/// of.
pub(crate) struct Versions {
    current: OnceLock<Arc<Current>>,
    served: Mutex<HashMap<u64, Weak<Box<dyn Handler>>>>,
}

impl Versions {
    fn new() -> Arc<Versions> {
        Arc::new(Versions {
            current: OnceLock::new(),
            served: Mutex::new(HashMap::new()),
        })
    }

    /// Where tasks are queued: the server's requests' queue.
    fn serve_on(&self, current: &Arc<Current>) {
        let _ = self.current.set(Arc::clone(current));
    }

    /// Version `number` serves from now on, on `handler`.
    pub(crate) fn serving(&self, number: u64, handler: &Arc<Box<dyn Handler>>) {
        let mut served = self.served.lock().unwrap_or_else(|e| e.into_inner());
        served.retain(|_, version| version.strong_count() > 0);
        served.insert(number, Arc::downgrade(handler));
    }

    /// The handler of version `number`, while it's served.
    fn handler(&self, number: u64) -> Option<Arc<Box<dyn Handler>>> {
        self.served
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&number)
            .and_then(Weak::upgrade)
    }

    /// Adds a turn of a channel's queue, to run on its version.
    fn deliver(&self, delivery: skate_std::channel::serve::Delivery) {
        let handler = self.handler(delivery.version);
        let deliver = Deliver(Some(delivery));
        let (Some(current), Some(handler)) = (self.current.get(), handler) else {
            return;
        };
        // A task the queue can't take drops, and hands its turn back.
        let _ = current.submit(Task::new(handler, Box::new(deliver)));
    }

    /// Queues a timer that fell due, to run on its version.
    fn dispatch(&self, due: skate_std::timers::Due) {
        let handler = self.handler(due.version);
        let fire = Fire(Some(due));
        let (Some(current), Some(handler)) = (self.current.get(), handler) else {
            return;
        };
        // A task the queue can't take drops, and hands its timer back.
        let _ = current.submit(Task::new(handler, Box::new(fire)));
    }
}

/// The old version of a reload, once its last request has ended: the
/// connections its top-level handles kept open are closed, and its
/// constants go with it. (One the server stops with isn't replaced, and
/// goes with the process.)
impl Drop for Program {
    fn drop(&mut self) {
        if !self.replaced.load(Ordering::SeqCst) {
            return;
        }
        skate_std::retire(&self.loaded.globals.resources());
        let mut dropped = skate_std::timers::drop_version(self.version);
        dropped.subscriptions = skate_std::channel::serve::drop_version(self.version);
        skate_std::shared::drop_version(self.version);
        // A watching server's rebuild says it in one line, and each
        // save would add another.
        if self.failing.is_none() {
            self.log.line(
                Level::Info,
                &format!(
                    "version {} has finished its last request: its top-level constants and connections are released",
                    self.version
                ),
            );
        }
        // What it had registered goes with it, and the log says what, so
        // a program that registers from requests sees what a reload
        // forgets (decisions: *Application value*, 11).
        if let Some(line) = dropped.line(self.version) {
            self.log.line(Level::Info, &line);
        }
    }
}

/// What the natives may reach under a profile: where they may connect,
/// the origins `checkOrigin` trusts, the origins a page may load from
/// (`ResourceUrl`), the files they may open, the profile's name, and the
/// version their registrations belong to. Each version of a reloaded
/// server has its own `Grants`. A worker applies them to its thread at
/// its first request of that version.
struct Grants {
    destinations: Vec<skate_config::Destination>,
    trusted_origins: Vec<skate_config::Destination>,
    resource_origins: Vec<skate_config::Destination>,
    files: skate_std::Files,
    profile: String,
    /// What `setLimits` may ask for.
    limits: skate_std::AllowedLimits,
    /// The version's number: what its runs register (a timer) belongs
    /// to it.
    version: u64,
}

impl Grants {
    fn of(
        config: &skate_config::Config,
        profile: &Profile,
        directory: &Path,
        version: u64,
    ) -> Grants {
        Grants {
            destinations: profile.destinations.clone(),
            trusted_origins: profile.trusted_origins.clone(),
            resource_origins: profile.resource_origins.clone(),
            files: skate_std::Files::of_profile(config, profile, directory),
            profile: profile.name.clone(),
            limits: skate_std::AllowedLimits::of(&profile.limits),
            version,
        }
    }

    /// For every thread that hasn't its own: the startup's top level.
    fn apply_to_process(&self) {
        self.apply(false);
    }

    /// For this thread only, overriding the process's.
    fn apply_here(&self) {
        self.apply(true);
    }

    fn apply(&self, thread: bool) {
        skate_std::set_destinations(self.destinations.clone(), thread);
        skate_std::set_trusted_origins(&self.trusted_origins, thread);
        skate_std::set_resource_origins(&self.resource_origins, thread);
        skate_std::set_files(self.files.clone(), thread);
        skate_std::set_profile(&self.profile, thread);
        skate_std::allow_limits(self.limits, thread);
        skate_std::timers::set_version(self.version, thread);
    }
}

/// The code a server starts with, compiled and checked.
struct Code {
    compiled: skate_program::Compiled,
    program: Option<skate_semantics::Program>,
    natives: skate_vm::NativeTable,
    /// The constant holding the application.
    app: u32,
}

#[cfg(test)]
mod tests {
    use super::suggest_address;
    use skate_config::Address;
    use std::path::PathBuf;

    #[test]
    fn a_taken_address_is_answered_with_the_next_port_or_another_socket() {
        let tcp = |text: &str| suggest_address(&Address::Tcp(text.to_string()));
        assert_eq!(tcp("127.0.0.1:8080"), "127.0.0.1:8081");
        assert_eq!(tcp("[::1]:8090"), "[::1]:8091");
        // No port after the last one: start again from a common one.
        assert_eq!(tcp("127.0.0.1:65535"), "127.0.0.1:8081");
        let socket = suggest_address(&Address::Unix(PathBuf::from("/run/app.sock")));
        assert_eq!(socket, "unix:/run/app-2.sock");
    }
}
