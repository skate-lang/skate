//! The format stage: `skate check` reports a file that isn't laid out
//! canonically (F0001), and `--write` formats it.

use std::process::{Command, Output};

fn check(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-check"))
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
fn write_formats_files_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, MESSY).unwrap();
    let output = check(&["--write".as_ref(), dir.path().as_os_str()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), TIDY);
    assert!(
        stderr(&output).contains("formatted 1 file: wrote 1 file"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn without_write_it_reports_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, MESSY).unwrap();
    let output = check(&[file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), MESSY);
    let text = stderr(&output);
    assert!(text.contains("warning[F0001]"), "{text}");
    assert!(text.contains("isn't formatted"), "{text}");
    assert!(
        text.contains("run `skate check --write` to format it"),
        "{text}"
    );
}

#[test]
fn a_formatted_file_passes_quietly() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, TIDY).unwrap();
    let output = check(&["--quiet".as_ref(), file.as_os_str()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(output.stderr.is_empty() && output.stdout.is_empty());
}

#[test]
fn no_format_leaves_the_layout_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, MESSY).unwrap();
    let output = check(&["--write".as_ref(), "--no-format".as_ref(), file.as_os_str()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), MESSY);
}

#[test]
fn files_with_syntax_errors_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.sk8");
    std::fs::write(&file, "constant   a = ;\n").unwrap();
    let output = check(&["--write".as_ref(), file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "constant   a = ;\n"
    );
    assert!(stderr(&output).contains("error[E0100]"));
}

/// Format needs only a parse, so a type error doesn't stop it.
#[test]
fn a_file_with_a_type_error_is_still_formatted() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let file = dir.path().join("src/index.sk8");
    std::fs::write(&file, "constant   a: string = 1;\n").unwrap();
    let output = check(&["--write".as_ref(), file.as_os_str()]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "the type error is still reported"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "constant a: string = 1;\n"
    );
}

#[test]
fn the_corpus_is_formatted() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/ok");
    let output = check(&["--no-lint".as_ref(), corpus.as_os_str()]);
    assert!(
        output.status.success(),
        "run `skate check --write corpus/ok`:\n{}",
        stderr(&output)
    );
}
