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
/// `--profile` names another. It refuses to start when the project has errors.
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
    /// `skate build` wrote beside it, to run without the source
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

/// Loads a `.sk8r`: no source, so no checking, only verifying.
fn load_file(
    file: &std::path::Path,
    project: &Project,
    parameters: &skate_config::Parameters,
) -> Result<Loaded, LoadError> {
    let bytes = std::fs::read(file)
        .map_err(|error| LoadError::Io(format!("couldn't read {}: {error}", file.display())))?;
    let compiled = skate_program::Compiled::from_bytes(&bytes)
        .map_err(|error| LoadError::Io(format!("{}: {error}", file.display())))?;
    skate_program::load_compiled(
        compiled,
        None,
        skate_std::natives(),
        LOADING,
        parameters,
        project.root.clone(),
    )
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
    // A `.sk8r` runs under the profiles of the `skate.toml` beside it,
    // where `skate build` writes it, and resolves paths from there.
    let compiled = args.project.extension().is_some_and(|e| e == "sk8r");
    let path = if args.project.is_dir() {
        args.project.join(skate_config::FILE_NAME)
    } else if compiled {
        args.project
            .parent()
            .unwrap_or(std::path::Path::new(""))
            .join(skate_config::FILE_NAME)
    } else {
        args.project.clone()
    };
    if compiled && !path.is_file() {
        log.line(
            Level::Error,
            &format!(
                "not starting: a `.sk8r` runs with the `skate.toml` beside it, for its profiles, and there's none at {}: put {} in the project's directory, where `skate build` writes it",
                path.display(),
                args.project.display()
            ),
        );
        return ExitCode::from(exit::FAILURE);
    }
    let read = match skate_config::read(&path) {
        Ok(read) => read,
        Err(message) => {
            log.line(Level::Error, &message);
            return ExitCode::from(exit::FAILURE);
        }
    };
    if !read.diagnostics.is_empty() {
        skate_cli::report(&read.diagnostics, &read.files, &output);
        log.line(
            Level::Error,
            &format!("not starting: {} has errors", path.display()),
        );
        return ExitCode::from(exit::FAILURE);
    }
    let config = read.config;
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
                path.display(),
                args.profile,
                args.profile
            ),
        );
        return ExitCode::from(exit::FAILURE);
    };
    let log = Arc::new(Log::stderr(profile.log.minimum_level));
    skate_std::set_destinations(profile.destinations.clone(), false);
    skate_std::set_trusted_origins(&profile.trusted_origins, false);
    let project = match Project::from_config(&path) {
        Ok(project) => project,
        Err(message) => {
            log.line(Level::Error, &message);
            return ExitCode::from(exit::FAILURE);
        }
    };
    let loaded = if compiled {
        load_file(&args.project, &project, &profile.parameters)
    } else {
        skate_program::load_with(
            &project,
            skate_std::natives(),
            LOADING,
            &profile.parameters,
            skate_program::Tests::LeaveOut,
        )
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
                let answer = skate_std::http::sent(run.vm(), &value);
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
