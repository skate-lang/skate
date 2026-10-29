//! The `skate fix` program: applies mechanical fixes suggested by
//! diagnostics.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_diagnostics::{Applicability, Diagnostic, Level};
use skate_semantics::{Program, Project};

/// Apply the mechanical, meaning-preserving fixes that diagnostics suggest
///
/// Only fixes marked as safe to apply automatically are made (adding a
/// missing `;`, `const` → `constant`, adding an import that only one file
/// offers, …). Anything that needs a decision is left for you; `skate
/// check` shows those with their suggested code.
#[derive(Parser)]
#[command(name = "skate fix", bin_name = "skate fix", version)]
struct Args {
    /// Files or directories to fix (directories are searched for .sk8
    /// files)
    #[arg(required = true)]
    paths: Vec<PathBuf>,

    /// Show what would change without changing anything
    #[arg(long)]
    dry_run: bool,

    #[command(flatten)]
    common: CommonArgs,
}

/// How many times to re-check after fixing, since one fix (a `;`) can
/// make another possible (an import).
const MAX_ROUNDS: usize = 5;

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    let files = match skate_cli::sk8_files(&args.paths) {
        Ok(files) => files,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    let mut texts: BTreeMap<PathBuf, String> = BTreeMap::new();
    for path in &files {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                texts.insert(path.clone(), text);
            }
            Err(error) => {
                eprintln!("error: couldn't read {}: {error}", path.display());
                return ExitCode::from(exit::FAILURE);
            }
        }
    }
    let originals = texts.clone();
    let project = args
        .paths
        .first()
        .and_then(|path| Project::discover(path).ok().flatten());

    let mut fixed = 0;
    for _ in 0..MAX_ROUNDS {
        let round = fix_round(&mut texts, project.as_ref());
        if round == 0 {
            break;
        }
        fixed += round;
    }

    let changed: Vec<&PathBuf> = texts
        .iter()
        .filter(|(path, text)| originals[*path] != **text)
        .map(|(path, _)| path)
        .collect();

    if args.dry_run {
        for path in &changed {
            print!("{}", diff(path, &originals[*path], &texts[*path]));
        }
    } else {
        for path in &changed {
            if let Err(error) = std::fs::write(path, &texts[*path]) {
                eprintln!("error: couldn't write {}: {error}", path.display());
                return ExitCode::from(exit::FAILURE);
            }
        }
    }

    let remaining = remaining_problems(&texts, project.as_ref());
    if output.format == Format::Human && !output.quiet {
        let verb = if args.dry_run { "would fix" } else { "fixed" };
        let mut line = format!(
            "{verb} {} in {}",
            plural(fixed, "problem"),
            plural(changed.len(), "file")
        );
        if remaining > 0 {
            line.push_str(&format!(
                "; {} need a decision (`skate check` and `skate lint` show them)",
                plural(remaining, "problem")
            ));
        }
        eprintln!("{line}");
    }
    ExitCode::from(exit::SUCCESS)
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// The diagnostics for the files being fixed: syntax errors, plus name
/// problems when they're part of a project.
fn diagnostics(
    texts: &BTreeMap<PathBuf, String>,
    project: Option<&Project>,
) -> Vec<(PathBuf, Diagnostic)> {
    let mut found = Vec::new();
    if let Some(project) = project
        && let Ok(mut program) = Program::load(project)
    {
        // Use the texts being fixed, not what's on disk.
        let wanted: HashSet<PathBuf> = texts.keys().filter_map(|p| p.canonicalize().ok()).collect();
        let mut by_file = BTreeMap::new();
        for info in program.infos.clone() {
            if info.is_std {
                continue;
            }
            let path = project.root.join(&program.files.get(info.id).name);
            let canonical = path.canonicalize().unwrap_or(path);
            if let Some((original, text)) = texts
                .iter()
                .find(|(p, _)| p.canonicalize().ok().as_ref() == Some(&canonical))
            {
                by_file.insert(info.id, (original.clone(), text.clone()));
            }
        }
        program = reload(program, &by_file);
        let analysis = skate_semantics::analyze(&program);
        // Lints read a valid program, as `skate lint` does.
        let valid = !analysis.diagnostics.iter().any(|d| d.level == Level::Error)
            && by_file
                .values()
                .all(|(_, text)| skate_syntax::parse(text).errors().is_empty());
        let lints = if valid {
            skate_lint::lint(&program, &analysis)
        } else {
            Vec::new()
        };
        for (id, (path, text)) in &by_file {
            if !wanted.contains(&path.canonicalize().unwrap_or(path.clone())) {
                continue;
            }
            for diagnostic in skate_syntax::parse(text).to_diagnostics(*id) {
                found.push((path.clone(), diagnostic));
            }
            for diagnostic in analysis
                .diagnostics
                .iter()
                .chain(&lints)
                .filter(|d| d.primary_span().is_some_and(|span| span.file == *id))
            {
                found.push((path.clone(), diagnostic.clone()));
            }
        }
        return found;
    }
    let mut files = skate_diagnostics::Files::new();
    for (path, text) in texts {
        let id = files.add(path.display().to_string(), text.as_str());
        for diagnostic in skate_syntax::parse(text).to_diagnostics(id) {
            found.push((path.clone(), diagnostic));
        }
    }
    found
}

