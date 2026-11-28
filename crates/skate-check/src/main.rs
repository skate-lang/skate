//! The `skate check` program: validates .sk8 files, lints them and
//! checks their layout, and with `--write` fixes and formats them. Given
//! a `.sk8r`, checks it as `skate serve` would before running it.

mod sources;
mod stage;
mod translations;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_config::SkateVersion;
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
///
/// Given a `.sk8r` that `skate build` wrote, checks it as `skate serve`
/// would before running it, and says what it is.
///
/// With `--translations`, also reports the program's translations:
/// `skate check --translations=all --locale fr --locale fr-CA`. A word
/// that isn't a file or a folder names an `addMessages` prefix to report
/// (`i18n/pages`), and without one every prefix is.
#[derive(Parser)]
#[command(
    name = "skate check",
    bin_name = "skate check",
    version,
    disable_help_flag = true
)]
struct Args {
    /// Files or directories to check (directories are searched for .sk8
    /// files), or `.sk8r` files; by default, the current directory, and
    /// so the project it belongs to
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

    /// Report the program's translations: `missing` (the default), each
    /// language's missing messages with the default's text and what
    /// each falls back to; `all`, each language's every message and
    /// where it comes from
    #[arg(
        long,
        value_name = "VIEW",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "missing"
    )]
    translations: Option<translations::View>,

    /// With `--translations`, a locale to report, by its tag (repeat for
    /// more; two or more side by side with `all`)
    #[arg(long = "locale", value_name = "TAG", requires = "translations")]
    locales: Vec<String>,

    /// With `--translations`, report only the messages whose key, as the
    /// `.mf2` file writes it, matches: `*` matches any characters, dots
    /// too (repeat for more)
    #[arg(long = "match", value_name = "PATTERN", requires = "translations")]
    patterns: Vec<String>,

    /// For a `.sk8r`, the most to unpack, as `[project] buildSize`
    /// writes it: `1GB`. Without it, 256MB, whatever size the file was
    /// built with; at most 4GB
    #[arg(long, value_name = "SIZE", value_parser = read_build_size)]
    build_size: Option<u64>,

    /// Moved to `skate build --emit`; refused with that fix.
    #[arg(long, value_name = "WHAT", hide = true)]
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
    if let Some(what) = &args.emit {
        let instead = if what == "ir" {
            "intermediate"
        } else {
            "listing"
        };
        return Err(format!(
            "`--emit` has moved to `skate build`, which writes it to a file: run `skate build --emit {instead}` (add `-o -` to print it)"
        ));
    }
    // With `--translations`, a word that names nothing on disk is a
    // prefix: `i18n/pages` names `i18n/pages.en.mf2` and the rest.
    let (prefixes, named): (Vec<PathBuf>, Vec<PathBuf>) = args
        .paths
        .iter()
        .cloned()
        .partition(|path| args.translations.is_some() && !path.exists());
    let named = if named.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        named
    };
    let prefixes: Vec<String> = prefixes
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    let (compiled, paths): (Vec<PathBuf>, Vec<PathBuf>) = named
        .into_iter()
        .partition(|path| path.extension().is_some_and(|e| e == "sk8r"));
    let mut status = exit::SUCCESS;
    if !compiled.is_empty() {
        if args.write {
            return Err(
                "`--write` changes source, and a `.sk8r` is rebuilt rather than edited: run `skate build` in its project".to_string(),
            );
        }
        let allowed = args.build_size.unwrap_or(skate_config::DEFAULT_BUILD_SIZE);
        for path in &compiled {
            if !check_compiled(path, allowed, output) {
                status = exit::FAILURE;
            }
        }
        if paths.is_empty() {
            return Ok(status);
        }
    } else if let Some(size) = args.build_size {
        return Err(format!(
            "`--build-size` says how much of a `.sk8r` to unpack, and none is named: name the file, `skate check app.sk8r --build-size {}`",
            skate_config::show_size(size)
        ));
    }
    let mut sources = Sources::read(&paths)?;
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
    let mut moved = None;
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
        moved = sources.moved_skate();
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
    let translations = match (args.translations, &validated.program) {
        (Some(view), Some((_, analysis))) => Some(translations::build(
            analysis,
            &validated.files,
            &translations::Options {
                view,
                locales: &args.locales,
                patterns: &args.patterns,
                prefixes: &prefixes,
            },
        )),
        (Some(_), None) => {
            return Err(
                "`--translations` reports a project's translations, and there's no skate.toml here"
                    .to_string(),
            );
        }
        (None, _) => None,
    };
    Ok(status.max(report(
        &diagnostics,
        &validated,
        output,
        wrote,
        moved,
        not_linted,
        translations.as_ref(),
    )))
}

/// `--build-size`: a size as `skate.toml` writes it, no more than any
/// `.sk8r` may hold.
fn read_build_size(text: &str) -> Result<u64, String> {
    let size = skate_config::parse_size(text)?;
    let largest = skate_config::LARGEST_BUILD_SIZE;
    if size > largest {
        return Err(format!(
            "a `.sk8r` holds at most {0}, so no file needs more: write `--build-size {0}` or less",
            skate_config::show_size(largest)
        ));
    }
    Ok(size)
}

