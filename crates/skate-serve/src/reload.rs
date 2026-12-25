//! Reloading a running server (decisions: *Serving: startup & reload*,
//! and the reload part of *Daemon mode and server control*).
//!
//! On SIGHUP the server reads `skate.toml` again (or the `.sk8r`, with
//! the one built into it), compiles the project and computes the
//! top-level constants on a thread of its own, off the request path, and
//! runs the new version's `onStart`. If that works, new requests run on
//! the new version while the ones already running finish on the old
//! one, which releases its constants and connections once its last
//! request has ended. If the reload fails (an error in the code or the
//! settings, a top-level constant that fails, constants over `[limits]
//! shared`, an `onStart` that fails), the old version keeps serving and
//! the log says why. A `skate.toml` that changes a setting the server
//! reads only as it starts ([`fixed`]) is refused the same way, and the
//! log names each such setting.
//!
//! If a SIGHUP comes while a reload is loading, another reload starts
//! when that one finishes, since the files may have changed again. Two
//! reloads never run at once, and any number of signals that come
//! during a reload start only one more.
//!
//! Under the development profile the server also rebuilds when a file
//! changes ([`crate::watch`]), loading and serving the new version the
//! same way, one load at a time whichever asked for it. While the latest
//! build fails, every request gets the error page ([`Failing`]) until one
//! succeeds.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use skate_config::{Parameter, ParameterKind, Parameters, Profile, Workers};
use skate_diagnostics::{Diagnostic, Files};
use skate_log::{Entry, Level, Log};
use skate_program::{Compiled, LoadError};
use skate_runtime::Current;
use skate_semantics::Project;

use crate::{Grants, Program, Source, Versions, find, problem, start};

/// The settings a running server can't change, each by its name under
/// the profile in `skate.toml` and with its value as shown:
///
/// - the address it listens on, its workers, and its queue;
/// - the limits its I/O threads apply before a request reaches a worker;
/// - the limits on a WebSocket connection;
/// - the folder it changed to, and the files it holds;
/// - the most timers that may wait and the channels' limits, so a limit
///   can't fall below what's waiting.
///
/// A reload that changes any of them is refused. `skate serve reload`
/// reads the list the server recorded as it started, so it can refuse
/// before it sends the signal.
/// `directory` is where relative paths start when the profile doesn't
/// say, as for [`Profile::working_directory`].
pub(crate) fn fixed(profile: &Profile, directory: &Path) -> Vec<(String, String)> {
    let workers = match profile.server.workers {
        Workers::Fixed(count) => count.to_string(),
        Workers::Range { minimum, maximum } => {
            format!("{{ minimum = {minimum}, maximum = {maximum} }}")
        }
    };
    let queue = profile.server.queue;
    let file = |written: &Option<String>| match written {
        Some(written) => profile
            .daemon_file(written, directory)
            .display()
            .to_string(),
        None => "none".to_string(),
    };
    let duration = |duration| format!("'{}'", skate_config::show_duration(duration));
    let size = |size| format!("'{}'", skate_config::show_size(size));
    vec![
        ("server.address".into(), profile.server.address.to_string()),
        ("server.workers".into(), workers),
        (
            "server.queue".into(),
            format!(
                "{{ capacity = {}, wait = {} }}",
                queue.capacity,
                duration(queue.wait)
            ),
        ),
        (
            "server.connections".into(),
            format!(
                "{{ maximum = {}, stall = {} }}",
                profile.server.connections.maximum,
                duration(profile.server.connections.stall)
            ),
        ),
        (
            "server.shutdownTimeout".into(),
            duration(profile.server.shutdown_timeout),
        ),
        // Both parts: the I/O threads wait for a request by its maximum.
        (
            "limits.time".into(),
            profile.limits.time.show(skate_config::show_duration),
        ),
        (
            "limits.body".into(),
            format!("'{}'", skate_config::show_size(profile.limits.body)),
        ),
        ("limits.bodies".into(), size(profile.limits.bodies)),
        (
            "limits.minimumUploadPerSecond".into(),
            size(profile.limits.minimum_upload_per_second),
        ),
        (
            "websockets.maximum".into(),
            profile.websockets.maximum.to_string(),
        ),
        (
            "websockets.message".into(),
            size(profile.websockets.message),
        ),
        ("websockets.state".into(), size(profile.websockets.state)),
        ("websockets.buffer".into(), size(profile.websockets.buffer)),
        ("websockets.ping".into(), duration(profile.websockets.ping)),
        (
            "eventStreams.maximum".into(),
            profile.event_streams.maximum.to_string(),
        ),
        (
            "eventStreams.buffer".into(),
            size(profile.event_streams.buffer),
        ),
        (
            "eventStreams.ping".into(),
            duration(profile.event_streams.ping),
        ),
        (
            "workingDirectory".into(),
            profile.working_directory(directory).display().to_string(),
        ),
        ("timers.maximum".into(), profile.timers.maximum.to_string()),
        // Each program is found on `PATH` once, as the server starts.
        (
            "commands.run".into(),
            format!("{:?}", profile.commands.texts()),
        ),
        (
            "commands.maximum".into(),
            profile.commands.maximum.to_string(),
        ),
        (
            "subscriptions.maximum".into(),
            profile.subscriptions.maximum.to_string(),
        ),
        (
            "subscriptions.message".into(),
            size(profile.subscriptions.message),
        ),
        (
            "subscriptions.buffer".into(),
            size(profile.subscriptions.buffer),
        ),
        ("daemon.pidFile".into(), file(&profile.daemon.pid_file)),
        ("daemon.logFile".into(), file(&profile.daemon.log_file)),
    ]
}

