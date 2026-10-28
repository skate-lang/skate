//! Runs the real `skate` binary from a temporary directory, with fake
//! `skate-<command>` programs next to it and on `PATH`.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

struct Setup {
    /// Holds a copy of `skate`; programs here are "next to skate".
    own: TempDir,
    /// The only directory on `PATH`.
    path: TempDir,
}

impl Setup {
    fn new() -> Self {
        let own = TempDir::new().unwrap();
        fs::copy(env!("CARGO_BIN_EXE_skate"), own.path().join("skate")).unwrap();
        Setup {
            own,
            path: TempDir::new().unwrap(),
        }
    }

    /// Writes a fake program that prints `label` and its arguments, then
    /// exits with `code`.
    fn program(dir: &Path, command: &str, label: &str, code: i32) -> PathBuf {
        let file = dir.join(format!("skate-{command}"));
        fs::write(
            &file,
            format!("#!/bin/sh\necho {label} \"$@\"\nexit {code}\n"),
        )
        .unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        file
    }

    fn official(&self, command: &str, label: &str) {
        Self::program(self.own.path(), command, label, 0);
    }

    fn external(&self, command: &str, label: &str, code: i32) {
        Self::program(self.path.path(), command, label, code);
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(self.own.path().join("skate"))
            .args(args)
            .env("PATH", self.path.path())
            .output()
            .unwrap()
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn runs_an_external_command_from_path() {
    let setup = Setup::new();
    setup.external("foo", "external", 0);
    let output = setup.run(&["foo", "a", "b c"]);
    assert!(output.status.success());
    assert_eq!(stdout(&output), "external a b c\n");
}

#[test]
fn passes_the_exit_code_through() {
    let setup = Setup::new();
    setup.external("foo", "external", 3);
    assert_eq!(setup.run(&["foo"]).status.code(), Some(3));
}

#[test]
fn a_program_next_to_skate_wins_over_path() {
    let setup = Setup::new();
    setup.official("foo", "official");
    setup.external("foo", "external", 0);
    assert_eq!(stdout(&setup.run(&["foo"])), "official\n");
}

#[test]
fn non_executable_files_are_ignored() {
    let setup = Setup::new();
    let file = Setup::program(setup.own.path(), "foo", "official", 0);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    setup.external("foo", "external", 0);
    assert_eq!(stdout(&setup.run(&["foo"])), "external\n");
}

#[test]
fn unknown_command_is_a_usage_error_with_suggestions() {
    let setup = Setup::new();
    setup.official("check", "official");
    let output = setup.run(&["chek"]);
    assert_eq!(output.status.code(), Some(2));
    let message = stderr(&output);
    assert!(
        message.contains("`chek` is not a skate command"),
        "{message}"
    );
    assert!(message.contains("Did you mean `check`?"), "{message}");
}

#[test]
fn help_lists_official_and_external_commands() {
    let setup = Setup::new();
    setup.official("check", "official");
    setup.official("fmt", "official");
    setup.external("foo", "external", 0);
    let output = setup.run(&["help"]);
    assert!(output.status.success());
    let text = stdout(&output);
    let commands = text.split("External commands").next().unwrap();
    assert!(
        commands.contains("  check\n") && commands.contains("  fmt\n"),
        "{text}"
    );
    assert!(
        text.contains("External commands (found on PATH):\n  foo"),
        "{text}"
    );
}

#[test]
fn help_for_a_command_runs_it_with_help_flag() {
    let setup = Setup::new();
    setup.official("check", "official");
    assert_eq!(stdout(&setup.run(&["help", "check"])), "official --help\n");
}

#[test]
fn no_arguments_prints_usage_and_fails() {
    let setup = Setup::new();
    let output = setup.run(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("Usage: skate <command>"));
}

#[test]
fn options_before_the_command_are_rejected() {
    let setup = Setup::new();
    let output = setup.run(&["--quiet", "check"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("unknown option `--quiet`"));
}

#[test]
fn version() {
    let setup = Setup::new();
    let output = setup.run(&["--version"]);
    assert!(stdout(&output).starts_with("skate "));
}
