//! The `skate fmt` program: formats .sk8 files canonically.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_diagnostics::{Diagnostic, Files};

/// Format .sk8 files in the one canonical Skate style
///
/// Files are rewritten in place. Files with syntax errors are reported and
/// left alone. Use `-` to format standard input to standard output.
#[derive(Parser)]
#[command(name = "skate fmt", bin_name = "skate fmt", version)]
struct Args {
    /// Files or directories to format (directories are searched for .sk8
    /// files), or `-` for standard input
    #[arg(required = true)]
    paths: Vec<PathBuf>,

    /// Don't change anything; list the files that aren't formatted and
    /// fail if there are any
    #[arg(long)]
    check: bool,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    if args.paths.len() == 1 && args.paths[0].as_os_str() == "-" {
        return format_stdin(&output);
    }

    let paths = match skate_cli::sk8_files(&args.paths) {
        Ok(paths) => paths,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };

    let mut files = Files::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut changed: Vec<PathBuf> = Vec::new();
    for path in &paths {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("error: couldn't read {}: {error}", path.display());
                return ExitCode::from(exit::FAILURE);
            }
        };
        match skate_format::format(&text) {
            Ok(formatted) if formatted == text => {}
            Ok(formatted) => {
                if !args.check {
                    if let Err(error) = std::fs::write(path, formatted) {
                        eprintln!("error: couldn't write {}: {error}", path.display());
                        return ExitCode::from(exit::FAILURE);
                    }
                }
                changed.push(path.clone());
            }
            Err(errors) => {
                let file = files.add(path.display().to_string(), text);
                diagnostics.extend(errors.iter().map(|error| error.to_diagnostic(file)));
            }
        }
    }

    if output.format == Format::Json || !diagnostics.is_empty() {
        skate_cli::report(&diagnostics, &files, &output);
    }
    if output.format == Format::Human {
        if args.check {
            for path in &changed {
                eprintln!("not formatted: {}", path.display());
            }
        }
        if !output.quiet {
            eprintln!("{}", summary(paths.len(), changed.len(), args.check));
        }
    }
    if !diagnostics.is_empty() {
        if output.format == Format::Human && !output.quiet {
            eprintln!("files with syntax errors were left unchanged");
        }
        return ExitCode::from(exit::FAILURE);
    }
    if args.check && !changed.is_empty() {
        return ExitCode::from(exit::FAILURE);
    }
    ExitCode::from(exit::SUCCESS)
}

fn summary(total: usize, changed: usize, check: bool) -> String {
    let files = |n: usize| {
        if n == 1 {
            "1 file".to_string()
        } else {
            format!("{n} files")
        }
    };
    match (check, changed) {
        (_, 0) => format!("{} already formatted", files(total)),
        (true, n) => format!("{} of {} not formatted", files(n), total),
        (false, n) => format!("formatted {} ({} unchanged)", files(n), total - n),
    }
}

fn format_stdin(output: &Output) -> ExitCode {
    let mut text = String::new();
    if let Err(error) = std::io::stdin().read_to_string(&mut text) {
        eprintln!("error: couldn't read standard input: {error}");
        return ExitCode::from(exit::FAILURE);
    }
    match skate_format::format(&text) {
        Ok(formatted) => {
            let mut stdout = std::io::stdout();
            if stdout.write_all(formatted.as_bytes()).is_err() {
                return ExitCode::from(exit::FAILURE);
            }
            ExitCode::from(exit::SUCCESS)
        }
        Err(errors) => {
            let mut files = Files::new();
            let file = files.add("<stdin>", text);
            let diagnostics: Vec<Diagnostic> = errors
                .iter()
                .map(|error| error.to_diagnostic(file))
                .collect();
            skate_cli::report(&diagnostics, &files, output);
            ExitCode::from(exit::FAILURE)
        }
    }
}
