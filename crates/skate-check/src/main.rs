//! The `skate check` program: reports errors in .sk8 files.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_diagnostics::{Diagnostic, Files, Level};
use skate_semantics::{Program, Project};

/// Report errors in .sk8 files
///
/// Inside a project (a directory with a `skate.toml`), the whole project
/// is analysed and names are checked across files. Files outside any
/// project only get a syntax check.
#[derive(Parser)]
#[command(name = "skate check", bin_name = "skate check", version)]
struct Args {
    /// Files or directories to check (directories are searched for .sk8
    /// files)
    #[arg(required = true)]
    paths: Vec<PathBuf>,

    /// Also print what the checker produces: `ir` prints the typed IR of
    /// the checked files, `bytecode` the instructions they compile to
    #[arg(long, value_name = "WHAT", value_parser = ["ir", "bytecode"])]
    emit: Option<String>,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    let result = match find_project(&args.paths) {
        Ok(Some(project)) => check_project(&project, &args.paths, args.emit.as_deref()),
        Ok(None) => check_files(&args.paths),
        Err(message) => Err(message),
    };
    let checked = match result {
        Ok(checked) => checked,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    // Nothing checked is never a pass. It read as one -- "checked 0
    // files: no problems found" -- for a path with no `.sk8` under it,
    // which is a false negative to build a conclusion on.
    if checked.file_count == 0 {
        let named: Vec<String> = args
            .paths
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        eprintln!("error: no `.sk8` files to check under {}", named.join(", "));
        return ExitCode::from(exit::FAILURE);
    }

    let count = |level: Level| {
        checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.level == level)
            .count()
    };
    let (errors, warnings) = (count(Level::Error), count(Level::Warning));

    if output.format == Format::Json || !checked.diagnostics.is_empty() {
        skate_cli::report(&checked.diagnostics, &checked.files, &output);
    }
    if output.format == Format::Human && !output.quiet {
        let mut line = summary(checked.file_count, errors, warnings);
        if !checked.names_checked {
            line.push_str(" (syntax only: no skate.toml found, so names weren't checked)");
        }
        eprintln!("{line}");
    }
    if errors > 0 {
        ExitCode::from(exit::FAILURE)
    } else {
        ExitCode::from(exit::SUCCESS)
    }
}

struct Checked {
    files: Files,
    diagnostics: Vec<Diagnostic>,
    file_count: usize,
    names_checked: bool,
}

/// The project the paths belong to, if any. All paths must belong to the
/// same project (or none).
fn find_project(paths: &[PathBuf]) -> Result<Option<Project>, String> {
    let mut found: Option<Project> = None;
    for (i, path) in paths.iter().enumerate() {
        let project = Project::discover(path)?;
        let same = match (&found, &project) {
            (Some(a), Some(b)) => a.root == b.root,
            (None, None) => true,
            _ => false,
        };
        if i > 0 && !same {
            return Err(
                "these paths belong to different projects; check each project separately".into(),
            );
        }
        found = project;
    }
    Ok(found)
}

/// Analyses the whole project, reporting problems in the requested files.
fn check_project(
    project: &Project,
    paths: &[PathBuf],
    emit: Option<&str>,
) -> Result<Checked, String> {
    let requested: HashSet<PathBuf> = skate_cli::sk8_files(paths)?
        .into_iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    let program = Program::load(project)?;
    let analysis = skate_semantics::analyze(&program);
    let mut diagnostics = Vec::new();
    let mut file_count = 0;
    let mut wanted = HashSet::new();
    for info in program.infos.iter().filter(|info| !info.is_std) {
        let path = project.root.join(&program.files.get(info.id).name);
        if !requested.contains(&path.canonicalize().unwrap_or(path)) {
            continue;
        }
        file_count += 1;
        wanted.insert(info.id);
        let parse = skate_syntax::parse(&program.files.get(info.id).text);
        diagnostics.extend(parse.to_diagnostics(info.id));
    }
    if emit == Some("bytecode") {
        let code = skate_compile::compile(&program, &analysis, &skate_compile::Options::default());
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
    if emit == Some("ir") {
        print!(
            "{}",
            skate_semantics::ir::pretty_files(&analysis.module, &analysis.types, &|file| {
                wanted.contains(&file)
            })
        );
    }
    diagnostics.extend(analysis.diagnostics.into_iter().filter(|diagnostic| {
        diagnostic
            .primary_span()
            .is_some_and(|span| wanted.contains(&span.file))
    }));
    // The project's settings are checked with its code.
    let mut files = program.files;
    let config = project.root.join(skate_config::FILE_NAME);
    if let Ok(text) = std::fs::read_to_string(&config) {
        let file = files.add(skate_config::FILE_NAME, text.clone());
        diagnostics.extend(skate_config::parse(&text, file).1);
    }
    diagnostics.sort_by_key(|diagnostic| diagnostic.primary_span().map(|s| (s.file, s.start)));
    Ok(Checked {
        files,
        diagnostics,
        file_count,
        names_checked: true,
    })
}

/// Files outside any project: syntax only.
fn check_files(paths: &[PathBuf]) -> Result<Checked, String> {
    let paths = skate_cli::sk8_files(paths)?;
    let mut files = Files::new();
    let mut diagnostics = Vec::new();
    for path in &paths {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
        let parse = skate_syntax::parse(&text);
        let file = files.add(path.display().to_string(), text);
        diagnostics.extend(parse.to_diagnostics(file));
    }
    Ok(Checked {
        files,
        diagnostics,
        file_count: paths.len(),
        names_checked: false,
    })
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
