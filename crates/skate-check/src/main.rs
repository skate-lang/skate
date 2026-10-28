//! The `skate check` program: reports errors in .sk8 files.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_diagnostics::{Diagnostic, Files, Level};

/// Report errors in .sk8 files
#[derive(Parser)]
#[command(name = "skate check", bin_name = "skate check", version)]
struct Args {
    /// Files or directories to check (directories are searched for .sk8
    /// files)
    #[arg(required = true)]
    paths: Vec<PathBuf>,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);

    let paths = match skate_cli::sk8_files(&args.paths) {
        Ok(paths) => paths,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };

    let mut files = Files::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for path in &paths {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("error: couldn't read {}: {error}", path.display());
                return ExitCode::from(exit::FAILURE);
            }
        };
        let parse = skate_syntax::parse(&text);
        let file = files.add(path.display().to_string(), text);
        diagnostics.extend(parse.to_diagnostics(file));
    }

    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.level == Level::Error)
        .count();
    let warnings = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.level == Level::Warning)
        .count();

    if output.format == Format::Json || !diagnostics.is_empty() {
        skate_cli::report(&diagnostics, &files, &output);
    }
    if output.format == Format::Human && !output.quiet {
        eprintln!("{}", summary(paths.len(), errors, warnings));
    }

    if errors > 0 {
        ExitCode::from(exit::FAILURE)
    } else {
        ExitCode::from(exit::SUCCESS)
    }
}

fn summary(files: usize, errors: usize, warnings: usize) -> String {
    let plural = |n: usize, word: &str| {
        if n == 1 {
            format!("1 {word}")
        } else {
            format!("{n} {word}s")
        }
    };
    let checked = format!("checked {}", plural(files, "file"));
    match (errors, warnings) {
        (0, 0) => format!("{checked}: no problems found"),
        (0, w) => format!("{checked}: {}", plural(w, "warning")),
        (e, 0) => format!("{checked}: {}", plural(e, "error")),
        (e, w) => format!(
            "{checked}: {}, {}",
            plural(e, "error"),
            plural(w, "warning")
        ),
    }
}