/// The settings fixed at start that `now` gives other values than
/// `started`, as lines for a message: `server.address: 127.0.0.1:8080 →
/// 127.0.0.1:9090`. A setting `started` doesn't name (a server from an
/// older Skate) is left out.
pub(crate) fn restart_only(started: &[(String, String)], now: &[(String, String)]) -> Vec<String> {
    now.iter()
        .filter_map(|(name, value)| {
            let (_, was) = started.iter().find(|(old, _)| old == name)?;
            (was != value).then(|| format!("{name}: {was} → {value}"))
        })
        .collect()
}

/// The settings a reload applies that differ between `old` and `new`,
/// by name: `parameters`, `limits.memory`. Where a setting is written
/// in the file doesn't count, only what it says.
fn live_changes(old: &Profile, new: &Profile) -> Vec<&'static str> {
    let files = |profile: &Profile| {
        let texts = |entries: &[skate_config::FileEntry]| -> Vec<String> {
            entries.iter().map(skate_config::FileEntry::text).collect()
        };
        (texts(&profile.files.read), texts(&profile.files.write))
    };
    let texts = |list: &[skate_config::Destination]| -> Vec<String> {
        list.iter().map(skate_config::Destination::text).collect()
    };
    let mut changed = Vec::new();
    let mut check = |name, differs: bool| {
        if differs {
            changed.push(name);
        }
    };
    check(
        "parameters",
        !same_parameters(&old.parameters, &new.parameters),
    );
    check("limits.memory", old.limits.memory != new.limits.memory);
    check("limits.shared", old.limits.shared != new.limits.shared);
    check(
        "log.minimumLevel",
        old.log.minimum_level != new.log.minimum_level,
    );
    check("log.requests", old.log.requests != new.log.requests);
    let rotation = |profile: &Profile| profile.daemon.rotation.map(|r| (r.every, r.keep));
    check(
        "daemon.rotateLog",
        rotation(old).map(|r| r.0) != rotation(new).map(|r| r.0),
    );
    check(
        "daemon.keepLogs",
        rotation(old).map(|r| r.1) != rotation(new).map(|r| r.1),
    );
    check("files", files(old) != files(new));
    check(
        "network.destinations",
        texts(&old.destinations) != texts(&new.destinations),
    );
    check("http.hosts", old.hosts != new.hosts);
    check(
        "http.trustedOrigins",
        texts(&old.trusted_origins) != texts(&new.trusted_origins),
    );
    check(
        "html.resourceOrigins",
        texts(&old.resource_origins) != texts(&new.resource_origins),
    );
    check(
        "http.trustedProxies",
        old.proxies.texts() != new.proxies.texts(),
    );
    check(
        "http.forwardedHeader",
        old.proxies.header != new.proxies.header,
    );
    check("http.scheme", old.proxies.scheme != new.proxies.scheme);
    check("http.blockedCidrs", old.blocked_cidrs != new.blocked_cidrs);
    changed
}

fn same_parameters(a: &Parameters, b: &Parameters) -> bool {
    a.entries.len() == b.entries.len()
        && a.entries
            .iter()
            .zip(&b.entries)
            .all(|(a, b)| a.key == b.key && same_parameter(&a.value, &b.value))
}

fn same_parameter(a: &Parameter, b: &Parameter) -> bool {
    match (&a.kind, &b.kind) {
        (ParameterKind::Array(a), ParameterKind::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_parameter(a, b))
        }
        (ParameterKind::Table(a), ParameterKind::Table(b)) => same_parameters(a, b),
        (a, b) => a == b,
    }
}

