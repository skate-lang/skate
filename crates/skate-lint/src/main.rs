//! The `skate lint` program: reports warnings and notices about valid
//! code.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_diagnostics::{Diagnostic, Level};
use skate_semantics::{Program, Project};

/// Report code that's valid but probably wrong (warnings), and hints
/// (notices)
///
/// Lints read the whole project, so the paths must be inside one (a
/// directory with a `skate.toml`), and it must have no errors: run
/// `skate check` first. Allow a warning where it's intended with a
/// comment naming its code and why: `// allow L0002: kept for the tests`.
#[derive(Parser)]
#[command(name = "skate lint", bin_name = "skate lint", version)]
struct Args {
    /// Files or directories to lint (directories are searched for .sk8
    /// files)
    #[arg(required = true)]
    paths: Vec<PathBuf>,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    match run(&args.paths, &output) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::FAILURE)
        }
    }
}

fn run(paths: &[PathBuf], output: &Output) -> Result<u8, String> {
    let project = find_project(paths)?;
    let requested: HashSet<PathBuf> = skate_cli::sk8_files(paths)?
        .into_iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    let program = Program::load(&project)?;
    let wanted: HashSet<_> = program
        .infos
        .iter()
        .filter(|info| !info.is_std)
        .filter(|info| {
            let path = project.root.join(&program.files.get(info.id).name);
            requested.contains(&path.canonicalize().unwrap_or(path))
        })
        .map(|info| info.id)
        .collect();
    let in_wanted = |d: &Diagnostic| d.primary_span().is_some_and(|s| wanted.contains(&s.file));

    // Lints read a valid program: errors anywhere come first.
    let syntax = program.infos.iter().flat_map(|info| {
        skate_syntax::parse(&program.files.get(info.id).text).to_diagnostics(info.id)
    });
    let analysis = skate_semantics::analyze(&program);
    let errors: Vec<Diagnostic> = syntax
        .chain(analysis.diagnostics.iter().cloned())
        .filter(|d| d.level == Level::Error)
        .collect();
    if !errors.is_empty() {
        skate_cli::report(&errors, &program.files, output);
        if output.format == Format::Human && !output.quiet {
            eprintln!(
                "the project has errors, so it wasn't linted: fix them first (`skate check` lists them)"
            );
        }
        return Ok(exit::FAILURE);
    }

    let found: Vec<Diagnostic> = skate_lint::lint(&program, &analysis)
        .into_iter()
        .filter(in_wanted)
        .collect();
    if output.format == Format::Json || !found.is_empty() {
        skate_cli::report(&found, &program.files, output);
    }
    let count = |level: Level| found.iter().filter(|d| d.level == level).count();
    let (warnings, notices) = (count(Level::Warning), count(Level::Notice));
    if output.format == Format::Human && !output.quiet {
        eprintln!("{}", summary(wanted.len(), warnings, notices));
    }
    Ok(if warnings > 0 {
        exit::FAILURE
    } else {
        exit::SUCCESS
    })
}

/// The project the paths belong to: lints need one.
fn find_project(paths: &[PathBuf]) -> Result<Project, String> {
    let mut found: Option<Project> = None;
    for path in paths {
        let Some(project) = Project::discover(path)? else {
            return Err(format!(
                "{} isn't in a Skate project (no skate.toml above it): lints read a whole project",
                path.display()
            ));
        };
        if found.as_ref().is_some_and(|f| f.root != project.root) {
            return Err(
                "these paths belong to different projects; lint each project separately".into(),
            );
        }
        found = Some(project);
    }
    found.ok_or_else(|| "no paths given".into())
}

fn summary(files: usize, warnings: usize, notices: usize) -> String {
    let plural = |n: usize, word: &str| {
        if n == 1 {
            format!("1 {word}")
        } else {
            format!("{n} {word}s")
        }
    };
    let linted = format!("linted {}", plural(files, "file"));
    match (warnings, notices) {
        (0, 0) => format!("{linted}: no problems found"),
        (w, 0) => format!("{linted}: {}", plural(w, "warning")),
        (0, n) => format!("{linted}: {}", plural(n, "notice")),
        (w, n) => format!(
            "{linted}: {}, {}",
            plural(w, "warning"),
            plural(n, "notice")
        ),
    }
}
