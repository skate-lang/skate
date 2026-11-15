//! The `skate serve` program: runs a project as a web server.

mod problem;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use skate_cli::{CommonArgs, Output, exit};
use skate_log::{Entry, Level, Log};
use skate_program::{LoadError, Loaded};
use skate_runtime::{Current, Handler, Reply, Request, Response, Settings};
use skate_semantics::Project;
use skate_vm::Limits;

use problem::Problem;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Run a project as a web server
///
/// Loads every file the entrypoint reaches, computes the top-level
/// values, and serves HTTP on the profile's address in `skate.toml` (by
/// default 127.0.0.1:8080). The profile is `production` unless
/// `--profile` names another. It refuses to start when the project has
/// errors, or when its top-level values would take more memory across
/// the workers than the profile's `[limits] shared` allows.
/// Stop it with Ctrl-C or SIGTERM: running requests finish first.
#[derive(Parser)]
#[command(
    name = "skate serve",
    bin_name = "skate serve",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The project's `skate.toml` (or its directory), or a `.sk8r` that
    /// `skate build` wrote, to run without the source under the
    /// `skate.toml` built into it
    #[arg(default_value = "skate.toml")]
    project: PathBuf,

    /// The profile to run under: its settings in `skate.toml`, and for
    /// `development`, detailed error pages
    #[arg(long, value_name = "NAME", default_value = skate_config::DEFAULT_PROFILE)]
    profile: String,

    /// Replaced by `--profile development`; refused with that fix.
    #[arg(long, hide = true)]
    dev: bool,

    #[command(flatten)]
    common: CommonArgs,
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
}

/// The settings of the project or `.sk8r` named on the command line. A
/// `.sk8r` uses only the `skate.toml` built into it; one beside it that
/// says something else is ignored, with a warning saying so.
fn find(project: &std::path::Path) -> Result<Found, String> {
    if project.extension().is_some_and(|e| e == "sk8r") {
        let bytes = std::fs::read(project)
            .map_err(|error| format!("couldn't read {}: {error}", project.display()))?;
        let compiled = skate_program::Compiled::from_bytes(&bytes)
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
                    "ignoring {}: {} runs under the `skate.toml` it was built with, and this one differs. To run with it, build the program again from it",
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
            directory,
            source: Source::Project(path),
            ignored: None,
        })
    }
}

/// What computing the top-level values may take, once at startup.
const LOADING: Limits = Limits {
    max_frames: 10_000,
    max_native_depth: 64,
    time: Some(Duration::from_secs(60)),
    memory: Some(512 * 1024 * 1024),
};

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    // Until the profile is read, what can go wrong is an error: written
    // at any minimum level a profile could have.
    let log = Log::stderr(Level::Error);
    if args.dev {
        log.line(
            Level::Error,
            "not starting: `--dev` is now `--profile development`: run `skate serve --profile development`",
        );
        return ExitCode::from(exit::FAILURE);
    }
    let found = match find(&args.project) {
        Ok(found) => found,
        Err(message) => {
            log.line(Level::Error, &format!("not starting: {message}"));
            return ExitCode::from(exit::FAILURE);
        }
    };
    let read = &found.read;
    if !read.diagnostics.is_empty() {
        skate_cli::report(&read.diagnostics, &read.files, &output);
        log.line(
            Level::Error,
            &format!("not starting: {} has errors", found.shown),
        );
        return ExitCode::from(exit::FAILURE);
    }
    let config = &read.config;
    let Some(profile) = config.profile(&args.profile).cloned() else {
        let names = config
            .profile_names()
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        log.line(
            Level::Error,
            &format!(
                "not starting: {} has no profile `{}`; its profiles are {names}. Declare one as `[profiles.{}.server]` and the rest, or pick one of those",
                found.shown,
                args.profile,
                args.profile
            ),
        );
        return ExitCode::from(exit::FAILURE);
    };
    let log = Arc::new(Log::stderr(profile.log.minimum_level));
    if let Some(ignored) = &found.ignored {
        log.line(Level::Warning, ignored);
    }
    let directory = match profile.usable_working_directory(&found.directory) {
        Ok(directory) => directory,
        Err(message) => {
            log.line(Level::Error, &format!("not starting: {message}"));
            return ExitCode::from(exit::FAILURE);
        }
    };
    // Which settings and which folder, before anything can go wrong in
    // the code: a deployment can see what it's running under.
    log.line(
        Level::Info,
        &format!(
            "settings from {}, profile `{}`; working directory {}",
            found.shown,
            profile.name,
            directory.display()
        ),
    );
    skate_std::set_destinations(profile.destinations.clone(), false);
    skate_std::set_trusted_origins(&profile.trusted_origins, false);
    skate_std::set_files(
        skate_std::Files::of_profile(config, &profile, &directory),
        false,
    );
    skate_std::set_profile(&profile.name, false);
    let built = matches!(found.source, Source::Built(_));
    let loaded = match found.source {
        Source::Built(compiled) => skate_program::load_compiled(
            *compiled,
            None,
            skate_std::natives(),
            LOADING,
            &profile.parameters,
            directory,
        ),
        Source::Project(path) => match Project::from_config(&path) {
            Ok(project) => skate_program::load_in(
                &project,
                skate_std::natives(),
                LOADING,
                &profile.parameters,
                skate_program::Tests::LeaveOut,
                directory,
            ),
            Err(message) => {
                log.line(Level::Error, &message);
                return ExitCode::from(exit::FAILURE);
            }
        },
    };
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(LoadError::Diagnostics { diagnostics, files }) => {
            skate_cli::report(&diagnostics, &files, &output);
            log.line(Level::Error, "not starting: the project has errors");
            return ExitCode::from(exit::FAILURE);
        }
        Err(LoadError::Trap(trap)) => {
            let (first, detail) = problem::lines(&trap);
            let message = format!("not starting: computing the top-level values stopped: {first}");
            log.write(&Entry::new(Level::Error, &message).detail(&detail));
            return ExitCode::from(exit::FAILURE);
        }
        Err(error) => {
            log.line(
                Level::Error,
                &format!("not starting: the project couldn't be loaded: {error}"),
            );
            return ExitCode::from(exit::FAILURE);
        }
    };

    let main = match &loaded.web_main {
        Ok(main) => *main,
        Err(problem) => {
            log.line(
                Level::Error,
                &format!("not starting: there's no `main` to call: {problem}"),
            );
            return ExitCode::from(exit::FAILURE);
        }
    };
    // What the workers will keep between requests, once, before any
    // request can be the one that finds there isn't room.
    match loaded.check_shared(&profile) {
        Ok(shared) => log.line(Level::Info, &shared.summary(profile.limits.shared)),
        Err(refusal) => {
            let mut refusal = *refusal;
            if built {
                refusal = refusal.help(format!(
                    "the `skate.toml` these settings come from is built into {}: change the project's and build it again with `skate build`",
                    args.project.display()
                ));
            }
            skate_cli::report(&[refusal], &read.files, &output);
            log.line(
                Level::Error,
                "not starting: the top-level constants would take more memory than `[limits] shared` allows",
            );
            return ExitCode::from(exit::FAILURE);
        }
    }
    let handler = Program {
        main,
        loaded: Arc::new(loaded),
        limits: Limits {
            time: Some(profile.limits.time),
            memory: usize::try_from(profile.limits.memory).ok(),
            ..Limits::default()
        },
        dev: profile.is_development(),
        requests: profile.log.requests,
        log: Arc::clone(&log),
    };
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
        time: profile.limits.time,
        body: profile.limits.body,
        log: Arc::clone(&log),
    };
    let stopping = stop(Arc::clone(&log));
    let served = skate_runtime::serve(
        settings,
        Current::new(Box::new(handler)),
        stopping,
        |bound| {
            log.line(
                Level::Info,
                &format!("listening on {bound} ({workers}, {mode})"),
            );
            if let skate_runtime::Bound::Tcp(address) = bound
                && development
                && !address.ip().is_loopback()
            {
                log.line(
                Level::Warning,
                &format!("the development profile on {address}, which isn't only this machine: error pages show source code and values to anyone who can connect"),
            );
            }
        },
    );
    match served {
        Ok(()) => {
            log.line(Level::Info, "stopped");
            ExitCode::from(exit::SUCCESS)
        }
        Err(error) => {
            log.line(Level::Error, &error.to_string());
            ExitCode::from(exit::FAILURE)
        }
    }
}

