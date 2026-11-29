//! The standard library is analysed once per process and kept, and each
//! program carries on from it (`skate_semantics::analyze`). That is only
//! sound if carrying on gives exactly what analysing the program's own
//! standard library again would, so every program in the repository is
//! analysed both ways here and the two results compared whole: every
//! diagnostic, lint, definition, resolution, type, function and doc
//! item, ids and all. A difference is a bug in what's kept, never a
//! snapshot to bless.

use std::path::PathBuf;

use skate_semantics::{Program, Project, analyze, analyze_uncached};

/// Every program the repository has: each project under `corpus/` and
/// `examples/`, and each loose `.sk8` file under `corpus/` as a project
/// of one file. Rejections included: an error is something the kept
/// analysis has to get right too.
fn list_programs() -> Vec<(String, Program)> {
    let root = skate_conformance::root();
    let mut found = Vec::new();
    for corpus in ["corpus", "examples"] {
        for folder in skate_conformance::list_case_folders(&root.join(corpus)) {
            let name = folder.strip_prefix(&root).unwrap().display().to_string();
            let project = Project::load_case(&folder).unwrap_or_else(|e| panic!("{name}: {e}"));
            // A project whose files can't be read is one no check runs.
            let Ok(program) = Program::load(&project) else {
                continue;
            };
            found.push((name, program));
        }
    }
    let mut stack = vec![root.join("corpus")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path: PathBuf = entry.path();
            if path.is_dir() {
                // A project's files were read with it.
                if !path.join("skate.toml").is_file() && !path.join("src/index.sk8").is_file() {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "sk8") {
                let mut program = Program::new();
                let text = std::fs::read_to_string(&path).unwrap();
                program.add_file("index", "src/index.sk8", text);
                found.push((
                    path.strip_prefix(&root).unwrap().display().to_string(),
                    program,
                ));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// The first line where two texts differ, with a few lines around it.
fn show_difference(kept: &str, fresh: &str) -> String {
    let kept: Vec<&str> = kept.lines().collect();
    let fresh: Vec<&str> = fresh.lines().collect();
    let at = kept
        .iter()
        .zip(&fresh)
        .position(|(a, b)| a != b)
        .unwrap_or(kept.len().min(fresh.len()));
    let from = at.saturating_sub(5);
    let around =
        |lines: &[&str]| lines[from.min(lines.len())..(at + 5).min(lines.len())].join("\n");
    format!(
        "at line {}:\n--- kept\n{}\n--- fresh\n{}",
        at + 1,
        around(&kept),
        around(&fresh)
    )
}

#[test]
fn every_program_analyses_the_same_with_the_standard_library_kept() {
    let programs = list_programs();
    assert!(
        programs.len() > 500,
        "found only {} programs",
        programs.len()
    );
    let results = skate_conformance::run_on_every_core(&programs, |(name, program)| {
        let kept = analyze(program).fingerprint();
        let fresh = analyze_uncached(program).fingerprint();
        if kept.0 != fresh.0 {
            return Err(format!("{name}: {}", show_difference(&kept.0, &fresh.0)));
        }
        if kept.1 != fresh.1 {
            return Err(format!(
                "{name}, ids: {}",
                show_difference(&kept.1, &fresh.1)
            ));
        }
        Ok(())
    });
    let mut failures = Vec::new();
    for ((name, _), result) in programs.iter().zip(results) {
        match result {
            Some(Ok(())) => {}
            Some(Err(failure)) => failures.push(failure),
            None => failures.push(format!("{name}: panicked")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} programs analyse differently with the standard library kept:\n\n{}",
        failures.len(),
        programs.len(),
        failures.join("\n\n")
    );
}
