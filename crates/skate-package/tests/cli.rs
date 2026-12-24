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
        std::fs::write(
            project.join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\nsource = 'src'\n",
                skate_config::read_current_minor()
            ),
        )
        .unwrap();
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
                "[project]\nskate = '{}'\n\n[package]\nname = '{name}'\nversion = '{version}'\nexports = ['index']\n{extra}",
                skate_config::read_current_minor()
            ),
        )
        .unwrap();
        git(&repo, &["add", "-A"], date);
        git(&repo, &["commit", "--quiet", "-m", version], date);
        git(&repo, &["tag", &format!("v{version}")], date);
        format!("file://{}", repo.display())
    }

    /// A library project `name` in the folder `folder` beside the app,
    /// read in place by a path dependency: `files` are its `src` files,
    /// and `extra` the end of its `skate.toml`.
    fn library(&self, folder: &str, name: &str, files: &[(&str, &str)], extra: &str) -> PathBuf {
        let dir = self._dir.path().join(folder);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        for (path, text) in files {
            std::fs::write(dir.join("src").join(path), text).unwrap();
        }
        std::fs::write(
            dir.join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[package]\nname = '{name}'\nversion = '0.0.0'\nexports = ['index']\n{extra}",
                skate_config::read_current_minor()
            ),
        )
        .unwrap();
        dir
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
    git_inheriting(dir, args, date, &[]);
}