/// `1 connection`, `3,412 connections`: a count a person reads at a
/// glance, with its thousands marked.
fn connections(count: usize) -> String {
    let digits = count.to_string();
    let mut shown = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    let what = if count == 1 {
        "connection"
    } else {
        "connections"
    };
    format!("{shown} {what}")
}

/// Releases what version `number` registered while it loaded (its
/// top level, its `onStart`), when it won't serve: quietly, since it
/// never ran.
fn forget(number: u64) {
    skate_std::timers::drop_version(number);
    skate_std::channel::serve::drop_version(number);
    skate_std::shared::drop_version(number);
}

/// Diagnostics as log lines, without colour.
pub(crate) fn lines(diagnostics: &[Diagnostic], files: &Files) -> Vec<String> {
    skate_diagnostics::render_human(diagnostics, files, false)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Why the code in `source` can't be served, as `skate serve` says it.
pub(crate) enum CodeError {
    /// The project has errors.
    Diagnostics(Vec<Diagnostic>, Files),
    /// The entrypoint exports no `app` (E0727).
    Unserved(Box<Diagnostic>),
    /// Anything else, in a sentence.
    Said(String),
}

/// Compiles the project as the server does, or a `.sk8r`'s source, and checks this Skate can run it and that it has an `app`
/// to serve: everything short of computing the top-level constants.
pub(crate) fn compile(
    source: Source,
    natives: &skate_vm::NativeTable,
) -> Result<(Compiled, Option<skate_semantics::Program>, u32), CodeError> {
    let failed = |error: LoadError| match error {
        LoadError::Diagnostics { diagnostics, files } => CodeError::Diagnostics(diagnostics, files),
        error => CodeError::Said(format!("the project couldn't be loaded: {error}")),
    };
    let (compiled, program) = match source {
        Source::Built(bundle) => {
            let (compiled, program) = bundle.compile().map_err(failed)?;
            (compiled, Some(program))
        }
        Source::Project(path) => {
            let project = Project::from_config(&path).map_err(CodeError::Said)?;
            let (compiled, program) = skate_program::compile_to_run(&project).map_err(failed)?;
            (compiled, Some(program))
        }
    };
    skate_program::validate(&compiled.code, natives).map_err(failed)?;
    let app = match &compiled.app {
        Ok(app) => *app,
        Err(nothing) => return Err(CodeError::Unserved(Box::new(nothing.diagnostic()))),
    };
    Ok((compiled, program, app))
}

/// The version serving now, as a reload compares the next one with it.
struct Serving {
    number: u64,
    code: String,
    profile: Profile,
    /// Set as a reload replaces it, so it releases its resources once
    /// its last request ends (and not when the server stops).
    replaced: Arc<AtomicBool>,
}

/// Whether a reload is loading, and whether another was asked for
/// meanwhile.
#[derive(Default)]
struct Pending {
    loading: bool,
    again: bool,
}

/// What a server needs to reload itself.
pub(crate) struct Reloader {
    current: Arc<Current>,
    log: Arc<Log>,
    /// The project or `.sk8r` as the server was started with it, made
    /// absolute before a server in the background changed directory.
    project: PathBuf,
    profile: String,
    /// What [`fixed`] gave as the server started.
    fixed: Vec<(String, String)>,
    /// The working directory, fixed at start.
    directory: PathBuf,
    /// How to restart the server, for a reload that needs it: the
    /// commands for one in the background.
    restart: Option<String>,
    serving: Mutex<Serving>,
    pending: Mutex<Pending>,
    /// The log's rotation, in the background: told of each version's
    /// `rotateLog` and `keepLogs`.
    rotator: Option<crate::rotate::Rotator>,
    /// The versions serving, for their timers to run on.
    versions: Arc<Versions>,
    /// Held while a version loads: a signal's reload and the watcher's
    /// rebuild never run at once.
    loading: Mutex<()>,
    /// While the server watches its files: the latest build's failure,
    /// which every request is answered with.
    failing: Option<Arc<Failing>>,
}

/// The first version, as the server started it.
pub(crate) struct Started {
    pub project: PathBuf,
    pub fixed: Vec<(String, String)>,
    pub restart: Option<String>,
    pub code: String,
    pub replaced: Arc<AtomicBool>,
    /// Set when the server watches its files: the latest build's
    /// failure.
    pub failing: Option<Arc<Failing>>,
}

/// Why a reload left the old version serving: what to say, and the
/// lines that go with it.
struct Failure {
    refused: bool,
    message: String,
    detail: Vec<String>,
    /// The diagnostics `detail` shows, for the error page to show them
    /// itself.
    diagnostics: Option<(Vec<Diagnostic>, Files)>,
}

impl Failure {
    fn failed(message: impl Into<String>) -> Failure {
        Failure {
            refused: false,
            message: message.into(),
            detail: Vec::new(),
            diagnostics: None,
        }
    }

    /// Errors in the project, `message` saying where.
    fn diagnostics(
        message: impl Into<String>,
        diagnostics: Vec<Diagnostic>,
        files: Files,
    ) -> Failure {
        Failure {
            refused: false,
            message: message.into(),
            detail: lines(&diagnostics, &files),
            diagnostics: Some((diagnostics, files)),
        }
    }
}

/// Why the latest build failed, while it's the latest: what every
/// request is answered with, under the development profile only
/// (decisions: *Serving: startup & reload*, its watch mode).
pub(crate) struct Broken {
    /// A setting changed that needs a restart: `detail` names each.
    pub restart: bool,
    pub message: String,
    pub detail: Vec<String>,
    pub diagnostics: Option<(Vec<Diagnostic>, Files)>,
}

/// The latest build's failure, shared by every version a watching server
/// serves; empty once a build succeeds.
#[derive(Default)]
pub(crate) struct Failing(Mutex<Option<Arc<Broken>>>);

impl Failing {
    /// Why the latest build failed, if it did.
    pub(crate) fn now(&self) -> Option<Arc<Broken>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, broken: Option<Broken>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = broken.map(Arc::new);
    }
}

