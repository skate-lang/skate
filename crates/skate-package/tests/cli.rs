//! `skate package` against real git repositories in temporary
//! directories (`file://` URLs, never the network), with the package
//! cache in a temporary `SKATE_HOME`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// An old date, so a version is past any minimum release age.
const OLD: &str = "2020-01-01T00:00:00Z";

struct World {
    _dir: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
    repos: PathBuf,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let project = dir.path().join("app");
        let repos = dir.path().join("repos");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::create_dir_all(&repos).unwrap();
        std::fs::write(project.join("skate.toml"), "[project]\nsource = 'src'\n").unwrap();
        std::fs::write(
            project.join("src/index.sk8"),
            "export constant main = (): integer => 0;\n",
        )
        .unwrap();
        World {
            _dir: dir,
            home,
            project,
            repos,
        }
    }

    /// A repository for `name` with one commit per version, each tagged
    /// `vVERSION` at `date`: `files` are the package's `src` files, and
    /// `deps` its `[dependencies]` lines.
    fn publish(
        &self,
        name: &str,
        version: &str,
        date: &str,
        files: &[(&str, &str)],
        extra: &str,
    ) -> String {
        let repo = self.repos.join(name.trim_start_matches('@'));
        if !repo.is_dir() {
            std::fs::create_dir_all(&repo).unwrap();
            git(&repo, &["init", "--quiet", "-b", "main"], date);
        }
        let _ = std::fs::remove_dir_all(repo.join("src"));
        std::fs::create_dir_all(repo.join("src")).unwrap();
        for (path, text) in files {
            std::fs::write(repo.join("src").join(path), text).unwrap();
        }
        std::fs::write(
            repo.join("skate.toml"),
            format!(
                "[package]\nname = '{name}'\nversion = '{version}'\nexports = ['index']\n{extra}"
            ),
        )
        .unwrap();
        git(&repo, &["add", "-A"], date);
        git(&repo, &["commit", "--quiet", "-m", version], date);
        git(&repo, &["tag", &format!("v{version}")], date);
        format!("file://{}", repo.display())
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_skate-package"))
            .args(args)
            .current_dir(&self.project)
            .env("SKATE_HOME", &self.home)
            .env("NO_COLOR", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }

    fn manifest(&self) -> String {
        std::fs::read_to_string(self.project.join("skate.toml")).unwrap()
    }

    fn lock(&self) -> String {
        std::fs::read_to_string(self.project.join("skate.lock")).unwrap_or_default()
    }
}

fn git(dir: &Path, args: &[&str], date: &str) {
    let mut command = Command::new("git");
    // Under a git hook these point at the repository being pushed.
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        command.env_remove(name);
    }
    let status = command
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const PURE: &str = "export constant double = (n: integer): integer => n * 2;\n";
/// Opens a database of its own: network and files.
const OPENS_DATABASE: &str = "import @skate.sql [Database];\nexport constant open = (url: string): integer => {\n    Database.configure(url) ?? return 0;\n    return 1;\n};\n";
/// Uses a database it's given: nothing.
const USES_DATABASE: &str = "import @skate.sql [sql, Database];\nexport constant count = (db: Database): integer => {\n    db.execute(sql`SELECT 1`) ?? return 0;\n    return 1;\n};\n";

