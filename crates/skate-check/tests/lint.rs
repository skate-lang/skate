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

/// L0002 names exactly the locals nothing reads where a name can be left
/// out: a local constant, a destructured field, `match` and `is`
/// bindings. Never a parameter, a `for` variable, an array pattern's
/// elements, a lambda's parameter or a field named beside a rest; and
/// `allow` silences the ones it names. The nearest wrong answers: every
/// local (would add `unread`, `item`, `first`, `second`, `each`,
/// `secret`), or the old constants-only lint (would drop `name`, `card`
/// and `transfer`).
#[test]
fn unused_names_are_reported_where_a_name_can_go() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/findings");
    let (report, _) = run(&project, &["--format=json", "--quiet"]);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let mut names: Vec<String> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter(|d| d["code"] == "L0002")
        .filter_map(|d| d["message"].as_str())
        .map(str::to_string)
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "`card` is never used",
            "`label` is never used",
            "`name` is never used",
            "`third` is never used",
            "`transfer` is never used",
            "`unused` is never used",
            "the function `helper` is never used",
        ]
    );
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