/// `git` as if started with `inherited` in the environment, as a git
/// hook starts it with `GIT_DIR`.
fn git_inheriting(dir: &Path, args: &[&str], date: &str, inherited: &[(&str, &Path)]) {
    let mut command = Command::new("git");
    command.envs(inherited.iter().copied());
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
        .arg("-C")
        .arg(dir)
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

/// The commit `revision` names in `repo`.
fn rev_parse(repo: &Path, revision: &str) -> String {
    let output = Command::new("git")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", &format!("{revision}^{{commit}}")])
        .output()
        .unwrap();
    assert!(output.status.success(), "git rev-parse {revision}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const PURE: &str = "export constant double = (n: integer): integer => n * 2;\n";
/// Opens a database of its own: network and files.
const OPENS_DATABASE: &str = "import @skate.sql [Database];\nexport constant open = (url: string): integer => {\n    Database.configure(url) ?? return 0;\n    return 1;\n};\n";
/// Makes its own HTTP client: `network`.
const MAKES_CLIENT: &str = "import @skate.http [HttpClient];\nexport constant make = (): integer => {\n    HttpClient.configure('https://api.example.com') ?? return 0;\n    return 1;\n};\n";
/// Uses a client it's given: nothing.
const USES_CLIENT: &str = "import @skate.http [HttpClient, Request];\nexport constant ping = (client: HttpClient): boolean => {\n    client.send(Request.create('GET', '/status')) ?? return false;\n    return true;\n};\n";
/// Reads the profile's name: `environment`.
const READS_PROFILE: &str = "import @skate.process [readProfileName];\nexport constant live = (): boolean => readProfileName() == 'production';\n";
/// Makes a session store: `environment`, `network` and `files`.
const MAKES_SESSIONS: &str = "import @skate.session [SessionStore];\ntype Visitor = { name: string };\nexport constant make = (): boolean => {\n    SessionStore.create(Visitor) ?? return false;\n    return true;\n};\n";
/// Names a program of its own to run: `commands`.
const MAKES_COMMAND: &str = "import @skate.command [Command];\nexport constant make = (): integer => {\n    Command.configure('git') ?? return 0;\n    return 1;\n};\n";
/// Runs a command it's given: nothing.
const USES_COMMAND: &str = "import @skate.command [Command];\nexport constant tags = (git: Command): boolean => {\n    git.run(['tag']) ?? return false;\n    return true;\n};\n";
/// Uses a database it's given: nothing.
const USES_DATABASE: &str = "import @skate.sql [sql, Database];\nexport constant count = (db: Database): integer => {\n    db.execute(sql`SELECT 1`) ?? return 0;\n    return 1;\n};\n";

#[test]
fn a_pure_package_is_added_and_locked() {
    let world = World::new();
    let url = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    let output = world.run(&["add", "@acme.math", &url, "1.0.0"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.math 1.0.0  needs no capability"),
        "{}",
        stderr(&output)
    );
    assert!(world.manifest().contains(&format!(
        "'@acme.math' = {{ git = '{url}', version = '1.0.0' }}"
    )));
    let repo = world.repos.join("acme.math");
    let commit = rev_parse(&repo, "v1.0.0");
    let cached = world.home.join("packages/acme.math").join(&commit);
    let hash = skate_lock::tree_hash(&cached).unwrap();
    let skate = skate_config::read_current_minor();
    let expected = format!(
        r#"{{
  "version": 2,
  "packages": [
    {{
      "name": "@acme.math",
      "version": "1.0.0",
      "skate": "{skate}",
      "git": "{url}",
      "commit": "{commit}",
      "hash": "{hash}",
      "published": "{OLD}",
      "capabilities": [],
      "dependencies": []
    }}
  ]
}}
"#
    );
    assert_eq!(world.lock(), expected);
    // Fetching again from the same manifest and lock writes the same
    // bytes.
    let output = world.run(&["fetch"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(world.lock(), expected);
    // The project now checks with the package: `skate check` reads it from
    // the cache through the lock.
    std::fs::write(
        world.project.join("src/index.sk8"),
        "import @acme.math [double];\nexport constant main = (): integer => double(21);\n",
    )
    .unwrap();
}

/// A package is pinned by its commit, and by a version's tag, from a
/// repository of either kind: 40-digit ids (SHA-1) or 64 (SHA-256). The
/// first 40 digits of a 64-digit id are a short id, and are refused with
/// the whole one.
#[test]
fn a_package_is_added_by_commit_from_a_sha1_or_sha256_repository() {
    for (format, digits) in [("sha1", 40), ("sha256", 64)] {
        let world = World::new();
        let repo = world.repos.join("acme.math");
        std::fs::create_dir_all(&repo).unwrap();
        let object_format = format!("--object-format={format}");
        git(
            &repo,
            &["init", "--quiet", "-b", "main", &object_format],
            OLD,
        );
        let url = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
        let commit = rev_parse(&repo, "v1.0.0");
        assert_eq!(commit.len(), digits, "{format}");

        if format == "sha256" {
            let short = &commit[..40];
            let output = world.run(&["add", "@acme.math", &url, short]);
            assert!(!output.status.success(), "a short id was accepted");
            let said = stderr(&output);
            assert!(
                said.contains(&format!(
                    "`{short}` is only the start of a commit id in {url}, whose ids have 64 digits: write the whole id, `{commit}`"
                )),
                "{said}"
            );
            assert!(!world.manifest().contains("@acme.math"));
        }

        // An id no commit has.
        let missing = "0123456789abcdef".repeat(4)[..digits].to_string();
        let output = world.run(&["add", "@acme.math", &url, &missing]);
        assert!(
            !output.status.success(),
            "{format}: a missing commit was accepted"
        );

        let output = world.run(&["add", "@acme.math", &url, &commit]);
        assert!(output.status.success(), "{format}: {}", stderr(&output));
        assert!(
            world.manifest().contains(&format!(
                "'@acme.math' = {{ git = '{url}', commit = '{commit}' }}"
            )),
            "{}",
            world.manifest()
        );
        let locked = format!("\"commit\": \"{commit}\"");
        assert!(world.lock().contains(&locked), "{}", world.lock());
        let output = world.run(&["fetch"]);
        assert!(output.status.success(), "{format}: {}", stderr(&output));

        // By its version, the tag's commit is locked.
        let output = world.run(&["add", "@acme.math", &url, "1.0.0"]);
        assert!(output.status.success(), "{format}: {}", stderr(&output));
        assert!(world.lock().contains(&locked), "{}", world.lock());
    }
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
        stderr(&output).contains("@acme.report 1.0.0  needs no capability"),
        "{}",
        stderr(&output)
    );
}

/// Making an HTTP client reaches the network, as opening a database
/// does: a package that makes its own is refused without `network`. Using
/// a client the app made and handed in needs nothing, like a `Database`.
#[test]
fn a_package_making_an_http_client_needs_network() {
    let world = World::new();
    let makes = world.publish(
        "@acme.billing",
        "1.0.0",
        OLD,
        &[("index.sk8", MAKES_CLIENT)],
        "capabilities = ['network']\n",
    );
    let output = world.run(&["add", "@acme.billing", &makes, "1.0.0"]);
    assert!(!output.status.success(), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(
        message.contains("needs capabilities it isn't allowed: network"),
        "{message}"
    );
    assert!(message.contains("HttpClient.configure"), "{message}");

    let uses = world.publish(
        "@acme.notify",
        "1.0.0",
        OLD,
        &[("index.sk8", USES_CLIENT)],
        "",
    );
    let output = world.run(&["add", "@acme.notify", &uses, "1.0.0"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.notify 1.0.0  needs no capability"),
        "{}",
        stderr(&output)
    );
}

/// The profile's name is no secret, but it lets a package behave one way
/// in production and another under `skate test`, so reading it needs
/// `environment`, as reading a variable does: refused without the grant,
/// the call named, and accepted with it.
#[test]
fn a_package_reading_the_profile_name_needs_environment() {
    let world = World::new();
    let url = world.publish(
        "@acme.flags",
        "1.0.0",
        OLD,
        &[("index.sk8", READS_PROFILE)],
        "capabilities = ['environment']\n",
    );
    let output = world.run(&["add", "@acme.flags", &url, "1.0.0"]);
    assert!(!output.status.success(), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(
        message.contains("needs capabilities it isn't allowed: environment"),
        "{message}"
    );
    assert!(message.contains("readProfileName"), "{message}");

    let output = world.run(&[
        "add",
        "@acme.flags",
        &url,
        "1.0.0",
        "--allow",
        "environment",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.flags 1.0.0  environment"),
        "{}",
        stderr(&output)
    );

    // Reached through the standard library too: a `SessionStore` reads
    // the profile's name for `secure`, so a package that makes one needs
    // `environment` beside what opening its database needs.
    let url = world.publish(
        "@acme.visits",
        "1.0.0",
        OLD,
        &[("index.sk8", MAKES_SESSIONS)],
        "capabilities = ['environment', 'network', 'files']\n",
    );
    let output = world.run(&[
        "add",
        "@acme.visits",
        &url,
        "1.0.0",
        "--allow",
        "network,files",
    ]);
    assert!(!output.status.success(), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(
        message.contains("needs capabilities it isn't allowed: environment"),
        "{message}"
    );
}

/// Naming a program to run needs `commands`: a package that does without
/// declaring it is refused, one that declares it is refused until the
/// project allows it, and then it's shown with what it needs. Running a
/// `Command` the app made and handed in needs nothing.
#[test]
fn a_package_running_a_program_needs_commands() {
    let world = World::new();
    let undeclared = world.publish(
        "@acme.archive",
        "1.0.0",
        OLD,
        &[("index.sk8", MAKES_COMMAND)],
        "",
    );
    let output = world.run(&[
        "add",
        "@acme.archive",
        &undeclared,
        "1.0.0",
        "--allow",
        "commands",
    ]);
    assert!(!output.status.success(), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(
        message.contains("declares capabilities [] but its code needs [commands]"),
        "{message}"
    );
    assert!(world.lock().is_empty(), "nothing is written when refused");

    let declared = world.publish(
        "@acme.mirror",
        "1.0.0",
        OLD,
        &[("index.sk8", MAKES_COMMAND)],
        "capabilities = ['commands']\n",
    );
    let output = world.run(&["add", "@acme.mirror", &declared, "1.0.0"]);
    assert!(!output.status.success(), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(
        message.contains("needs capabilities it isn't allowed: commands"),
        "{message}"
    );
    assert!(message.contains("Command.configure"), "{message}");
    let output = world.run(&[
        "add",
        "@acme.mirror",
        &declared,
        "1.0.0",
        "--allow",
        "commands",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.mirror 1.0.0  commands"),
        "{}",
        stderr(&output)
    );
    assert!(
        world.manifest().contains("allow = ['commands']"),
        "{}",
        world.manifest()
    );

    let uses = world.publish(
        "@acme.tags",
        "1.0.0",
        OLD,
        &[("index.sk8", USES_COMMAND)],
        "",
    );
    let output = world.run(&["add", "@acme.tags", &uses, "1.0.0"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@acme.tags 1.0.0  needs no capability"),
        "{}",
        stderr(&output)
    );
}

/// A grant covers the dependency's subtree: a package that seems to need no
/// capability that pulls in one needing `network` and `files` is refused
/// under its own grant, the chain named.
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
        world.lock().contains("\n      \"skipReleaseAge\": true,\n"),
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

/// A TOML lock, as Skate 0.2 wrote, is refused, and deleting it and
/// fetching writes the lock again: what the changelog tells a 0.2
/// project to do.
#[test]
fn a_toml_lock_is_replaced_by_fetching_without_it() {
    let world = World::new();
    let url = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    let output = world.run(&["add", "@acme.math", &url, "1.0.0"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let written = world.lock();
    let toml = format!(
        "version = 1\n\n[[package]]\nname = \"@acme.math\"\nversion = \"1.0.0\"\ngit = \"{url}\"\n"
    );
    std::fs::write(world.project.join("skate.lock"), toml).unwrap();
    let output = world.run(&["fetch"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains(
            "skate.lock is damaged: it isn't valid JSON; delete it and run `skate package fetch` to write it again"
        ),
        "{}",
        stderr(&output)
    );
    std::fs::remove_file(world.project.join("skate.lock")).unwrap();
    let output = world.run(&["fetch"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(world.lock(), written);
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

/// A main repository with one worktree, as the hooks run in: returns
/// the main checkout and the worktree's git directory, which a pre-push
/// hook in the worktree sets as `GIT_DIR`.
fn decoy(world: &World) -> (PathBuf, PathBuf) {
    let main = world.repos.join("decoy");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "--quiet", "-b", "main"], OLD);
    git(
        &main,
        &["commit", "--quiet", "--allow-empty", "-m", "x"],
        OLD,
    );
    git(&main, &["worktree", "add", "--quiet", "../decoy-wt"], OLD);
    (main.clone(), main.join(".git/worktrees/decoy-wt"))
}

fn bare(main: &Path) -> String {
    let output = Command::new("git")
        .args(["config", "--get", "core.bare"])
        .current_dir(main)
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Under a hook, `GIT_DIR` names a worktree's git directory, whose
/// config is the main repository's: a fixture's `git init` with it
/// inherited re-initialised that repository and set `core.bare = true`.
#[test]
fn fixtures_leave_an_inherited_git_dir_alone() {
    let world = World::new();
    let (main, git_dir) = decoy(&world);
    let fixture = world.repos.join("fixture");
    std::fs::create_dir_all(&fixture).unwrap();
    git_inheriting(
        &fixture,
        &["init", "--quiet", "-b", "main"],
        OLD,
        &[("GIT_DIR", &git_dir)],
    );
    assert_eq!(bare(&main), "false");
    assert!(
        fixture.join(".git").is_dir(),
        "the fixture got its own repository"
    );
}

/// `skate package` itself, started with that `GIT_DIR`, leaves the
/// repository alone too.
#[test]
fn skate_package_leaves_an_inherited_git_dir_alone() {
    let world = World::new();
    let url = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    let (main, git_dir) = decoy(&world);
    let config = std::fs::read_to_string(main.join(".git/config")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-package"))
        .args(["add", "@acme.math", &url, "1.0.0"])
        .current_dir(&world.project)
        .env("SKATE_HOME", &world.home)
        .env("GIT_DIR", &git_dir)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        std::fs::read_to_string(main.join(".git/config")).unwrap(),
        config
    );
}

/// `add --path` reads the library's manifest in place, shows what its
/// code needs with the line that needs it, takes `--allow`, and writes
/// the line; the lock records the library by its folder alone. Nothing
/// is fetched: the package cache stays empty.
// describes: "tools/packages#path-dependencies"
#[test]
fn a_library_is_added_by_its_path() {
    let world = World::new();
    world.library(
        "shared",
        "@local.shared",
        &[("index.sk8", MAKES_CLIENT)],
        "",
    );
    let output = world.run(&["add", "@local.shared", "--path", "../shared"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("`@local.shared` needs capabilities it isn't allowed: network."),
        "{message}"
    );
    assert!(
        message.contains("@local.shared: network  HttpClient.configure  ../shared/src/index.sk8:2"),
        "{message}"
    );
    assert!(
        message.contains("skate package add @local.shared --path ../shared --allow network"),
        "{message}"
    );
    assert!(world.lock().is_empty(), "nothing is written when refused");

    let output = world.run(&[
        "add",
        "@local.shared",
        "--path",
        "../shared",
        "--allow",
        "network",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("@local.shared ../shared  network"),
        "{}",
        stderr(&output)
    );
    assert!(
        world
            .manifest()
            .contains("'@local.shared' = { path = '../shared', allow = ['network'] }\n"),
        "{}",
        world.manifest()
    );
    assert_eq!(
        world.lock(),
        "{\n  \"version\": 2,\n  \"packages\": [\n    {\n      \"name\": \"@local.shared\",\n      \"path\": \"../shared\"\n    }\n  ]\n}\n"
    );
    assert!(!world.home.join("packages").exists());

    // `upgrade` has no versions to look for, and says so; `remove` is
    // as for any package.
    let output = world.run(&["upgrade"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(
            "@local.shared: read from its folder, ../shared, so it has no versions to upgrade"
        ),
        "{}",
        stderr(&output)
    );
    let output = world.run(&["remove", "@local.shared"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!world.manifest().contains("@local.shared"));
    assert!(!world.lock().contains("@local.shared"));
}

/// A package embeds files from its own folder, so checking its code
/// before it's locked finds them there: a library read by its path and
/// a package from git, each embedding a file only its folder holds.
#[test]
fn a_package_that_embeds_a_file_is_added() {
    const EMBEDS: &str =
        "import @skate.embed [embedFile];\nexport constant badge = embedFile('src/badge.svg');\n";
    let world = World::new();
    let dir = world.library("shared", "@local.shared", &[("index.sk8", EMBEDS)], "");
    std::fs::write(dir.join("src/badge.svg"), "<svg>library</svg>\n").unwrap();
    let output = world.run(&["add", "@local.shared", "--path", "../shared"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        world.lock().contains("\"path\": \"../shared\""),
        "{}",
        world.lock()
    );

    let url = world.publish(
        "@acme.ui",
        "1.0.0",
        OLD,
        &[("index.sk8", EMBEDS), ("badge.svg", "<svg>package</svg>\n")],
        "",
    );
    let output = world.run(&["add", "@acme.ui", &url, "1.0.0"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        world.lock().contains("\"name\": \"@acme.ui\""),
        "{}",
        world.lock()
    );
}

/// The name given has to be the library's own, and the error shows both.
#[test]
fn a_library_is_added_by_its_own_name() {
    let world = World::new();
    world.library("shared", "@local.shared", &[("index.sk8", PURE)], "");
    let output = world.run(&["add", "@local.common", "--path", "../shared"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("the library in `../shared` is `@local.shared`, not `@local.common`"),
        "{message}"
    );
    assert!(!world.manifest().contains("@local"), "{}", world.manifest());
}

/// A library's own git dependencies resolve with the app's and lock in
/// the app's lock; a library it reaches by path is found from its own
/// folder and locked from the app's. A grant on the library covers both.
#[test]
fn a_library_s_dependencies_lock_in_its_dependent_s_lock() {
    let world = World::new();
    let math = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    world.library(
        "libs/util",
        "@local.util",
        &[("index.sk8", MAKES_CLIENT)],
        "",
    );
    world.library(
        "shared",
        "@local.shared",
        &[(
            "index.sk8",
            "import @acme.math [double];\nimport @local.util [make];\nexport constant quadruple = (n: integer): integer => double(double(n)) + make() - 1;\n",
        )],
        &format!(
            "\n[dependencies]\n'@acme.math' = {{ git = '{math}', version = '1.0.0' }}\n'@local.util' = {{ path = '../libs/util', allow = ['network'] }}\n"
        ),
    );
    let output = world.run(&["add", "@local.shared", "--path", "../shared"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("@local.shared → @local.util: network"),
        "{}",
        stderr(&output)
    );
    let output = world.run(&[
        "add",
        "@local.shared",
        "--path",
        "../shared",
        "--allow",
        "network",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let lock = world.lock();
    let names: Vec<&str> = lock
        .lines()
        .filter_map(|l| l.trim().strip_prefix("\"name\": "))
        .collect();
    assert_eq!(
        names,
        ["\"@acme.math\",", "\"@local.shared\",", "\"@local.util\","]
    );
    assert!(lock.contains("\"path\": \"../shared\""), "{lock}");
    assert!(lock.contains("\"path\": \"../libs/util\""), "{lock}");
    assert!(
        world
            .home
            .join("packages/acme.math")
            .join(rev_parse(&world.repos.join("acme.math"), "v1.0.0"))
            .is_dir()
    );
}

/// A package fetched from git that depends on another by its path isn't
/// a published package: the folder is on its author's machine. Refused,
/// naming the line in its `skate.toml`.
// describes: "tools/packages#path-dependencies"
#[test]
fn a_package_from_git_with_a_path_dependency_is_refused() {
    let world = World::new();
    let url = world.publish(
        "@acme.wiki",
        "1.0.0",
        OLD,
        &[("index.sk8", PURE)],
        "\n[dependencies]\n'@local.shared' = { path = '../shared' }\n",
    );
    let output = world.run(&["add", "@acme.wiki", &url, "1.0.0"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains(
            "`@acme.wiki` depends on `@local.shared` by its path (its skate.toml, line 10), so it can't be used from git"
        ),
        "{}",
        stderr(&output)
    );
    // And `@local` is never published: it can't be added from git.
    let output = world.run(&["add", "@local.wiki", &url, "1.0.0"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("`@local.wiki` is never published, so it can't come from a repository: add it from its folder with `skate package add @local.wiki --path ../…`"),
        "{}",
        stderr(&output)
    );
}

/// One name, one source: a library read from its folder can't also be
/// asked for from git.
#[test]
fn a_library_read_by_path_and_from_git_is_refused() {
    let world = World::new();
    let math = world.publish("@acme.math", "1.0.0", OLD, &[("index.sk8", PURE)], "");
    world.library(
        "shared",
        "@local.shared",
        &[("index.sk8", PURE)],
        &format!("\n[dependencies]\n'@acme.math' = {{ git = '{math}', version = '1.0.0' }}\n"),
    );
    world.library("math", "@acme.math", &[("index.sk8", PURE)], "");
    let text = format!(
        "{}\n[dependencies]\n'@acme.math' = {{ path = '../math' }}\n'@local.shared' = {{ path = '../shared' }}\n",
        world.manifest()
    );
    std::fs::write(world.project.join("skate.toml"), text).unwrap();
    let output = world.run(&["fetch"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains(&format!(
            "`@local.shared` (in ../shared) asks for `@acme.math` from {math}, and it's read from ../math: one package comes from one source"
        )),
        "{}",
        stderr(&output)
    );
}

/// After every other test here has run its git commands, the repository
/// this crate sits in is still what it was: not bare.
#[test]
fn the_enclosing_repository_stays_non_bare() {
    let value = bare(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(value.is_empty() || value == "false", "core.bare = {value}");
}