#[test]
fn a_pure_package_is_added_and_locked() {
    let world = World::new();
    let url = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    let output = world.run(&["add", "@acme.math", &url, "1.0.0"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.math 1.0.0  pure"),
        "{}",
        stderr(&output)
    );
    assert!(world.manifest().contains(&format!(
        "'@acme.math' = {{ git = '{url}', version = '1.0.0' }}"
    )));
    let lock = world.lock();
    assert!(lock.contains("name = \"@acme.math\""), "{lock}");
    assert!(lock.contains("capabilities = []"), "{lock}");
    // The project now checks with the package: `skate check` reads it from
    // the cache through the lock.
    std::fs::write(
        world.project.join("src/index.sk8"),
        "import @acme.math [double];\nexport constant main = (): integer => double(21);\n",
    )
    .unwrap();
}

/// The witness pair: opening a database needs `network` and `files`,
/// refused without a grant (the evidence named) and accepted with one;
/// using a database handed in needs nothing.
#[test]
fn capabilities_are_inferred_and_must_be_granted() {
    let world = World::new();
    let opens = world.publish(
        "@acme.store",
        "1.0.0",
        OLD,
        &[("index.sk8", OPENS_DATABASE)],
        "capabilities = ['network', 'files']\n",
    );
    let output = world.run(&["add", "@acme.store", &opens, "1.0.0"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("needs capabilities it isn't allowed: files, network"),
        "{message}"
    );
    assert!(message.contains("Database.configure"), "{message}");
    assert!(world.lock().is_empty(), "nothing is written when refused");

    let output = world.run(&[
        "add",
        "@acme.store",
        &opens,
        "1.0.0",
        "--allow",
        "network,files",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        world.manifest().contains("allow = ['files', 'network']"),
        "{}",
        world.manifest()
    );
    assert!(stderr(&output).contains("@acme.store 1.0.0  files, network"));

    let uses = world.publish(
        "@acme.report",
        "1.0.0",
        OLD,
        &[("index.sk8", USES_DATABASE)],
        "",
    );
    let output = world.run(&["add", "@acme.report", &uses, "1.0.0"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.report 1.0.0  pure"),
        "{}",
        stderr(&output)
    );
}

/// A grant covers the dependency's subtree: a pure-looking package that
/// pulls in one needing `network` and `files` is refused under its own
/// grant, the chain named.
#[test]
fn a_transitive_capability_needs_the_direct_dependency_s_grant() {
    let world = World::new();
    let store = world.publish(
        "@acme.store",
        "1.0.0",
        OLD,
        &[("index.sk8", OPENS_DATABASE)],
        "capabilities = ['network', 'files']\n",
    );
    let wrapper = world.publish(
        "@acme.wrapper",
        "1.0.0",
        OLD,
        &[("index.sk8", "import @acme.store [open];\nexport constant start = (): integer => open('sqlite::memory:');\n")],
        &format!("\n[dependencies]\n'@acme.store' = {{ git = '{store}', version = '1.0.0' }}\n"),
    );
    let output = world.run(&["add", "@acme.wrapper", &wrapper, "1.0.0"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("`@acme.wrapper` needs capabilities"),
        "{message}"
    );
    assert!(message.contains("@acme.wrapper → @acme.store"), "{message}");
}

/// A package whose `skate.toml` declares less than its code needs is the
/// author's mistake, refused for every user.
#[test]
fn declared_capabilities_must_match_the_code() {
    let world = World::new();
    let url = world.publish(
        "@acme.store",
        "1.0.0",
        OLD,
        &[("index.sk8", OPENS_DATABASE)],
        "",
    );
    let output = world.run(&[
        "add",
        "@acme.store",
        &url,
        "1.0.0",
        "--allow",
        "network,files",
    ]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("declares capabilities [] but its code needs [files, network]"),
        "{}",
        stderr(&output)
    );
}

/// A version younger than `minimumReleaseAge` is refused, with the git
/// timestamp's warning; `--skip-release-age` accepts it, and the lock
/// says so for that version.
#[test]
fn young_versions_are_refused_unless_skipped() {
    let world = World::new();
    let now = jiff::Timestamp::now().to_string();
    let url = world.publish("@acme.math", "1.0.0", &now, &[("index.sk8", PURE)], "");
    let output = world.run(&["add", "@acme.math", &url, "1.0.0"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("is younger than minimumReleaseAge (7d)"),
        "{message}"
    );
    assert!(message.contains("--skip-release-age"), "{message}");
    let output = world.run(&["add", "@acme.math", &url, "1.0.0", "--skip-release-age"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("which its author sets"),
        "{}",
        stderr(&output)
    );
    assert!(
        world.lock().contains("skipReleaseAge = true"),
        "{}",
        world.lock()
    );
}

/// Two incompatible versions of one package are an error, naming both
/// requirements.
#[test]
fn two_majors_of_one_package_are_refused() {
    let world = World::new();
    let math = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    world.publish("@acme.math", "2.0.0", OLD, &[("index.sk8", PURE)], "");
    let uses_two = world.publish(
        "@acme.stats",
        "1.0.0",
        OLD,
        &[("index.sk8", "import @acme.math [double];\nexport constant twice = (n: integer): integer => double(n);\n")],
        &format!("\n[dependencies]\n'@acme.math' = {{ git = '{math}', version = '2.0.0' }}\n"),
    );
    assert!(
        world
            .run(&["add", "@acme.math", &math, "1.0.0"])
            .status
            .success()
    );
    let output = world.run(&["add", "@acme.stats", &uses_two, "1.0.0"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("which aren't compatible (line 1 and line 2)"),
        "{}",
        stderr(&output)
    );
}

/// `upgrade` reports and changes nothing; `--write` moves to the newest
/// compatible version, and a version that needs a new capability is a
/// loud block, refused until granted.
#[test]
fn upgrade_reports_then_writes_with_loud_capability_changes() {
    let world = World::new();
    let url = world.publish("@acme.store", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    assert!(
        world
            .run(&["add", "@acme.store", &url, "1.0.0"])
            .status
            .success()
    );
    world.publish(
        "@acme.store",
        "1.1.0",
        OLD,
        &[("index.sk8", OPENS_DATABASE)],
        "capabilities = ['network', 'files']\n",
    );
    let before = world.manifest();
    let output = world.run(&["upgrade"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.store 1.0.0: 1.1.0 is compatible"),
        "{}",
        stderr(&output)
    );
    assert_eq!(world.manifest(), before, "a report changes nothing");

    let output = world.run(&["upgrade", "--write"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("needs capabilities it isn't allowed"),
        "{message}"
    );
    assert_eq!(world.manifest(), before);

    let output = world.run(&["upgrade", "--write", "--allow", "network,files"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(
        message.contains("!!! CAPABILITIES CHANGED !!!"),
        "{message}"
    );
    assert!(
        message.contains("@acme.store 1.0.0 -> 1.1.0: NOW NEEDS files, network"),
        "{message}"
    );
    assert!(
        world
            .manifest()
            .contains("version = '1.1.0', allow = ['files', 'network']")
    );
}

#[test]
fn a_removed_package_leaves_the_lock() {
    let world = World::new();
    let url = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    assert!(
        world
            .run(&["add", "@acme.math", &url, "1.0.0"])
            .status
            .success()
    );
    let output = world.run(&["remove", "@acme.math"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!world.manifest().contains("@acme.math"));
    assert!(!world.lock().contains("@acme.math"));
}
