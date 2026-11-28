//! A project's dependencies are read from `skate.lock` and the package
//! cache, never fetched: checked against their hashes, and refused with
//! the command that fixes it when anything doesn't match.

use std::path::Path;
use std::process::{Command, Output};

use skate_lock::{Lock, Locked};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A package `@acme.billing` 1.4.0 in a cache under `home`, and a project
/// that depends on it; returns the project's directory.
fn setup(home: &Path, project: &Path, index: &str) -> String {
    let package = home.join("packages/acme.billing").join(COMMIT);
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::write(
        package.join("skate.toml"),
        format!("[project]\nskate = '{}'\n\n[package]\nname = '@acme.billing'\nversion = '1.4.0'\nexports = ['index']\n", skate_config::read_current_minor()),
    )
    .unwrap();
    std::fs::write(
        package.join("src/index.sk8"),
        "export constant total = (cents: integer): integer => cents * 2;\n",
    )
    .unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("skate.toml"),
        format!("[project]\nskate = '{}'\n\n[dependencies]\n'@acme.billing' = {{ git = 'https://example.com/acme/billing.git', version = '1.4.0' }}\n", skate_config::read_current_minor()),
    )
    .unwrap();
    std::fs::write(project.join("src/index.sk8"), index).unwrap();
    skate_lock::tree_hash(&package).unwrap()
}

fn lock(project: &Path, hash: &str) {
    Lock {
        paths: vec![],
        packages: vec![Locked {
            name: "@acme.billing".into(),
            version: skate_config::Version::parse("1.4.0").unwrap(),
            git: "https://example.com/acme/billing.git".into(),
            commit: COMMIT.into(),
            hash: hash.into(),
            published: "2026-10-01T00:00:00Z".into(),
            skip_release_age: false,
            capabilities: vec![],
            dependencies: vec![],
            api: String::new(),
            skate: skate_config::read_current_minor().to_string(),
        }],
    }
    .write(project)
    .unwrap();
}

fn check(home: &Path, project: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .arg(project)
        .env("SKATE_HOME", home)
        .env("NO_COLOR", "1")
        .env_remove("CI")
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const USES_BILLING: &str =
    "import @acme.billing [total];\nexport constant main = (): integer => total(21);\n";

#[test]
fn a_locked_package_in_the_cache_is_checked_with_the_project() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let hash = setup(home.path(), project.path(), USES_BILLING);
    lock(project.path(), &hash);
    let output = check(home.path(), project.path());
    assert!(output.status.success(), "{}", stderr(&output));
}

/// The nearest wrong answers: no lock, a lock that isn't JSON, a hash that doesn't match the
/// cached files (changed after fetching), and a package missing from the
/// cache. Each names `skate package fetch`, and none fetches.
#[test]
fn a_missing_or_changed_package_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let hash = setup(home.path(), project.path(), USES_BILLING);

    let output = check(home.path(), project.path());
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("skate.lock is missing: run `skate package fetch`"),
        "{}",
        stderr(&output)
    );

    // A TOML lock, as Skate 0.2 wrote, isn't JSON.
    std::fs::write(
        project.path().join("skate.lock"),
        format!("version = 1\n\n[[package]]\nname = '@acme.billing'\nhash = '{hash}'\n"),
    )
    .unwrap();
    let output = check(home.path(), project.path());
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("skate.lock is damaged: it isn't valid JSON; delete it and run `skate package fetch` to write it again"),
        "{}",
        stderr(&output)
    );

    lock(project.path(), "sha512:00");
    let output = check(home.path(), project.path());
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("doesn't match skate.lock's hash"),
        "{}",
        stderr(&output)
    );

    lock(project.path(), &hash);
    std::fs::remove_dir_all(home.path().join("packages")).unwrap();
    let output = check(home.path(), project.path());
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("isn't in the package cache: run `skate package fetch`"),
        "{}",
        stderr(&output)
    );
}

/// A package names the Skate it's written for, as a project does: one
/// written for another, here a later one, is refused when the program
/// loads, naming the package; the same package naming this Skate loads.
#[test]
fn a_package_written_for_another_skate_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    setup(home.path(), project.path(), USES_BILLING);
    let package = home.path().join("packages/acme.billing").join(COMMIT);
    let manifest = package.join("skate.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let (later, running) = (later_skate(), skate_config::read_current_minor());
    std::fs::write(
        &manifest,
        text.replace(
            &format!("skate = '{running}'"),
            &format!("skate = '{later}'"),
        ),
    )
    .unwrap();
    lock(project.path(), &skate_lock::tree_hash(&package).unwrap());
    let output = check(home.path(), project.path());
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains(&format!(
            "`@acme.billing` 1.4.0 is written for Skate {later}, and this is Skate {running}: use a version of the package written for Skate {running}"
        )),
        "{}",
        stderr(&output)
    );
}

/// A Skate later than this one: a project naming it is refused.
fn later_skate() -> skate_config::SkateVersion {
    let running = skate_config::read_current_minor();
    skate_config::SkateVersion {
        minor: running.minor + 1,
        ..running
    }
}
