//! Checks the diagnostic code catalogue against the compiler: every code
//! the compiler can emit is documented, and every documented example does
//! what its entry says.

use std::path::Path;
use std::process::Command;

use skate_diagnostics::catalogue::{self, CATALOGUE};

/// Diagnostic codes written in the compiler's source (not its tests).
fn codes_in_source() -> Vec<(String, String)> {
    fn walk(dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" && name != "snapshots" {
                    walk(&path, found);
                }
            } else if name.ends_with(".rs") && name != "tests.rs" {
                let text = std::fs::read_to_string(&path).unwrap();
                let bytes = text.as_bytes();
                for (i, _) in text.match_indices('"') {
                    let candidate = &bytes[i + 1..(i + 7).min(bytes.len())];
                    let is_code = candidate.len() == 6
                        && matches!(candidate[0], b'E' | b'L' | b'N')
                        && candidate[1..5].iter().all(u8::is_ascii_digit)
                        && candidate[5] == b'"';
                    if is_code {
                        let code = String::from_utf8_lossy(&candidate[..5]).into_owned();
                        found.push((code, path.display().to_string()));
                    }
                }
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            walk(&src, &mut found);
        }
    }
    found
}

#[test]
fn every_emitted_code_is_documented() {
    let missing: Vec<String> = codes_in_source()
        .into_iter()
        .filter(|(code, _)| catalogue::explain(code).is_none())
        .map(|(code, file)| format!("{code} (used in {file})"))
        .collect();
    assert!(
        missing.is_empty(),
        "add an entry in crates/skate-diagnostics/codes/ for each of:\n{}",
        missing.join("\n")
    );
}

#[test]
fn every_entry_is_complete() {
    for (code, explanation) in CATALOGUE {
        assert!(
            explanation.starts_with(&format!("# {code}: ")),
            "{code}: the first line must be `# {code}: title`"
        );
        for section in ["## Why", "## Wrong", "## Right", "## How to fix it"] {
            assert!(
                explanation.contains(section),
                "{code} is missing `{section}`"
            );
        }
    }
}

#[test]
fn wrong_examples_produce_their_code_and_right_examples_nothing() {
    for (code, explanation) in CATALOGUE {
        let (wrong, right) = catalogue::examples(explanation);
        let wrong = wrong.unwrap_or_else(|| panic!("{code} has no wrong example"));
        let right = right.unwrap_or_else(|| panic!("{code} has no right example"));
        let wrong_codes: Vec<&str> = skate_syntax::parse(wrong)
            .errors()
            .iter()
            .map(|error| error.code)
            .collect();
        assert!(
            wrong_codes.contains(code),
            "{code}'s wrong example should produce {code}, got {wrong_codes:?}:\n{wrong}"
        );
        let right_errors = skate_syntax::parse(right).errors().to_vec();
        assert!(
            right_errors.is_empty(),
            "{code}'s right example should have no errors, got {:?}:\n{right}",
            right_errors.iter().map(|e| e.code).collect::<Vec<_>>()
        );
    }
}

fn explain(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_skate-explain"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn explains_a_code() {
    let output = explain(&["e101"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("# E0101: missing `;`"), "{text}");
}

#[test]
fn unknown_codes_suggest_close_ones() {
    let output = explain(&["E0109"]);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains("isn't a documented"), "{text}");
    assert!(text.contains("E0100"), "{text}");
}

#[test]
fn lists_every_code() {
    let output = explain(&["--list"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), CATALOGUE.len());
}

#[test]
fn json_output() {
    let output = explain(&["--format=json", "E0101"]);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["code"], "E0101");
    assert_eq!(json["title"], "missing `;` at the end of a statement");
}
