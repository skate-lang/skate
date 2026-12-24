//! Checks that a new project works as `skate init` wrote it: every kind
//! of project, started in every kind of directory, is run through the
//! real tools.
//! `skate check` finds nothing (no error, lint or layout), `skate test`
//! passes, `skate build` builds a web app, and `skate serve` serves its
//! page, its JSON and its stylesheet. A library is refused by `build`
//! and `serve`, saying it's a library.
//!
//! The other programs aren't this crate's, so they're found beside
//! `skate-init` in the build directory. `make test`, which the hooks and
//! the release run, builds them all; `cargo test -p skate-init` uses
//! whichever were built last.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

/// A sibling program, or a failure saying how to build it.
fn program(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_skate-init")).with_file_name(name);
    assert!(
        path.is_file(),
        "`{name}` isn't built beside `skate-init`: run the tests as the hooks do, `make test`, or `cargo build --workspace --bins` first"
    );
    path
}

fn run(name: &str, cwd: &Path, args: &[&str]) -> Output {
    Command::new(program(name))
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}

/// `git`, unaffected by any repository the tests themselves run in.
fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .expect("git is installed");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Web,
    Library,
}

/// Where the project is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// `skate init app`: a directory that isn't there.
    New,
    /// `skate init work/app`: nor are its parents.
    Nested,
    /// `skate init app` on an empty directory.
    Empty,
    /// `skate init .` in an empty directory.
    Here,
    /// A cloned repository: a README, a `.gitignore` and a licence,
    /// which are left as they are.
    Cloned,
    /// A repository with nothing in it, whose `.gitignore` `skate init`
    /// writes.
    Repository,
}

const KINDS: [Kind; 2] = [Kind::Web, Kind::Library];

const TARGETS: [Target; 6] = [
    Target::New,
    Target::Nested,
    Target::Empty,
    Target::Here,
    Target::Cloned,
    Target::Repository,
];

/// The web starter's settings, exactly.
fn web_toml() -> String {
    format!(
        "# This project's settings. `skate explain config` prints every setting
# with what it does and its default.

[project]
# The Skate version this project runs on.
skate = '{}'

# The program can't open a file or connect anywhere until this file
# allows it, under `[files]` and `[network]`. Both built-in profiles
# listen on 127.0.0.1:8080, and `development` adds detailed error pages.
",
        skate_config::read_current_minor()
    )
}

/// The library starter's, named `@acme.ledger`: not the name the
/// starter is written with, so a missed substitution can't pass.
fn library_toml() -> String {
    format!(
        "# This library's settings. `skate explain config` prints every setting
# with what it does and its default.

[project]
# The Skate version this library runs on.
skate = '{}'

# This section makes the project a library, which other projects add
# with `skate package add`.
[package]
name = '@acme.ledger'
version = '0.1.0'
# The files that other projects may import:
# `import @acme.ledger [greet];` imports from `src/index.sk8`.
exports = ['index']
",
        skate_config::read_current_minor()
    )
}

const CLONED_README: &str = "# App\n\nCloned with a README.\n";
const CLONED_GITIGNORE: &str = "/target\n";
const CLONED_LICENSE: &str = "MIT\n";

