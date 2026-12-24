//! The `skate-doc` program: what it prints where, and its exit status.
//! The pages themselves and each problem's message are pinned in
//! `page.rs` (the standard library's) and `project.rs` (a project's).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = include_str!("fixtures/badges.sk8");
const SHELF: &str = "tests/fixtures/shelf";

fn run(arguments: &[&str]) -> Output {
    run_in(Path::new("."), arguments)
}

/// `skate-doc` with `arguments`, from `folder`.
fn run_in(folder: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-doc"))
        .args(arguments)
        .current_dir(folder)
        .output()
        .expect("skate-doc runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A folder holding `packages/skate/qr.sk8` with `source` in it, as a
/// checkout of Skate holds the standard library: under Cargo's
/// temporary folder, which no project claims: the repository's root
/// `skate.toml` above it claims only `tools/`.
fn make_std_folder(name: &str, source: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("skate-doc-cli")
        .join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("packages/skate")).expect("the folder");
    std::fs::write(folder.join("packages/skate/qr.sk8"), source).expect("the file");
    folder
}

/// A project's file by its path, the page on standard output, the same
/// page `render_page` writes.
#[test]
fn the_page_goes_to_standard_output() {
    let path = format!("{SHELF}/src/lib/books.sk8");
    let output = run(&[&path, "--top-heading", "2"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let page = skate_doc::render_page(Path::new(&path), 2).expect("a page");
    assert_eq!(text(&output.stdout), page);
    assert!(text(&output.stdout).starts_with("## lib.books\n"));
    assert_eq!(text(&output.stderr), "");
}

/// A standard-library file is named by its path from the standard
/// library's folder, as `make docs` runs it.
#[test]
fn a_standard_library_file_is_named_by_its_path() {
    let folder = make_std_folder("page", FIXTURE);
    let output = run_in(&folder.join("packages/skate"), &["qr.sk8"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let page = skate_doc::render_std_page("@skate.qr", "qr.sk8", FIXTURE, 1).expect("a page");
    assert_eq!(text(&output.stdout), page);
    assert!(text(&output.stdout).starts_with("# @skate.qr\n"));
}

/// A problem in the file is reported on standard error, and nothing is
/// printed as a page.
#[test]
fn a_problem_writes_no_page() {
    let broken = FIXTURE.replacen("see [Badge.draw]", "see [Badge.drew]", 1);
    let folder = make_std_folder("problem", &broken);
    let output = run_in(&folder, &["packages/skate/qr.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stdout), "");
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(
            "error[L0012]: this doc comment links to `Badge.drew`, which isn't a name this file can see\n  ╭▸ packages/skate/qr.sk8:5:24\n"
        ),
        "{stderr}"
    );
    assert!(
        stderr.ends_with(
            "For more detail on why, run `skate explain L0012`.\n\
             No page was written: fix the problems above and run `skate doc` again.\n"
        ),
        "{stderr}"
    );
}

/// A path that can't be documented is a mistake in the command line:
/// exit status 2, and the message alone.
#[test]
fn a_path_that_cannot_be_documented_is_a_usage_error() {
    for (arguments, message) in [
        (
            vec!["-"],
            "`skate doc` can't read a file from standard input: a page is named by where its \
             file is (`src/lib/users.sk8` is `lib.users`), and standard input has no path. Give \
             the file's path instead of `-`.",
        ),
        (
            vec!["tests/fixtures/shelf/skate.toml"],
            "`tests/fixtures/shelf/skate.toml` isn't a Skate file: `skate doc` writes the page \
             of a `.sk8` file, such as `src/index.sk8`",
        ),
        (
            vec!["tests/fixtures/shelf"],
            "`tests/fixtures/shelf` is a folder, and `skate doc` writes one file's page: name \
             the file, such as its project's entrypoint, `skate doc \
             tests/fixtures/shelf/src/index.sk8`",
        ),
    ] {
        let output = run(&arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert_eq!(text(&output.stdout), "");
        assert_eq!(text(&output.stderr), format!("error: {message}\n"));
    }
}

/// `--name` is gone: the page is named by the file's path. It's refused
/// with the command to run instead.
#[test]
fn a_name_is_refused_with_the_command_without_it() {
    let output = run(&["packages/skate/http.sk8", "--name", "@skate.http"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        "error: `--name` was removed: a page is named by where its file is, so leave out `--name \
         @skate.http` and give the file's path alone, `skate doc packages/skate/http.sk8`\n"
    );
}

#[test]
fn a_file_that_is_not_there_is_named() {
    let output = run(&["no/such/file.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with("error: couldn't read no/such/file.sk8: "),
        "{stderr}"
    );
}

/// Only Markdown is written, and a level past `######` isn't one.
#[test]
fn json_and_a_seventh_level_are_refused() {
    let path = format!("{SHELF}/src/index.sk8");
    let json = run(&[&path, "--format", "json"]);
    assert_eq!(json.status.code(), Some(2));
    assert_eq!(
        text(&json.stderr),
        "error: `skate doc` writes Markdown, and has no JSON form yet: leave out `--format json`\n"
    );
    let deep = run(&[&path, "--top-heading", "7"]);
    assert_eq!(deep.status.code(), Some(2));
    assert!(
        text(&deep.stderr).contains("7 is not in 1..=6"),
        "{}",
        text(&deep.stderr)
    );
}
