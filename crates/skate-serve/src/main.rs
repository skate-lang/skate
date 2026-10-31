//! The `skate serve` program: runs a project as a web server.

mod problem;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use skate_cli::{CommonArgs, Output, exit};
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
/// values, and serves HTTP on the address in `skate.toml` (by default
/// 127.0.0.1:8080). It refuses to start when the project has errors.
/// Stop it with Ctrl-C or SIGTERM: running requests finish first.
#[derive(Parser)]
#[command(name = "skate serve", bin_name = "skate serve", version)]
struct Args {
    /// The project's `skate.toml` (or its directory)
    #[arg(default_value = "skate.toml")]
    project: PathBuf,

    /// Development mode: detailed error pages
    #[arg(long)]
    dev: bool,

    #[command(flatten)]
    common: CommonArgs,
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
    let path = if args.project.is_dir() {
        args.project.join(skate_config::FILE_NAME)
    } else {
        args.project.clone()
    };
    let read = match skate_config::read(&path) {
        Ok(read) => read,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    if !read.diagnostics.is_empty() {
        skate_cli::report(&read.diagnostics, &read.files, &output);
        eprintln!("skate serve: not starting: {} has errors", path.display());
        return ExitCode::from(exit::FAILURE);
    }
    let config = read.config;
    let project = match Project::from_config(&path) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    let loaded = match skate_program::load_with(&project, skate_std::natives(), LOADING) {
        Ok(loaded) => loaded,
        Err(LoadError::Diagnostics { diagnostics, files }) => {
            skate_cli::report(&diagnostics, &files, &output);
            eprintln!("skate serve: not starting: the project has errors");
            return ExitCode::from(exit::FAILURE);
        }
        Err(LoadError::Trap(trap)) => {
            eprintln!("{trap}");
            eprintln!("skate serve: not starting: computing the top-level values stopped");
            return ExitCode::from(exit::FAILURE);
        }
        Err(error) => {
            eprintln!("error: the project couldn't be loaded: {error}");
            return ExitCode::from(exit::FAILURE);
        }
    };

    let main = match &loaded.web_main {
        Ok(main) => *main,
        Err(problem) => {
            eprintln!("error: {problem}");
            eprintln!("skate serve: not starting: there's no `main` to call");
            return ExitCode::from(exit::FAILURE);
        }
    };
    let handler = Program {
        main,
        loaded: Arc::new(loaded),
        limits: Limits {
            time: Some(config.limits.time),
            memory: usize::try_from(config.limits.memory).ok(),
            ..Limits::default()
        },
        dev: args.dev,
    };
    let workers = match config.server.workers {
        skate_config::Workers::Fixed(count) => format!("{count} workers"),
        skate_config::Workers::Range { minimum, maximum } => {
            format!("{minimum} to {maximum} workers")
        }
    };
    let mode = if args.dev {
        "development"
    } else {
        "production"
    };
    let settings = Settings {
        server: config.server,
        time: config.limits.time,
        body: config.limits.body,
    };
    let served = skate_runtime::serve(settings, Current::new(Box::new(handler)), stop(), |bound| {
        eprintln!("skate serve: listening on {bound} ({workers}, {mode})");
        if let skate_runtime::Bound::Tcp(address) = bound
            && args.dev
            && !address.ip().is_loopback()
        {
            eprintln!(
                "skate serve: warning: --dev on {address}, which isn't only this machine: error pages show source code and values to anyone who can connect"
            );
        }
    });
    match served {
        Ok(()) => {
            eprintln!("skate serve: stopped");
            ExitCode::from(exit::SUCCESS)
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(exit::FAILURE)
        }
    }
}

/// Completes on Ctrl-C or SIGTERM.
async fn stop() {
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
    eprintln!("skate serve: shutting down");
}

/// Runs requests on the loaded program: `main(request, output)` on a
/// VM of the request's own.
struct Program {
    loaded: Arc<Loaded>,
    main: u32,
    /// Each request's limits.
    limits: Limits,
    /// Detailed error responses.
    dev: bool,
}

impl Handler for Program {
    fn handle(&self, request: Request, mut reply: Reply) {
        // Only methods `Method` names reach `main` (RFC 9110: 501 for
        // a method the server doesn't recognise).
        if !skate_std::http::METHODS.contains(&request.method.as_str()) {
            reply.send(Response::text(501, "Not Implemented\n"));
            return;
        }
        let mut session = self.loaded.session(self.limits);
        let value = skate_std::http::request(
            session.vm(),
            &request.method,
            &request.target,
            &request.headers,
            &request.body,
        );
        // `main` is handed a seed response carrying the server's
        // defaults and returns the one to send, so there is no way to
        // answer twice and no way to answer not at all.
        let seed = skate_std::http::seed(session.vm());
        let result = session.call(self.main, vec![value, seed]);
        for blocked in session.take_blocked_urls() {
            let at = &blocked.at;
            eprintln!(
                "skate serve: {} {}: warning: blocked a URL in `{}` at {}:{}:{} (in `{}`): {:?}",
                request.method,
                request.target,
                blocked.attribute,
                at.file,
                at.line,
                at.column,
                at.function,
                blocked.value
            );
        }
        // A body turned down for its content type: the client has its
        // 415, but the operator would otherwise see nothing, and a
        // missing `content-type` is the commonest reason a `curl` or a
        // `fetch` doesn't work. Development only -- in production this
        // is a line any stranger could ask for.
        if self.dev {
            for refused in session.take_refused_bodies() {
                let at = &refused.at;
                let found = match &refused.found {
                    Some(found) => format!("it said `{found}`"),
                    None => String::from("it said nothing"),
                };
                eprintln!(
                    "skate serve: {} {}: note: the body wasn't read as `{}` because {found}, at {}:{}:{} (in `{}`)",
                    request.method,
                    request.target,
                    refused.expected,
                    at.file,
                    at.line,
                    at.column,
                    at.function
                );
            }
        }
        let problem = match result {
            Err(trap) => Problem::Stopped(trap),
            // A handler declared `Result<Response, …>` may give up
            // rather than answer; that is a 500 with what it says.
            Ok(value) => match session.vm_mut().unhandled(&value) {
                Some(trap) => Problem::Stopped(trap),
                None => {
                    let answer = skate_std::http::sent(session.vm(), &value);
                    reply.send(Response {
                        status: answer.status,
                        headers: answer.headers,
                        body: answer.body,
                    });
                    return;
                }
            },
        };
        let reference = problem::reference();
        problem::log(&request, &problem, &reference);
        let response = problem::response(&request, &problem, &reference, self.dev, &self.loaded);
        reply.send(response);
    }
}