/// A program with some files' texts replaced.
fn reload(
    program: Program,
    replacements: &BTreeMap<skate_diagnostics::FileId, (PathBuf, String)>,
) -> Program {
    let mut fresh = Program::new();
    for info in program.infos.iter().filter(|info| !info.is_std) {
        let file = program.files.get(info.id);
        let text = replacements
            .get(&info.id)
            .map_or(file.text.clone(), |(_, text)| text.clone());
        let id = fresh.add_file(&info.module, &file.name, text);
        if program.entrypoint == Some(info.id) {
            fresh.entrypoint = Some(id);
        }
    }
    fresh
}

/// Applies one round of mechanical fixes; returns how many diagnostics
/// were fixed.
fn fix_round(texts: &mut BTreeMap<PathBuf, String>, project: Option<&Project>) -> usize {
    let mut edits: BTreeMap<PathBuf, Vec<(usize, usize, String)>> = BTreeMap::new();
    let mut fixed = 0;
    for (path, diagnostic) in diagnostics(texts, project) {
        let Some(help) = diagnostic
            .help
            .iter()
            .find(|help| help.applicability == Applicability::Mechanical && !help.edits.is_empty())
        else {
            continue;
        };
        let list = edits.entry(path).or_default();
        let new: Vec<(usize, usize, String)> = help
            .edits
            .iter()
            .map(|edit| (edit.span.start, edit.span.end, edit.replacement.clone()))
            .collect();
        // Skip a fix that overlaps one already chosen (the next round will
        // reconsider it); identical edits count once.
        let overlaps = new.iter().any(|(start, end, text)| {
            list.iter()
                .any(|(s, e, t)| (s, e, t) != (start, end, text) && start < e && s < end)
        });
        if overlaps {
            continue;
        }
        for edit in new {
            if !list.contains(&edit) {
                list.push(edit);
            }
        }
        fixed += 1;
    }
    for (path, mut list) in edits {
        list.sort_by_key(|(start, end, _)| (*start, *end));
        let text = texts.get_mut(&path).expect("text for every fixed file");
        for (start, end, replacement) in list.into_iter().rev() {
            text.replace_range(start..end, &replacement);
        }
    }
    fixed
}

/// Errors and warnings left after fixing.
fn remaining_problems(texts: &BTreeMap<PathBuf, String>, project: Option<&Project>) -> usize {
    diagnostics(texts, project)
        .iter()
        .filter(|(_, d)| d.level != Level::Notice)
        .count()
}

/// A simple line diff, enough to review what `skate fix` would do.
fn diff(path: &Path, before: &str, after: &str) -> String {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let mut out = format!("--- {}\n+++ {}\n", path.display(), path.display());
    // Longest common subsequence over lines.
    let (n, m) = (old.len(), new.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] > lcs[i + 1][j]) {
            out.push_str(&format!("+{}\n", new[j]));
            j += 1;
        } else {
            out.push_str(&format!("-{}\n", old[i]));
            i += 1;
        }
    }
    out
}