/// Every file under `dir` but `.git`'s, relative to it, sorted.
fn files_under(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().is_some_and(|name| name == ".git") {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

/// Starts the project in a fresh directory as `target` says; returns
/// that directory (kept until it's dropped) and the project's.
fn start(kind: Kind, target: Target) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let app = root.path().join("app");
    let (cwd, directory) = match target {
        Target::New => (root.path().to_path_buf(), "app"),
        Target::Nested => (root.path().to_path_buf(), "work/app"),
        Target::Empty => {
            std::fs::create_dir(&app).unwrap();
            (root.path().to_path_buf(), "app")
        }
        Target::Here => {
            std::fs::create_dir(&app).unwrap();
            (app.clone(), ".")
        }
        Target::Cloned => {
            std::fs::create_dir(&app).unwrap();
            git(&app, &["init", "--quiet"]);
            std::fs::write(app.join("README.md"), CLONED_README).unwrap();
            std::fs::write(app.join(".gitignore"), CLONED_GITIGNORE).unwrap();
            std::fs::write(app.join("LICENSE"), CLONED_LICENSE).unwrap();
            (root.path().to_path_buf(), "app")
        }
        Target::Repository => {
            std::fs::create_dir(&app).unwrap();
            git(&app, &["init", "--quiet"]);
            (root.path().to_path_buf(), "app")
        }
    };
    let mut args = vec![directory];
    if kind == Kind::Library {
        args.extend(["--kind", "library", "--name", "@acme.ledger"]);
    }
    let output = run("skate-init", &cwd, &args);
    assert!(output.status.success(), "{}", said(&output));
    let project = match target {
        Target::Nested => root.path().join("work/app"),
        _ => app,
    };
    (root, project)
}

/// One combination, through every tool.
fn works(kind: Kind, target: Target) {
    let case = format!("{kind:?} in {target:?}");
    let (_root, project) = start(kind, target);

    // 1. Exactly the starter's files, and what was there left alone.
    let mut expected: Vec<&str> = match kind {
        Kind::Web => vec![
            ".gitignore",
            "README.md",
            "assets/site.css",
            "skate.toml",
            "src/index.sk8",
            "src/index.test.sk8",
        ],
        Kind::Library => vec![
            ".gitignore",
            "README.md",
            "skate.toml",
            "src/index.sk8",
            "src/index.test.sk8",
        ],
    };
    if target == Target::Cloned {
        expected.push("LICENSE");
        expected.sort();
    }
    assert_eq!(files_under(&project), expected, "{case}");
    let read = |path: &str| std::fs::read_to_string(project.join(path)).unwrap();
    let toml = match kind {
        Kind::Web => web_toml(),
        Kind::Library => library_toml(),
    };
    assert_eq!(read("skate.toml"), toml, "{case}");
    if target == Target::Cloned {
        assert_eq!(read("README.md"), CLONED_README, "{case}");
        assert_eq!(read(".gitignore"), CLONED_GITIGNORE, "{case}");
        assert_eq!(read("LICENSE"), CLONED_LICENSE, "{case}");
    } else {
        // Titled with the directory's name, `.` included.
        assert!(read("README.md").starts_with("# app\n\n"), "{case}");
    }

    // 2. Nothing for `skate check` to say: errors, lints, layout and
    // notices are all diagnostics.
    let output = run("skate-check", &project, &["--format", "json"]);
    assert!(output.status.success(), "{case}: {}", said(&output));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["diagnostics"], serde_json::json!([]), "{case}");

    // 3. Its tests pass.
    let output = run("skate-test", &project, &["--format", "json"]);
    assert!(output.status.success(), "{case}: {}", said(&output));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let tests = match kind {
        Kind::Web => 5,
        Kind::Library => 1,
    };
    assert_eq!(json["passed"], tests, "{case}: {json}");
    assert_eq!(json["failed"], 0, "{case}: {json}");

    // 4. A web app builds, and its `.gitignore` keeps the result out of
    // git; a library is used from its source.
    let output = run("skate-build", &project, &[]);
    match kind {
        Kind::Web => {
            assert!(output.status.success(), "{case}: {}", said(&output));
            assert!(project.join("app.sk8r").is_file(), "{case}");
        }
        Kind::Library => {
            assert_eq!(output.status.code(), Some(1), "{case}");
            assert!(
                said(&output).contains("this project is a library, `@acme.ledger`"),
                "{case}: {}",
                said(&output)
            );
        }
    }
    if target == Target::Repository {
        let mut untracked: Vec<String> = git(
            &project,
            &["status", "--porcelain", "--untracked-files=all"],
        )
        .lines()
        .map(|line| line.trim_start_matches("?? ").to_string())
        .collect();
        untracked.sort();
        assert_eq!(untracked, expected, "{case}: only the starter is untracked");
    }

    // 5. A web app serves its page, its JSON and its stylesheet, as the
    // README says to run it; a library says it has nothing to serve.
    match kind {
        Kind::Web => serves(&case, &project),
        Kind::Library => {
            let output = run("skate-serve", &project, &[]);
            assert_eq!(output.status.code(), Some(1), "{case}");
            assert!(
                said(&output).contains("not starting: this project is a library, `@acme.ledger`"),
                "{case}: {}",
                said(&output)
            );
        }
    }
}