/// What asked for a reload.
#[derive(Clone, Copy)]
enum Cause<'a> {
    Signal,
    /// The watcher, finding these files changed (`src/index.sk8`, as a
    /// phrase), when the rebuild began.
    Changed(&'a str, Instant),
}

/// A version loaded and ready to serve.
struct Loaded {
    program: Program,
    code: String,
    profile: Profile,
    shared: String,
    /// What it embedded, for the watcher.
    embedded: crate::watch::Embedded,
}

impl Reloader {
    pub(crate) fn new(
        current: Arc<Current>,
        log: Arc<Log>,
        profile: Profile,
        directory: PathBuf,
        started: Started,
        rotator: Option<crate::rotate::Rotator>,
        versions: Arc<Versions>,
    ) -> Arc<Reloader> {
        Arc::new(Reloader {
            current,
            log,
            project: started.project,
            fixed: started.fixed,
            directory,
            restart: started.restart,
            serving: Mutex::new(Serving {
                number: 1,
                code: started.code,
                profile: profile.clone(),
                replaced: started.replaced,
            }),
            profile: profile.name,
            pending: Mutex::new(Pending::default()),
            rotator,
            versions,
            loading: Mutex::new(()),
            failing: started.failing,
        })
    }

    /// SIGHUP: reloads on a thread of its own, or, while one is loading,
    /// once it has finished.
    pub(crate) fn request(self: &Arc<Self>) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.loading {
            let message = if pending.again {
                "SIGHUP while reloading: a reload is already waiting to start when this one finishes"
            } else {
                "SIGHUP while reloading: another reload starts when this one finishes, and loads the files as they are then"
            };
            pending.again = true;
            drop(pending);
            self.log.line(Level::Info, message);
            return;
        }
        pending.loading = true;
        drop(pending);
        let reloader = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("skate-reload".into())
            // As a worker's: computing the top-level constants nests as a
            // request does.
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                loop {
                    // A bug that stops one reload leaves the server able
                    // to take the next.
                    let reload = std::panic::AssertUnwindSafe(|| reloader.reload());
                    if std::panic::catch_unwind(reload).is_err() {
                        reloader.log.line(
                            Level::Error,
                            "reload failed: a bug in Skate stopped it, so the old version keeps serving",
                        );
                    }
                    let mut pending = reloader.pending.lock().unwrap_or_else(|e| e.into_inner());
                    if !std::mem::take(&mut pending.again) {
                        pending.loading = false;
                        break;
                    }
                }
            });
        if let Err(error) = spawned {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .loading = false;
            self.log.line(
                Level::Error,
                &format!(
                    "couldn't reload: couldn't start a thread to load the new version: {error}"
                ),
            );
        }
    }

    /// Whether the server runs a `.sk8r`, which carries its settings.
    fn built(&self) -> bool {
        self.project.extension().is_some_and(|e| e == "sk8r")
    }

    /// One reload, from reading the settings to serving the new version
    /// or saying why the old one goes on.
    fn reload(&self) {
        let _loading = self.loading.lock().unwrap_or_else(|e| e.into_inner());
        let number = self
            .serving
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .number;
        let what = if self.built() {
            format!("reading {}", self.project.display())
        } else {
            let settings = if self.project.is_dir() {
                self.project.join(skate_config::FILE_NAME)
            } else {
                self.project.clone()
            };
            format!("reading {} and compiling the project", settings.display())
        };
        self.log
            .line(Level::Info, &format!("reloading (SIGHUP): {what}"));
        match self.load(number + 1) {
            Ok(next) => self.serve(next, Cause::Signal),
            Err(failure) => self.failed(failure, number, Cause::Signal),
        }
    }

    /// The watcher's rebuild, on its thread, once the files `changed`
    /// names (as a phrase) have changed: what the new version embeds,
    /// when one serves.
    pub(crate) fn rebuild(&self, changed: &str) -> Option<crate::watch::Embedded> {
        let _loading = self.loading.lock().unwrap_or_else(|e| e.into_inner());
        let cause = Cause::Changed(changed, Instant::now());
        let number = self
            .serving
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .number;
        match self.load(number + 1) {
            Ok(next) => {
                let embedded = next.embedded.clone();
                self.serve(next, cause);
                Some(embedded)
            }
            Err(failure) => {
                self.failed(failure, number, cause);
                None
            }
        }
    }

    /// Says why version `number` goes on and, while the server watches,
    /// has every request answered with the error page from now on.
    fn failed(&self, failure: Failure, number: u64, cause: Cause<'_>) {
        let how = if failure.refused { "refused" } else { "failed" };
        let message = match (&self.failing, cause) {
            (None, _) => format!(
                "reload {how}, so version {number} keeps serving: {}",
                failure.message
            ),
            (Some(_), Cause::Signal) => format!(
                "reload {how}, so every request gets the error page until a save fixes it: {}",
                failure.message
            ),
            (Some(_), Cause::Changed(changed, _)) => format!(
                "rebuild {how} after {changed} changed, so every request gets the error page until a save fixes it: {}",
                failure.message
            ),
        };
        self.log
            .write(&Entry::new(Level::Error, &message).detail(&failure.detail));
        if let Some(failing) = &self.failing {
            failing.set(Some(Broken {
                restart: failure.refused,
                message: failure.message,
                detail: failure.detail,
                diagnostics: failure.diagnostics,
            }));
        }
    }

    /// Reads, compiles and loads version `number`, without serving it.
    fn load(&self, number: u64) -> Result<Loaded, Failure> {
        let found = find(&self.project).map_err(Failure::failed)?;
        let read = &found.read;
        if !read.diagnostics.is_empty() {
            return Err(Failure::diagnostics(
                format!("{} has errors", found.shown),
                read.diagnostics.clone(),
                read.files.clone(),
            ));
        }
        let profile = found.profile(&self.profile).map_err(Failure::failed)?;
        if let Some(ignored) = &found.ignored {
            self.log.line(Level::Warning, ignored);
        }
        let changed = restart_only(&self.fixed, &fixed(&profile, &found.directory));
        if !changed.is_empty() {
            let (what, it) = if changed.len() == 1 {
                ("a setting", "it")
            } else {
                ("settings", "them")
            };
            let how = match &self.restart {
                Some(commands) => format!(" ({commands})"),
                None => String::new(),
            };
            return Err(Failure {
                refused: true,
                message: format!(
                    "{} changes {what} the server reads only as it starts, under `[profiles.{}]`. Restart the server to use {it}{how}, or change {it} back to reload the rest",
                    found.shown, profile.name,
                ),
                detail: changed,
                diagnostics: None,
            });
        }
        let refusals = profile.check_serving();
        if !refusals.is_empty() {
            return Err(Failure::diagnostics(
                format!(
                    "profile `{}` can't be served with these settings",
                    profile.name
                ),
                refusals,
                read.files.clone(),
            ));
        }
        // What the natives may reach, for this thread's top level: the
        // workers take them up with the version's first request on each.
        let grants = Grants::of(&read.config, &profile, &self.directory, number);
        grants.apply_here();
        let natives = skate_std::natives();
        let (compiled, program, app) =
            compile(found.source, &natives).map_err(|error| match error {
                CodeError::Diagnostics(diagnostics, files) => {
                    Failure::diagnostics("the project has errors", diagnostics, files)
                }
                CodeError::Unserved(nothing) => Failure::diagnostics(
                    "there's nothing to serve",
                    vec![*nothing],
                    read.files.clone(),
                ),
                CodeError::Said(message) => Failure::failed(message),
            })?;
        let code = compiled.version();
        let embedded = crate::watch::embedded(program.as_ref(), &compiled);
        let loaded = skate_program::load_compiled(
            compiled,
            program,
            natives,
            crate::loading_limits(&profile),
            &profile.parameters,
            self.directory.clone(),
        )
        .map_err(|error| {
            forget(number);
            match error {
                LoadError::Refused { diagnostics, files } => Failure::diagnostics(
                    "computing the top-level constants stopped",
                    diagnostics,
                    files,
                ),
                LoadError::Trap(trap) => {
                    let (first, mut detail) = problem::lines(&trap);
                    detail.extend(crate::loading_help(&trap, &profile));
                    Failure {
                        detail,
                        ..Failure::failed(format!(
                            "computing the top-level constants stopped: {first}"
                        ))
                    }
                }
                error => Failure::failed(format!("the project couldn't be loaded: {error}")),
            }
        })?;
        let shared = match loaded.check_shared(&profile) {
            Ok(shared) => {
                let workers = profile.server.workers.maximum();
                skate_std::shared::set_budget(number, loaded.shared_budget(&profile, workers));
                shared.summary(profile.limits.shared)
            }
            Err(refusal) => {
                // Its handles go with it: nothing will use them.
                skate_std::retire(&loaded.globals.resources());
                forget(number);
                let mut refusal = *refusal;
                if self.built() {
                    refusal = refusal.help(format!(
                        "the `skate.toml` these settings come from is built into {}: change the project's `skate.toml`, then build the program again with `skate build`",
                        self.project.display()
                    ));
                }
                return Err(Failure::diagnostics(
                    "the top-level constants would take more memory than `[limits] shared` allows",
                    vec![refusal],
                    read.files.clone(),
                ));
            }
        };
        // On this thread, under this version's grants, before any
        // request reaches it.
        if let Err(trap) = start(&loaded, app, &profile, &self.log) {
            skate_std::retire(&loaded.globals.resources());
            // A failed `onStart` leaves nothing behind.
            forget(number);
            return Err(match loaded.describe_stop(trap) {
                LoadError::Refused { diagnostics, files } => Failure::diagnostics(
                    "the application's `onStart` refused the program",
                    diagnostics,
                    files,
                ),
                LoadError::Trap(trap) => {
                    let (first, detail) = problem::lines(&trap);
                    Failure {
                        detail,
                        ..Failure::failed(first)
                    }
                }
                error => Failure::failed(error.to_string()),
            });
        }
        let mut program = Program::new(
            loaded,
            app,
            &profile,
            Arc::clone(&self.log),
            number,
            grants,
            Arc::new(AtomicBool::new(false)),
        );
        program.failing = self.failing.clone();
        Ok(Loaded {
            program,
            code,
            profile,
            shared,
            embedded,
        })
    }

    /// Serves `next` from now on, saying what changed: for a signal in
    /// full, and for the watcher in one line.
    fn serve(&self, next: Loaded, cause: Cause<'_>) {
        let Loaded {
            program,
            code,
            profile,
            shared,
            embedded: _,
        } = next;
        let mut serving = self.serving.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed: Vec<&str> = Vec::new();
        if code != serving.code {
            changed.push("the code");
        }
        let settings = live_changes(&serving.profile, &profile);
        changed.extend(&settings);
        let what = if changed.is_empty() {
            "only the top-level constants were computed again, and nothing else changed".to_string()
        } else {
            format!("changed: {}", changed.join(", "))
        };
        let number = program.version;
        let replaced = Arc::clone(&program.replaced);
        if let Cause::Signal = cause {
            self.log.line(Level::Info, &shared);
        }
        self.log.set_minimum(profile.log.minimum_level);
        let rotation = profile.daemon.rotation;
        if rotation != serving.profile.daemon.rotation {
            match &self.rotator {
                Some(rotator) => rotator.set(rotation),
                None if rotation.is_some() => {
                    self.log.line(Level::Info, crate::FOREGROUND_ROTATION);
                }
                None => {}
            }
        }
        serving.replaced.store(true, Ordering::SeqCst);
        let old = self.current.replace(Box::new(program));
        // Its `onStart` returned `ok`: what it registered goes live, and
        // both versions' timers and subscriptions run until the old one
        // is released.
        self.versions.serving(number, &self.current.handler());
        skate_std::timers::go_live(number);
        skate_std::channel::serve::serving(number);
        skate_std::channel::serve::go_live(number);
        // The old version's WebSockets are closed 1012, spread out, each
        // after its event in flight, their `onClose` on the old version,
        // which is released once the last has gone (decisions:
        // *WebSockets and pub/sub*, 18). Counted before the first goes,
        // so the line comes before what each `onClose` logs.
        let closing = self.current.close_version(serving.number);
        let connections = match closing.count() {
            0 => String::new(),
            count => format!(
                "; closing {} of version {} over {} (code 1012)",
                connections(count),
                serving.number,
                skate_config::show_duration(closing.over())
            ),
        };
        let line = match cause {
            Cause::Signal => format!(
                "reloaded: version {number} (code {code}) serves new requests, and requests already running finish on version {}{connections}; {what}",
                serving.number
            ),
            Cause::Changed(files, began) => {
                let settings = if settings.is_empty() {
                    String::new()
                } else {
                    format!("; settings changed: {}", settings.join(", "))
                };
                format!(
                    "reloaded in {}ms after {files} changed: version {number} (code {code}) serves new requests{connections}{settings}",
                    began.elapsed().as_millis()
                )
            }
        };
        self.log.line(Level::Info, &line);
        if let Some(failing) = &self.failing {
            failing.set(None);
        }
        closing.start();
        *serving = Serving {
            number,
            code,
            profile,
            replaced,
        };
        drop(serving);
        // Dropped after the line, so a version with no request running
        // says it has gone after the one that replaced it.
        drop(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `production` profile of a `skate.toml` holding `extra`.
    fn production(extra: &str) -> Profile {
        let text = format!(
            "[project]\nskate = '{}'\n\n{extra}",
            skate_config::read_current_minor()
        );
        let read = skate_config::read_text(&text);
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        read.config.profile("production").unwrap().clone()
    }

    const FOLDER: &str = "/srv/app";

    /// What a reload says of `extra` against the built-in profile: the
    /// lines for settings that need a restart, and the names of the ones
    /// it applies.
    fn changes(extra: &str) -> (Vec<String>, Vec<&'static str>) {
        let (old, new) = (production(""), production(extra));
        let folder = Path::new(FOLDER);
        (
            restart_only(&fixed(&old, folder), &fixed(&new, folder)),
            live_changes(&old, &new),
        )
    }

    /// Each setting read only as the server starts is named, with its
    /// old and new values, when it alone changes, and none of them is
    /// taken for one a reload applies. (decisions: *Daemon mode and
    /// server control*, the reload amendment; `tools/reloading`,
    /// *Reloading*.)
    #[test]
    fn each_setting_fixed_at_start_is_named_when_it_changes() {
        let Workers::Fixed(cores) = production("").server.workers else {
            panic!("the built-in workers are the cores");
        };
        for (extra, line) in [
            (
                "[profiles.production.server]\naddress = '127.0.0.1:9090'\n",
                "server.address: 127.0.0.1:8080 → 127.0.0.1:9090".to_string(),
            ),
            (
                "[profiles.production.server]\nworkers = { minimum = 2, maximum = 6 }\n",
                format!("server.workers: {cores} → {{ minimum = 2, maximum = 6 }}"),
            ),
            (
                "[profiles.production.server]\nqueue = { capacity = 16, wait = '5s' }\n",
                "server.queue: { capacity = 256, wait = '10s' } → { capacity = 16, wait = '5s' }"
                    .to_string(),
            ),
            (
                "[profiles.production.server]\nshutdownTimeout = '5s'\n",
                "server.shutdownTimeout: '30s' → '5s'".to_string(),
            ),
            (
                "[profiles.production.limits]\ntime = '5s'\n",
                "limits.time: '30s' → '5s'".to_string(),
            ),
            (
                "[profiles.production.limits]\nbody = '1MB'\n",
                "limits.body: '8MB' → '1MB'".to_string(),
            ),
            // The most that may wait is a limit set as the server starts,
            // as the workers are (decisions: *WebSockets and pub/sub*, 27).
            (
                "[profiles.production.timers]\nmaximum = 10\n",
                "timers.maximum: 100000 → 10".to_string(),
            ),
            // The channels' limits too (decisions: *WebSockets and
            // pub/sub*, 24): the subscriber connection is read by them.
            (
                "[profiles.production.subscriptions]\nmaximum = 20\n",
                "subscriptions.maximum: 10000 → 20".to_string(),
            ),
            (
                "[profiles.production.subscriptions]\nmessage = '1MB'\n",
                "subscriptions.message: '64KB' → '1MB'".to_string(),
            ),
            (
                "[profiles.production.subscriptions]\nbuffer = '64KB'\n",
                "subscriptions.buffer: '1MB' → '64KB'".to_string(),
            ),
            // decisions: *WebSockets and pub/sub*, 14: all five are
            // read as the server starts.
            (
                "[profiles.production.websockets]\nmaximum = 2048\n",
                "websockets.maximum: 1024 → 2048".to_string(),
            ),
            (
                "[profiles.production.websockets]\nmessage = '1MB'\n",
                "websockets.message: '64KB' → '1MB'".to_string(),
            ),
            (
                "[profiles.production.websockets]\nstate = '8KB'\n",
                "websockets.state: '16KB' → '8KB'".to_string(),
            ),
            (
                "[profiles.production.websockets]\nbuffer = '1MB'\n",
                "websockets.buffer: '256KB' → '1MB'".to_string(),
            ),
            (
                "[profiles.production.websockets]\nping = '1m'\n",
                "websockets.ping: '30s' → '1m'".to_string(),
            ),
            // decisions: *WebSockets and pub/sub*, 14 and 30: event
            // streams' three are read as the server starts too.
            (
                "[profiles.production.eventStreams]\nmaximum = 2048\n",
                "eventStreams.maximum: 1024 → 2048".to_string(),
            ),
            (
                "[profiles.production.eventStreams]\nbuffer = '1MB'\n",
                "eventStreams.buffer: '256KB' → '1MB'".to_string(),
            ),
            (
                "[profiles.production.eventStreams]\nping = '1m'\n",
                "eventStreams.ping: '30s' → '1m'".to_string(),
            ),
            (
                "[profiles.production]\nworkingDirectory = 'data'\n",
                format!("workingDirectory: {FOLDER} → {FOLDER}/data"),
            ),
            (
                "[profiles.production.daemon]\npidFile = 'app.pid'\n",
                format!("daemon.pidFile: none → {FOLDER}/app.pid"),
            ),
            (
                "[profiles.production.daemon]\nlogFile = 'app.log'\n",
                format!("daemon.logFile: none → {FOLDER}/app.log"),
            ),
        ] {
            assert_eq!(changes(extra), (vec![line], vec![]), "{extra}");
        }
    }

    /// The reload line's count marks its thousands, and says one
    /// connection in the singular.
    #[test]
    fn a_count_of_connections_marks_its_thousands() {
        let shown = [1, 12, 999, 1000, 3412, 1_234_567].map(connections);
        assert_eq!(
            shown,
            [
                "1 connection",
                "12 connections",
                "999 connections",
                "1,000 connections",
                "3,412 connections",
                "1,234,567 connections",
            ]
        );
    }

    /// Each setting a reload applies is named when it alone changes, and
    /// needs no restart; one written differently but meaning the same,
    /// or moved in the file, isn't a change.
    #[test]
    fn each_setting_a_reload_applies_is_named_when_it_changes() {
        for (extra, name) in [
            (
                "[profiles.production.parameters]\ngreeting = 'hello'\n",
                "parameters",
            ),
            (
                "[profiles.production.limits]\nmemory = '64MB'\n",
                "limits.memory",
            ),
            (
                "[profiles.production.limits]\nshared = '64MB'\n",
                "limits.shared",
            ),
            (
                "[profiles.production.log]\nminimumLevel = 'debug'\n",
                "log.minimumLevel",
            ),
            (
                "[profiles.production.log]\nrequests = true\n",
                "log.requests",
            ),
            ("[files]\nread = ['notes.txt']\n", "files"),
            (
                "[network]\ndestinations = ['https://api.example.com']\n",
                "network.destinations",
            ),
            (
                "[http]\ntrustedOrigins = ['https://example.com']\n",
                "http.trustedOrigins",
            ),
        ] {
            assert_eq!(changes(extra), (vec![], vec![name]), "{extra}");
        }
        let parameters =
            "[profiles.production.parameters]\ngreeting = 'hello'\nlimits = { pages = [1, 2] }\n";
        let (old, new) = (
            production(parameters),
            production(&format!("# Moved down a line.\n\n{parameters}")),
        );
        assert_eq!(live_changes(&old, &new), Vec::<&str>::new());
        let other = production(&parameters.replace("[1, 2]", "[1, 3]"));
        assert_eq!(live_changes(&old, &other), ["parameters"]);

        // The log's rotation applies with a reload too, from the next
        // boundary; its `logFile` is the same file.
        let daemon = "[profiles.production.daemon]\nlogFile = 'app.log'\n";
        let rotating = |every: &str, keep: u32| {
            production(&format!(
                "{daemon}rotateLog = '{every}'\nkeepLogs = {keep}\n"
            ))
        };
        let folder = Path::new(FOLDER);
        for (old, new, names) in [
            (
                production(daemon),
                rotating("1d", 14),
                vec!["daemon.rotateLog", "daemon.keepLogs"],
            ),
            (
                rotating("1d", 14),
                rotating("1h", 14),
                vec!["daemon.rotateLog"],
            ),
            (
                rotating("1d", 14),
                rotating("1d", 30),
                vec!["daemon.keepLogs"],
            ),
            (
                rotating("1d", 14),
                production(daemon),
                vec!["daemon.rotateLog", "daemon.keepLogs"],
            ),
        ] {
            assert_eq!(
                restart_only(&fixed(&old, folder), &fixed(&new, folder)),
                Vec::<String>::new()
            );
            assert_eq!(live_changes(&old, &new), names);
        }
    }
}
