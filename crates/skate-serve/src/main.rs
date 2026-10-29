//! The `skate serve` program: runs a project as a web server.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use skate_cli::{CommonArgs, Output, exit};
use skate_program::{LoadError, Loaded};
use skate_runtime::{Current, Handler, Request, Response, Settings};
use skate_semantics::Project;
use skate_vm::Limits;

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

    let handler = Program {
        loaded: Arc::new(loaded),
        limits: Limits {
            time: Some(config.limits.time),
            memory: usize::try_from(config.limits.memory).ok(),
            ..Limits::default()
        },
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

/// Runs requests on the loaded program.
struct Program {
    loaded: Arc<Loaded>,
    /// Each request's limits.
    limits: Limits,
}

impl Handler for Program {
    // Each request gets a VM of its own; until it calls the program's
    // `main`, every request gets the same answer.
    fn handle(&self, request: Request) -> Response {
        let _session = self.loaded.session(self.limits);
        Response::text(
            200,
            format!(
                "skate serve is running; {} {} doesn't reach the program's `main` yet\n",
                request.method, request.target
            ),
        )
    }
}