/// A response, taken apart.
struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A `GET` as a browser on this machine sends it: `Host` is the address,
/// one the development profile answers for.
fn get(address: &str, path: &str, headers: &str) -> Response {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {address}\r\n{headers}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let mut lines = head.lines();
    let status = lines.next().unwrap()[9..12].parse().unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    Response {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

/// Stops the server however the test ends.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serves(case: &str, project: &Path) {
    // The starter listens on 8080, which a test can't count on being
    // free: these lines are the test's, and everything served is the
    // generated code.
    let config = project.join("skate.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[profiles.development.server]\naddress = '127.0.0.1:0'\n");
    std::fs::write(&config, text).unwrap();

    let mut child = Command::new(program("skate-serve"))
        .args(["--profile", "development"])
        .current_dir(project)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let _server = Server(child);
    let mut log = String::new();
    let mut address = None;
    for line in BufReader::new(stderr).lines() {
        let line = line.unwrap();
        log.push_str(&line);
        log.push('\n');
        if let Some((_, rest)) = line.split_once("listening on http://") {
            address = Some(rest.split(' ').next().unwrap().to_string());
            break;
        }
    }
    let address = address.unwrap_or_else(|| panic!("{case}: didn't start:\n{log}"));

    let page = get(&address, "/", "");
    assert_eq!(page.status, 200, "{case}");
    assert_eq!(
        page.header("content-type"),
        Some("text/html; charset=utf-8"),
        "{case}"
    );
    let html = String::from_utf8(page.body).unwrap();
    assert!(html.starts_with("<!DOCTYPE html>\n"), "{case}: {html}");
    assert!(html.contains("<title>Hello</title>"), "{case}: {html}");
    assert!(
        html.contains("<link rel=\"stylesheet\" href=\"/site.css\" />"),
        "{case}: {html}"
    );
    assert!(html.contains("<h1>Hello, world!</h1>"), "{case}: {html}");

    let greeting = get(&address, "/greetings/Ada", "");
    assert_eq!(greeting.status, 200, "{case}");
    assert_eq!(
        greeting.header("content-type"),
        Some("application/json"),
        "{case}"
    );
    assert_eq!(
        greeting.body, br#"{"greeting":"Hello","name":"Ada"}"#,
        "{case}"
    );

    let stylesheet = get(&address, "/site.css", "");
    assert_eq!(stylesheet.status, 200, "{case}");
    assert_eq!(
        stylesheet.header("content-type"),
        Some("text/css; charset=utf-8"),
        "{case}"
    );
    assert_eq!(
        stylesheet.body,
        std::fs::read(project.join("assets/site.css")).unwrap(),
        "{case}"
    );
    let tag = stylesheet.header("etag").expect("an etag").to_string();
    let again = get(&address, "/site.css", &format!("If-None-Match: {tag}\r\n"));
    assert_eq!(again.status, 304, "{case}");
    assert!(again.body.is_empty(), "{case}");

    assert_eq!(get(&address, "/missing", "").status, 404, "{case}");
}

/// Every kind in every kind of directory: twelve combinations, each
/// independent, so they run side by side.
#[test]
fn every_starter_works() {
    std::thread::scope(|scope| {
        for kind in KINDS {
            for target in TARGETS {
                scope.spawn(move || works(kind, target));
            }
        }
    });
}
