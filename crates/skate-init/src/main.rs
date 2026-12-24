//! The `skate init` program: starts a project in a directory, creating
//! it when it isn't there.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_init::{Kind, Plan, Request};

/// Start a project: a web app, or a library other projects add
///
/// Writes `skate.toml`, a README, a `.gitignore`, the code in `src/`
/// with its tests, and for a web app, a stylesheet in `assets/`. The new
/// project passes `skate check` and `skate test` as it is, and `skate
/// serve` can serve a new web app. This command never replaces a file,
/// asks nothing, and runs no other program. If a `README.md` or
/// `.gitignore` is already there, the command leaves it as it is.
#[derive(Parser)]
#[command(
    name = "skate init",
    bin_name = "skate init",
    version,
    disable_help_flag = true,
    // The directory is required, with a message of its own when it's
    // missing (see `usage`), so clap is told it's optional.
    override_usage = "skate init <DIRECTORY> [OPTIONS]"
)]
struct Args {
    /// The directory to start the project in, created when it isn't
    /// there; `.` is the current one
    directory: Option<PathBuf>,

    /// What to start: `web`, a web app, or `library`, a package other
    /// projects add
    #[arg(long, value_enum, default_value_t = KindArg::Web)]
    kind: KindArg,

    /// The library's name, `@scope.name`: needed with `--kind library`
    #[arg(long, value_name = "@SCOPE.NAME")]
    name: Option<String>,

    #[command(flatten)]
    common: CommonArgs,
}

#[derive(clap::ValueEnum, Clone, Copy, PartialEq, Eq)]
enum KindArg {
    Web,
    Library,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    let (directory, kind) = match usage(&args) {
        Ok(found) => found,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::USAGE);
        }
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("error: couldn't read the current directory: {error}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    let request = Request {
        directory: &directory,
        kind: &kind,
        cwd: &cwd,
    };
    let plan = match skate_init::plan(request) {
        Ok(plan) => plan,
        Err(refusal) => {
            skate_cli::report(&[*refusal], &skate_diagnostics::Files::new(), &output);
            return ExitCode::from(exit::FAILURE);
        }
    };
    if let Err(failed) = skate_init::write(&plan) {
        let after = if failed.undone {
            "nothing was left behind"
        } else {
            "and some of what it had written couldn't be removed again"
        };
        let path = if directory == Path::new(".") {
            failed.path
        } else {
            directory.join(&failed.path)
        };
        eprintln!(
            "error: couldn't write {}: {}; {after}",
            path.display(),
            failed.error
        );
        return ExitCode::from(exit::FAILURE);
    }
    report(&directory, &kind, &plan, &output);
    ExitCode::from(exit::SUCCESS)
}

/// The directory and the kind, or the usage error to print: a mistake
/// in the command line, said in plain text, as clap says its own.
fn usage(args: &Args) -> Result<(PathBuf, Kind), String> {
    let example = |directory: &str| match &args.directory {
        Some(typed) => skate_init::shell_word(&typed.to_string_lossy()),
        None => directory.to_string(),
    };
    let kind = match (args.kind, &args.name) {
        (KindArg::Web, None) => Kind::Web,
        (KindArg::Library, Some(name)) => Kind::Library(name.clone()),
        (KindArg::Library, None) => {
            let directory = args.directory.as_deref().unwrap_or(Path::new("billing"));
            let directory_name = directory
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (name, _) = skate_init::suggested_name("", &directory_name);
            return Err(format!(
                "`--kind library` needs the library's name, as `--name @scope.name`\n  Add it, with your own scope in place of `acme`: `{}`.",
                skate_init::command(&example("billing"), &Kind::Library(name))
            ));
        }
        (KindArg::Web, Some(name)) => {
            return Err(format!(
                "`--name` names a library, and a web app has no name\n  Leave it out to start a web app (`skate init {0}`), or start a library: `skate init {0} --kind library --name {1}`.",
                example("guestbook"),
                skate_init::shell_word(name)
            ));
        }
    };
    let Some(directory) = args.directory.clone() else {
        let flags = match &kind {
            Kind::Web => String::new(),
            Kind::Library(name) => {
                format!(" --kind library --name {}", skate_init::shell_word(name))
            }
        };
        return Err(format!(
            "`skate init` needs the directory to start the project in\n  `skate init .{flags}` starts it in this directory; `skate init guestbook{flags}` creates `guestbook`."
        ));
    };
    Ok((directory, kind))
}

/// What was written, and what to run next: JSON on standard output, or
/// lines on standard error, as `skate build` says what it wrote.
fn report(directory: &Path, kind: &Kind, plan: &Plan, output: &Output) {
    let typed = directory.to_string_lossy();
    let shown = typed.trim_end_matches('/');
    let shown = if shown.is_empty() { "." } else { shown };
    let skate = skate_config::read_current_minor().to_string();
    if output.format == Format::Json {
        let project = skate_diagnostics::StartedProject {
            directory: shown,
            kind: kind.word(),
            name: kind.name(),
            skate: &skate,
            files: plan.files.iter().map(|file| file.path).collect(),
            left: plan.left.iter().map(|left| left.path).collect(),
        };
        println!(
            "{}",
            skate_diagnostics::render_json_project(&[], &skate_diagnostics::Files::new(), &project)
        );
        return;
    }
    if output.quiet {
        return;
    }
    let place = if shown == "." {
        "this directory".to_string()
    } else {
        shown.to_string()
    };
    let mut text = format!("created {} in {place}, on Skate {skate}\n", kind.describe());
    for file in &plan.files {
        text.push_str(&format!("  {}\n", file.path));
    }
    for left in &plan.left {
        if left.missing.is_empty() {
            text.push_str(&format!("left {} as it is\n", left.path));
        } else {
            text.push_str(&format!(
                "left {} as it is; add these lines so `skate build`'s output isn't committed:\n",
                left.path
            ));
            for line in &left.missing {
                text.push_str(&format!("  {line}\n"));
            }
        }
    }
    if let Some(separate) = &plan.separate {
        text.push_str(&format!("\nnote: {separate}\n"));
    }
    text.push_str("\nnext:\n");
    if shown != "." {
        text.push_str(&format!("  cd {}\n", skate_init::shell_word(shown)));
    }
    match kind {
        Kind::Web => {
            text.push_str("  skate serve --profile development    # http://127.0.0.1:8080\n");
            text.push_str("  skate test\n");
        }
        Kind::Library(_) => {
            text.push_str("  skate test\n");
            text.push_str("  skate check\n");
        }
    }
    eprint!("{text}");
}