/// Completes on Ctrl-C or SIGTERM.
async fn stop(log: Arc<Log>) {
    use tokio::signal::unix::{SignalKind, signal};
    let terminate = async {
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                terminate.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
    log.line(Level::Info, "shutting down");
}

/// Runs requests on the loaded program: `main(request, output)` on a
/// VM of the request's own.
struct Program {
    loaded: Arc<Loaded>,
    main: u32,
    /// Each request's limits.
    limits: Limits,
    /// Detailed error responses: the built-in `development` profile
    /// only.
    dev: bool,
    /// Whether every request gets an entry, or only those answered with
    /// 500 or above.
    requests: bool,
    log: Arc<Log>,
}

impl Program {
    /// The request's entry, written once it's answered: `GET /entries
    /// 200 3ms`. A status of 500 or above is always written, at `error`,
    /// because it carries the reference a proxy's log can't have; below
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

impl Handler for Program {
    fn handle(&self, request: Request, mut reply: Reply) {
        // Only methods `Method` names reach `main` (RFC 9110: 501 for
        // a method the server doesn't recognise).
        if !skate_std::http::METHODS.contains(&request.method.as_str()) {
            reply.send(Response::text(501, "Not Implemented\n"));
            self.answered(&request, 501);
            return;
        }
        let mut run = self.loaded.run(self.limits);
        run.vm_mut().set_logging(skate_vm::Logging::To {
            log: Arc::clone(&self.log),
            reference: Some(request.reference.clone()),
        });
        let value = skate_std::http::request(
            run.vm(),
            &request.method,
            &request.target,
            &request.headers,
            &request.body,
        );
        // `main` is handed a seed response carrying the server's
        // defaults and returns the one to send, so there is no way to
        // answer twice and no way to answer not at all.
        let seed = skate_std::http::seed(run.vm());
        let result = run.call(self.main, vec![value, seed]);
        for blocked in run.take_blocked_urls() {
            let at = &blocked.at;
            let message = format!(
                "blocked a URL in `{}` at {}:{}:{} (in `{}`): {:?}",
                blocked.attribute, at.file, at.line, at.column, at.function, blocked.value
            );
            self.log
                .write(&Entry::new(Level::Warning, &message).reference(&request.reference));
        }
        // A body turned down for its content type: the client has its
        // 415, but the operator would otherwise see nothing, and a
        // missing `content-type` is the commonest reason a `curl` or a
        // `fetch` doesn't work. A `debug` entry, so development shows it
        // and production, where any stranger could ask for the line,
        // drops it.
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
                let answer = skate_std::http::sent(run.vm(), value);
                let status = answer.status;
                reply.send(Response {
                    status,
                    headers: answer.headers,
                    body: answer.body,
                });
                self.answered(&request, status);
                return;
            }
        };
        let response = problem::response(&request, &problem, self.dev, &self.loaded);
        reply.send(response);
        // The request's entry and the failure in one: what stopped it on
        // the first line, then the trace.
        let Problem::Stopped(trap) = &problem;
        let (first, detail) = problem::lines(trap);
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
}