/// Checks a `.sk8r` as `skate serve` would before running it: written
/// by this Skate, whole, its bytecode verifying and every native it
/// calls here. Prints what it is, or what's wrong; returns whether it
/// passed. It unpacks at most `allowed` bytes, whatever size the file
/// was built with: this is the look before the file is trusted.
fn check_compiled(path: &std::path::Path, allowed: u64, output: &Output) -> bool {
    use skate_config::{DEFAULT_BUILD_SIZE, show_size};
    use skate_program::ReadError;
    let name = path.display();
    // Whether the problems were printed already, as diagnostics.
    let mut reported = false;
    let checked = std::fs::read(path)
        .map_err(|error| format!("couldn't read {name}: {error}"))
        .and_then(|bytes| {
            skate_program::Compiled::from_bytes(&bytes, allowed).map_err(|error| match error {
                ReadError::LargerThanAllowed { declared, allowed } => {
                    let declared = show_size(declared);
                    let limit = if allowed == DEFAULT_BUILD_SIZE {
                        format!("the {} `skate check` unpacks unless told more", show_size(allowed))
                    } else {
                        format!("the {} `--build-size` allows", show_size(allowed))
                    };
                    format!(
                        "{name} was built with `buildSize = '{declared}'` and unpacks to more than {limit}; if you trust it that far, run `skate check {name} --build-size {declared}`"
                    )
                }
                error => format!("{name}: {error}"),
            })
        })
        .and_then(|compiled| {
            skate_program::validate(&compiled.code, &skate_std::natives())
                .map(|()| compiled)
                .map_err(|error| format!("{name}: {error}"))
        })
        .and_then(|compiled| {
            // The settings it will run under: read as a server reads them.
            let Some(config) = &compiled.config else {
                return Err(format!(
                    "{name} carries no `skate.toml`: build it again with `skate build`"
                ));
            };
            let read = skate_config::read_text(&config.text);
            if !read.diagnostics.is_empty() {
                skate_cli::report(&read.diagnostics, &read.files, output);
                reported = true;
                return Err(format!("{name}: the `skate.toml` built into it has errors"));
            }
            // Scripts are run by the file's name, from the folder holding it.
            let named = path
                .file_name()
                .map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned());
            let inspection = skate_program::inspect::inspect(&compiled, &read.config, &named);
            Ok((compiled, inspection))
        });
    match checked {
        Ok((compiled, inspection)) if output.format == Format::Json => {
            // The same document as any run, with what the file is beside
            // the (here empty) diagnostics.
            let summary = compiled.describe();
            let file = name.to_string();
            let skate_toml = compiled.config.as_ref().map_or("", |c| c.text.as_str());
            let program = skate_diagnostics::BuiltProgram {
                file: &file,
                summary: &summary,
                skate_toml,
                report: inspection.json(),
            };
            let files = skate_diagnostics::Files::new();
            println!(
                "{}",
                skate_diagnostics::render_json_program(&[], &files, &program)
            );
            true
        }
        Ok((compiled, inspection)) => {
            if output.format == Format::Human && !output.quiet {
                // Until the typed verifier: the bytecode's structure is
                // checked, not the types of the values flowing through it.
                eprintln!(
                    "{name}: {}: no problems found (structure only: types aren't checked yet)",
                    compiled.describe()
                );
                // What it is and may do, then the settings a server will
                // run it under, as they were built, to read or keep: the
                // report is what was asked for, so it's standard output.
                let shown = path
                    .file_name()
                    .map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned());
                println!();
                print!("{}", inspection.human(&shown));
                if let Some(config) = &compiled.config {
                    println!();
                    println!("The `skate.toml` built into {shown}, which it runs under:");
                    println!();
                    print!("{}", config.text);
                }
            }
            true
        }
        Err(message) => {
            // A tool reading the JSON still gets a document; a file that
            // can't be read has no diagnostics, and no `program`.
            if output.format == Format::Json && !reported {
                skate_cli::report(&[], &skate_diagnostics::Files::new(), output);
            }
            eprintln!("error: {message}");
            false
        }
    }
}

/// Prints the problems and a summary; returns the exit code. Errors and
/// warnings fail the run, notices don't.
fn report(
    diagnostics: &[Diagnostic],
    validated: &Validated,
    output: &Output,
    wrote: Option<(usize, usize, usize)>,
    moved: Option<(SkateVersion, SkateVersion)>,
    not_linted: Option<&str>,
    translations: Option<&translations::Report>,
) -> u8 {
    let count = |level: Level| diagnostics.iter().filter(|d| d.level == level).count();
    let (errors, warnings, notices) = (
        count(Level::Error),
        count(Level::Warning),
        count(Level::Notice),
    );
    match translations {
        // The report is the document's `translations`, beside the
        // diagnostics.
        Some(report) if output.format == Format::Json => println!(
            "{}",
            skate_diagnostics::render_json_translations(
                diagnostics,
                &validated.files,
                &report.json
            )
        ),
        _ if output.format == Format::Json || !diagnostics.is_empty() => {
            skate_cli::report(diagnostics, &validated.files, output);
        }
        _ => {}
    }
    // What was asked for goes to standard output, the problems to
    // standard error.
    if let Some(report) = translations
        && output.format == Format::Human
    {
        print!("{}", report.human);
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
        // Said on its own line, not only counted: a new version may read
        // code that still checks differently, and only its notes say how.
        if let Some((from, to)) = moved {
            eprintln!(
                "moved the project from Skate {from} to Skate {to} in {}: read Skate {to}'s entry in CHANGELOG.md before running it, since code that still checks may behave differently",
                skate_config::FILE_NAME
            );
            // The refusal that said what the move needs by hand was fixed,
            // so it isn't shown: say it here instead.
            for change in skate_config::changes(from, to) {
                eprintln!("{} Now {}.", change.what, change.fix);
            }
        }
        let mut line = summary(validated.ids.len(), errors, warnings, notices);
        if let Some(why) = validated.refused {
            line.push_str(&format!(" (code not checked: {why})"));
        } else if validated.program.is_none() {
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
