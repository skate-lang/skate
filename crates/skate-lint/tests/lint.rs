//! Runs `skate-lint` on the projects in `corpus/lint`: the human report is
//! snapshotted, with the exit code.

use std::path::Path;
use std::process::Command;

fn run(project: &Path, args: &[&str]) -> (String, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-lint"))
        .arg(project)
        .args(args)
        .env_remove("CI")
        .output()
        .expect("skate-lint runs");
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
    let (_, code) = run(&project, &[]);
    assert_eq!(code, 1);
}
