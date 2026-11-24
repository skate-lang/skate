//! The `skate-doc` program: what it prints where, and its exit status.
//! The page itself and each problem's message are pinned in `page.rs`.

use std::io::Write;
use std::process::{Command, Output, Stdio};

const FIXTURE: &str = include_str!("fixtures/badges.sk8");

fn run(arguments: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-doc"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("skate-doc starts");
    child
        .stdin
        .take()
        .expect("its input")
        .write_all(input.as_bytes())
        .expect("the source is written");
    child.wait_with_output().expect("skate-doc ends")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The source from standard input, the page on standard output, the
/// same page `render_page` writes.
#[test]
fn the_page_goes_to_standard_output() {
    let output = run(&["-", "--name", "@skate.qr", "--top-heading", "2"], FIXTURE);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let page = skate_doc::render_page("@skate.qr", "<stdin>", FIXTURE, 2).expect("a page");
    assert_eq!(text(&output.stdout), page);
    assert!(text(&output.stdout).starts_with("## @skate.qr\n"));
    assert_eq!(text(&output.stderr), "");
}

/// A problem in the file is reported on standard error, and nothing is
/// printed as a page.
#[test]
fn a_problem_writes_no_page() {
    let broken = FIXTURE.replacen("see [Badge.draw]", "see [Badge.drew]", 1);
    let output = run(&["-", "--name", "@skate.qr"], &broken);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stdout), "");
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(
            "error[L0012]: this doc comment links to `Badge.drew`, which isn't a name this file can see\n  ╭▸ <stdin>:5:24\n"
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

/// A name that isn't a standard-library file's is a mistake in the
/// command line: exit status 2.
#[test]
fn an_unknown_name_is_a_usage_error() {
    let output = run(&["-", "--name", "@skate.comand"], FIXTURE);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        "error: `@skate.comand` isn't a standard-library file, and `skate doc` writes a \
         standard-library file's page: did you mean `--name @skate.command`?\n"
    );
}

#[test]
fn a_file_that_is_not_there_is_named() {
    let output = run(&["no/such/file.sk8", "--name", "@skate.qr"], "");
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
    let json = run(&["-", "--name", "@skate.qr", "--format", "json"], FIXTURE);
    assert_eq!(json.status.code(), Some(2));
    assert_eq!(
        text(&json.stderr),
        "error: `skate doc` writes Markdown, and has no JSON form yet: leave out `--format json`\n"
    );
    let deep = run(&["-", "--name", "@skate.qr", "--top-heading", "7"], FIXTURE);
    assert_eq!(deep.status.code(), Some(2));
    assert!(
        text(&deep.stderr).contains("7 is not in 1..=6"),
        "{}",
        text(&deep.stderr)
    );
}
