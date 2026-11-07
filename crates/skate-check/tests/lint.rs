//! The lint stage: `skate check --no-format` on the projects in
//! `corpus/lint`, with the human report snapshotted beside the exit code.

use std::path::Path;
use std::process::Command;

fn run(project: &Path, args: &[&str]) -> (String, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .arg("--no-format")
        .arg(project)
        .args(args)
        .env_remove("CI")
        .output()
        .expect("skate-check runs");
    // The human report is on stderr, JSON on stdout.
    let mut text = String::from_utf8(output.stdout).expect("UTF-8");
    text.push_str(&String::from_utf8(output.stderr).expect("UTF-8"));
    (text, output.status.code().unwrap_or(-1))
}

#[test]
fn reports_each_lint() {
    insta::glob!("../../../corpus/lint", "*/skate.toml", |config| {
        let project = config.parent().expect("a project directory");
        let (report, code) = run(project, &[]);
        insta::assert_snapshot!(format!("exit {code}\n{report}"));
    });
}

#[test]
fn json_uses_the_shared_document() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/findings");
    let (report, code) = run(&project, &["--format=json", "--quiet"]);
    assert_eq!(code, 1);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let codes: Vec<&str> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|d| d["code"].as_str())
        .collect();
    for code in [
        "L0001", "L0002", "L0003", "L0004", "L0005", "L0006", "L0007", "L0008", "L0009", "N0001",
    ] {
        assert!(codes.contains(&code), "{code} missing from {codes:?}");
    }
}

#[test]
fn a_project_with_errors_isnt_linted() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/err/types");
    let (report, code) = run(&project, &[]);
    assert_eq!(code, 1);
    assert!(
        report.contains("not linted: lints need a program with no errors"),
        "{report}"
    );
    assert!(!report.contains("warning[L"), "{report}");
}

#[test]
fn no_lint_leaves_the_lints_out() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/findings");
    let (report, _) = run(&project, &["--no-lint"]);
    assert!(!report.contains("[L0"), "{report}");
}
