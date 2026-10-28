//! The `skate check` program: reports errors in .sk8 files.

use std::path::{Path, PathBuf};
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

    let mut paths = Vec::new();
    for path in &args.paths {
        match source_files(path) {
            Ok(found) => paths.extend(found),
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::from(exit::FAILURE);
            }
        }
    }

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

/// The files to check: the path itself if it's a file (whatever its
/// extension), or every `.sk8` file under it, skipping hidden directories
/// and `target`. Sorted, so output is stable.
fn source_files(path: &Path) -> Result<Vec<PathBuf>, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
    if metadata.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let mut found = Vec::new();
    collect(path, &mut found)?;
    found.sort();
    Ok(found)
}

fn collect(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" {
                collect(&path, found)?;
            }
        } else if path.extension().is_some_and(|extension| extension == "sk8") {
            found.push(path);
        }
    }
    Ok(())
}
