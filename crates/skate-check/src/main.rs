//! The `skate check` program: validates .sk8 files, lints them and
//! checks their layout, and with `--write` fixes and formats them.

mod sources;
mod stage;

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_diagnostics::{Diagnostic, Level};

use sources::Sources;
use stage::lint::Linted;
use stage::validate::Validated;

/// Report problems in .sk8 files: errors, lints and layout
///
/// Inside a project (a directory with a `skate.toml`), the whole project
/// is analysed and names are checked across files; files outside any
/// project are checked for syntax and layout only. Nothing is changed
/// unless you pass
/// `--write`, which applies the safe fixes and formats the files, then
/// reports what's left. Allow a lint where it's intended with a comment
/// naming its code and why: `// allow L0002: kept for the tests`.
#[derive(Parser)]
#[command(
    name = "skate check",
    bin_name = "skate check",
    version,
    disable_help_flag = true
)]
struct Args {
    /// Files or directories to check (directories are searched for .sk8
    /// files); by default, the current directory, and so the project it
    /// belongs to
    #[arg(default_value = ".")]
    paths: Vec<PathBuf>,

    /// Apply the safe fixes and format the files, then report what's left
    #[arg(long)]
    write: bool,

    /// Don't run the lints, or apply their fixes under `--write`
    #[arg(long)]
    no_lint: bool,

    /// With `--write`, only format: don't apply the safe fixes
    #[arg(long)]
    no_fix: bool,

    /// Don't check or change the layout
    #[arg(long)]
    no_format: bool,

    /// Also print what the checker produces: `ir` prints the typed IR of
    /// the checked files, `bytecode` the instructions they compile to
    #[arg(long, value_name = "WHAT", value_parser = ["ir", "bytecode"])]
    emit: Option<String>,

    #[command(flatten)]
    common: CommonArgs,
}

/// How many times to fix and re-validate, since one fix (a `;`) can make
/// another possible (an import).
const MAX_ROUNDS: usize = 5;

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    match run(&args, &output) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::FAILURE)
        }
    }
}

fn run(args: &Args, output: &Output) -> Result<u8, String> {
    let mut sources = Sources::read(&args.paths)?;
    // Nothing checked is never a pass. It read as one -- "checked 0
    // files: no problems found" -- for a path with no `.sk8` under it,
    // which is a false negative to build a conclusion on.
    if sources.texts.is_empty() {
        let named: Vec<String> = args.paths.iter().map(|p| p.display().to_string()).collect();
        return Err(format!(
            "no `.sk8` files to check under {}",
            named.join(", ")
        ));
    }

    // With `--write`: validate and lint find the fixes and fix applies
    // them, in rounds, then format lays the files out. All of it happens
    // in memory, and the files are saved once at the end. Then, with or
    // without `--write`, validate, lint and format check what's there,
    // and that is the report.
    let mut wrote = None;
    if args.write {
        let mut fixed = 0;
        if !args.no_fix {
            for _ in 0..MAX_ROUNDS {
                let validated = stage::validate::run(&sources)?;
                let mut found = validated.diagnostics.clone();
                if !args.no_lint
                    && let Linted::Ran(lints) = stage::lint::run(&validated)
                {
                    found.extend(lints);
                }
                let round = stage::fix::run(&mut sources, &validated, &found);
                if round == 0 {
                    break;
                }
                fixed += round;
            }
        }
        let formatted = if args.no_format {
            0
        } else {
            stage::format::write(&mut sources)
        };
        wrote = Some((fixed, formatted, sources.save()?));
    }

    let validated = stage::validate::run(&sources)?;
    let mut diagnostics = validated.diagnostics.clone();
    let mut not_linted = None;
    if !args.no_lint {
        match stage::lint::run(&validated) {
            Linted::Ran(lints) => diagnostics.extend(lints),
            Linted::NotRun(why) => not_linted = Some(why),
        }
    }
    if !args.no_format {
        diagnostics.extend(stage::format::check(&sources, &validated));
    }
    diagnostics.sort_by_key(|d| d.primary_span().map(|s| (s.file, s.start)));
    emit(args.emit.as_deref(), &validated);
    Ok(report(&diagnostics, &validated, output, wrote, not_linted))
}

/// `--emit`: the typed IR or the bytecode of the requested files.
fn emit(what: Option<&str>, validated: &Validated) {
    let (Some(what), Some((program, analysis))) = (what, &validated.program) else {
        return;
    };
    let wanted: HashSet<_> = validated.ids.values().copied().collect();
    if what == "bytecode" {
        let code = skate_compile::compile(program, analysis, &skate_compile::Options::default());
        let names: HashSet<&str> = wanted
            .iter()
            .map(|&file| program.files.get(file).name.as_str())
            .collect();
        print!(
            "{}",
            skate_bytecode::disassemble_files(&code, &|file| {
                names.contains(code.files[file as usize].as_str())
            })
        );
    }
    if what == "ir" {
        print!(
            "{}",
            skate_semantics::ir::pretty_files(&analysis.module, &analysis.types, &|file| {
                wanted.contains(&file)
            })
        );
    }
}

/// Prints the problems and a summary; returns the exit code. Errors and
/// warnings fail the run, notices don't.
fn report(
    diagnostics: &[Diagnostic],
    validated: &Validated,
    output: &Output,
    wrote: Option<(usize, usize, usize)>,
    not_linted: Option<&str>,
) -> u8 {
    let count = |level: Level| diagnostics.iter().filter(|d| d.level == level).count();
    let (errors, warnings, notices) = (
        count(Level::Error),
        count(Level::Warning),
        count(Level::Notice),
    );
    if output.format == Format::Json || !diagnostics.is_empty() {
        skate_cli::report(diagnostics, &validated.files, output);
    }
    if output.format == Format::Human && !output.quiet {
        if let Some((fixed, formatted, written)) = wrote {
            eprintln!(
                "fixed {}, formatted {}: wrote {}",
                plural(fixed, "problem"),
                plural(formatted, "file"),
                plural(written, "file")
            );
        }
        let mut line = summary(validated.ids.len(), errors, warnings, notices);
        if validated.program.is_none() {
            line.push_str(" (syntax only: no skate.toml found, so names weren't checked)");
        } else if let Some(why) = not_linted {
            line.push_str(&format!(" (not linted: {why})"));
        }
        eprintln!("{line}");
    }
    if errors > 0 || warnings > 0 {
        exit::FAILURE
    } else {
        exit::SUCCESS
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

fn summary(files: usize, errors: usize, warnings: usize, notices: usize) -> String {
    let mut found = Vec::new();
    for (n, word) in [
        (errors, "error"),
        (warnings, "warning"),
        (notices, "notice"),
    ] {
        if n > 0 {
            found.push(plural(n, word));
        }
    }
    let checked = format!("checked {}", plural(files, "file"));
    if found.is_empty() {
        format!("{checked}: no problems found")
    } else {
        format!("{checked}: {}", found.join(", "))
    }
}
