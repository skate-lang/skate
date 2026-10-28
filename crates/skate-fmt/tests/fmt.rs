//! Runs the `skate-fmt` binary on temporary files.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn fmt(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-fmt"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const MESSY: &str = "constant   a = \"x\" ;\n";
const TIDY: &str = "constant a = 'x';\n";

#[test]
fn formats_files_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, MESSY).unwrap();
    let output = fmt(&[dir.path().as_os_str()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), TIDY);
    assert!(stderr(&output).contains("formatted 1 file (0 unchanged)"));
}

#[test]
fn check_changes_nothing_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, MESSY).unwrap();
    let output = fmt(&["--check".as_ref(), file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), MESSY);
    assert!(stderr(&output).contains("not formatted:"));
}

#[test]
fn check_passes_quietly_when_formatted() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, TIDY).unwrap();
    let output = fmt(&["--check".as_ref(), "--quiet".as_ref(), file.as_os_str()]);
    assert!(output.status.success());
    assert!(output.stderr.is_empty() && output.stdout.is_empty());
}

#[test]
fn files_with_syntax_errors_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.sk8");
    std::fs::write(&file, "constant   a = ;\n").unwrap();
    let output = fmt(&[file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "constant   a = ;\n"
    );
    assert!(stderr(&output).contains("error[E0100]"));
}

#[test]
fn standard_input_to_standard_output() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-fmt"))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(MESSY.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), TIDY);
}

#[test]
fn the_corpus_is_formatted() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/ok");
    let output = fmt(&["--check".as_ref(), corpus.as_os_str()]);
    assert!(
        output.status.success(),
        "run `skate fmt corpus/ok`:\n{}",
        stderr(&output)
    );
}
