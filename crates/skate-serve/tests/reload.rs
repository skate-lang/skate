//! Reloading a running server, the real program against a project in a
//! temporary directory, in the foreground and with `-d` (decisions:
//! *Serving: startup & reload*, and the reload part of *Daemon mode and
//! server control*; `docs/language.md` §12, "Reloading"), and what a
//! reload and a shutdown do to the WebSockets the server holds, and what
//! the log says of each (*WebSockets and pub/sub*, 18 and logging). Every
//! test holds a [`Cleanup`] before it starts a server, which kills
//! whatever is still running from the project's directory when the test
//! ends, however it ends.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::{CLOSE, Client};

/// Answers every request with `answer`, and `/slow` after three seconds.
fn answering(answer: &str) -> String {
    format!(
        "import @skate.http [Application, Request, Response];
import @skate.timestamp [Duration, Timestamp];

// Lets `span` pass.
constant pause = (span: Duration): void => {{
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {{}}
}};

constant respond = (context: {{}}, request: Request, response: Response): Response => {{
    if (request.url.path == '/slow') {{
        pause(Duration.fromSeconds(3));
    }}
    return response.setText('{answer}');
}};

export constant app = Application.create(context = {{}}, onRequest = respond);
"
    )
}

/// The `[daemon]` table the tests run with: files beside `skate.toml`.
const DAEMON: &str = "[profiles.production.daemon]\npidFile = 'app.pid'\nlogFile = 'app.log'\n";

/// A project in a new temporary directory, listening on a free port.
struct Project {
    dir: tempfile::TempDir,
    port: u16,
}

impl Project {
    /// `config` is the rest of `skate.toml`, after the address: lines
    /// before any heading are the server's (`workers = 4`).
    fn new(config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            dir,
            port: free_port(),
        };
        std::fs::create_dir_all(project.file("src")).unwrap();
        project.configure(project.port, config);
        project.write(index);
        project
    }

    /// Writes `skate.toml` again: the address on `port`, then `config`.
    fn configure(&self, port: u16, config: &str) {
        std::fs::write(
            self.file("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[profiles.production.server]\naddress = '127.0.0.1:{port}'\n{config}",
                skate_config::toolchain()
            ),
        )
        .unwrap();
    }

    /// Writes `src/index.sk8` again.
    fn write(&self, index: &str) {
        std::fs::write(self.file("src/index.sk8"), index).unwrap();
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `skate serve` with `args`, then the project, started from the
    /// system's temporary directory.
    fn serve(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .arg(self.path())
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
    }

    /// `skate serve -d`, expecting it to start: the server's process id.
    fn start(&self) -> u32 {
        let output = self.serve(&["-d"]);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        stderr
            .split("started in the background as process ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .unwrap_or_else(|| panic!("no startup line:\n{stderr}"))
            .parse()
            .unwrap()
    }

    /// `skate serve` in the foreground, once it's listening.
    fn foreground(&self) -> Foreground {
        self.foreground_of(self.path())
    }

    /// [`foreground`](Project::foreground) for `target`: the project, or
    /// a `.sk8r`.
    fn foreground_of(&self, target: &Path) -> Foreground {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(target)
            .current_dir(std::env::temp_dir())
            // Not the harness's own: a server that outlived its test
            // would hold it open.
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let log = Arc::new(Mutex::new(String::new()));
        let server = Foreground {
            child,
            log: Arc::clone(&log),
        };
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                log.lock().unwrap().push_str(&format!("{line}\n"));
            }
        });
        server.wait_for("listening on ");
        server
    }

    /// A GET, answered: the status and the body.
    fn get(&self, target: &str) -> (u16, String) {
        get(self.port, target)
    }

    /// The log file of a server in the background.
    fn log(&self) -> String {
        std::fs::read_to_string(self.file("app.log")).unwrap_or_default()
    }

    /// `skate serve reload`, for the project.
    fn reload(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg("reload")
            .arg(self.path())
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
    }
}

/// A GET on `port`, answered: the status and the body.
fn get(port: u16, target: &str) -> (u16, String) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response[9..12].parse().unwrap();
    (
        status,
        response.split_once("\r\n\r\n").unwrap().1.to_string(),
    )
}

/// A server in the foreground, its log read as it's written.
struct Foreground {
    child: Child,
    log: Arc<Mutex<String>>,
}

impl Foreground {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Waits for a log line whose message starts with `start`.
    fn wait_for(&self, start: &str) {
        let started = Instant::now();
        while !messages(&self.log()).iter().any(|m| m.starts_with(start)) {
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for a line starting {start:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Sends SIGTERM and waits for a clean exit; returns the log.
    fn stop(mut self) -> String {
        signal("TERM", self.child.id());
        let exit = self.child.wait().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let log = self.log();
        assert!(exit.success(), "{log}");
        log
    }
}

impl Drop for Foreground {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Each line's message: everything from column 47, after the time, the
/// level and the reference, which have fixed widths.
fn messages(log: &str) -> Vec<String> {
    log.lines()
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

/// The lines of `log` at `level`, as messages.
fn at(log: &str, level: &str) -> Vec<String> {
    log.lines()
        .filter(|line| line.get(25..32).map(str::trim_end) == Some(level))
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

/// The code the startup line names: `… (4 workers, production; version
/// 1, code 0123456789ab)`.
fn started_code(log: &str) -> String {
    let line = messages(log)
        .into_iter()
        .find(|m| m.starts_with("listening on "))
        .unwrap_or_else(|| panic!("no startup line:\n{log}"));
    let code = line
        .split("; version 1, code ")
        .nth(1)
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or_else(|| panic!("no code: {line}"))
        .to_string();
    assert!(
        code.len() == 12 && code.bytes().all(|b| b.is_ascii_hexdigit()),
        "{code}"
    );
    code
}

/// The code a `reloaded: version {version} (code …)` line names.
fn reloaded_code(log: &str, version: u64) -> String {
    let start = format!("reloaded: version {version} (code ");
    let line = messages(log)
        .into_iter()
        .find(|m| m.starts_with(&start))
        .unwrap_or_else(|| panic!("no {start:?}:\n{log}"));
    line[start.len()..start.len() + 12].to_string()
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Kills every process started from the project's directory when it's
/// dropped. The directory is unique, and every `skate serve` here is
/// given it, so it's on the command line of each server and of nothing
/// else.
struct Cleanup(PathBuf);

impl Cleanup {
    fn of(project: &Project) -> Cleanup {
        Cleanup(project.path().to_path_buf())
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = Command::new("pkill")
            .args(["-KILL", "-f", &self.0.display().to_string()])
            .status();
    }
}

/// How long to wait for what a server does: a reload compiles the
/// project, which a debug build takes its time over.
const WAIT: Duration = Duration::from_secs(15);

/// Waits up to [`WAIT`] for `done`.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < WAIT, "timed out waiting: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn signal(name: &str, pid: u32) {
    let status = Command::new("kill")
        .args([&format!("-{name}"), &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

/// SIGHUP to a server in the foreground reloads it (rather than stopping
/// it, as the signal's default would): the next request gets the changed
/// code's answer, and the log says the reload started, which version and
/// code serve now, what changed, and when the old version's last
/// request ended. A second reload with nothing changed says so, with the
/// same code.
#[test]
fn sighup_reloads_a_server_in_the_foreground() {
    let project = Project::new("", &answering("one"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "one".into()));
    project.write(&answering("two"));
    signal("HUP", server.pid());
    server.wait_for("version 1 has finished its last request");
    assert_eq!(project.get("/"), (200, "two".into()));

    let log = server.log();
    let first = started_code(&log);
    let second = reloaded_code(&log, 2);
    assert_ne!(first, second);
    let info = at(&log, "info");
    let from = info
        .iter()
        .position(|m| m.starts_with("reloading"))
        .unwrap_or_else(|| panic!("{log}"));
    assert_eq!(
        info[from],
        format!(
            "reloading (SIGHUP): reading {} and compiling the project",
            project.file("skate.toml").display()
        )
    );
    assert!(info[from + 1].starts_with("shared memory: "), "{log}");
    assert_eq!(
        info[from + 2..from + 4],
        [
            format!(
                "reloaded: version 2 (code {second}) serves new requests, and requests already running finish on version 1; changed: the code"
            ),
            "version 1 has finished its last request: its top-level values and connections are released".to_string(),
        ]
    );

    // The same files again: the same code, and nothing else changed.
    signal("HUP", server.pid());
    server.wait_for("version 2 has finished its last request");
    let log = server.log();
    assert!(
        at(&log, "info").contains(&format!(
            "reloaded: version 3 (code {second}) serves new requests, and requests already running finish on version 2; nothing changed but the top-level values, computed again"
        )),
        "{log}"
    );
    assert_eq!(project.get("/"), (200, "two".into()));
    let log = server.stop();
    assert!(at(&log, "error").is_empty(), "{log}");
}

/// `skate serve reload` checks the project, sends SIGHUP to the server
/// in the background named by the pid file, and says where to look; the
/// server's log file says the rest, and the next request gets the new
/// answer.
#[test]
fn skate_serve_reload_reloads_a_server_in_the_background() {
    let project = Project::new(DAEMON, &answering("one"));
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    assert_eq!(project.get("/"), (200, "one".into()));
    // Beside the pid file, what the server fixed as it started, for the
    // command to compare `skate.toml` with.
    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(project.file("app.pid.settings")).unwrap())
            .unwrap();
    assert_eq!(record["pid"], pid);
    let settings = record["settings"].as_array().unwrap();
    for (name, value) in [
        ("server.address", format!("127.0.0.1:{}", project.port)),
        ("limits.time", "'30s'".to_string()),
        (
            "daemon.pidFile",
            project.file("app.pid").display().to_string(),
        ),
    ] {
        assert!(
            settings.contains(&serde_json::json!([name, value])),
            "{record}"
        );
    }
    project.write(&answering("two"));
    let output = project.reload();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stdout), "");
    assert_eq!(
        text(&output.stderr),
        format!(
            "sent SIGHUP to process {pid}: it reloads while it goes on serving, and its log says when the new version serves, or why the old one goes on; a server started with `-d` logs to {}\n",
            project.file("app.log").display()
        )
    );
    eventually("the reload", || {
        project.log().contains("reloaded: version 2")
    });
    assert_eq!(project.get("/"), (200, "two".into()));
    assert!(
        messages(&project.log()).contains(&format!(
            "reloading (SIGHUP): reading {} and compiling the project",
            project.file("skate.toml").display()
        )),
        "{}",
        project.log()
    );
    // The record goes with the pid file.
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("stop")
        .arg(project.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!project.file("app.pid").exists());
    assert!(!project.file("app.pid.settings").exists());
}

/// A request is pinned to the version it started on: one running while
/// the reload happens finishes with the old answer, while a request made
/// after it gets the new one; the old version goes only once that
/// request has ended.
#[test]
fn a_request_running_through_a_reload_finishes_on_the_old_version() {
    let project = Project::new("workers = 4\n", &answering("old"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    let port = project.port;
    let slow = std::thread::spawn(move || get(port, "/slow"));
    // The slow request is running on version 1.
    std::thread::sleep(Duration::from_millis(300));
    project.write(&answering("new"));
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2");
    assert_eq!(project.get("/"), (200, "new".into()));
    assert!(
        !server.log().contains("version 1 has finished"),
        "{}",
        server.log()
    );
    assert_eq!(slow.join().unwrap(), (200, "old".into()));
    server.wait_for("version 1 has finished its last request");
    server.stop();
}

/// A reload with an error in the code keeps the old version serving.
/// `skate serve reload` finds the error first, shows it and sends
/// nothing; SIGHUP sent anyway is answered with the error in the log.
/// Once the code is fixed, the reload goes through.
#[test]
fn a_compile_error_keeps_the_old_version_serving() {
    let project = Project::new(DAEMON, &answering("one"));
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    project.write(&format!(
        "export constant count: integer = 'three';\n{}",
        answering("two")
    ));
    let output = project.reload();
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("error[E0304]"), "{stderr}");
    assert!(
        stderr.ends_with(&format!(
            "error: the project has errors\nnot reloading: nothing was sent to process {pid}, which goes on serving as it was\n"
        )),
        "{stderr}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!project.log().contains("reloading"), "{}", project.log());
    assert_eq!(project.get("/"), (200, "one".into()));

    signal("HUP", pid);
    eventually("the failure", || project.log().contains("reload failed"));
    let log = project.log();
    let errors = at(&log, "error");
    assert_eq!(
        errors[0],
        "reload failed, so version 1 keeps serving: the project has errors"
    );
    assert!(errors[1].starts_with("  error[E0304]"), "{log}");
    assert_eq!(project.get("/"), (200, "one".into()));

    project.write(&answering("two"));
    assert_eq!(project.reload().status.code(), Some(0));
    eventually("the reload", || {
        project.log().contains("reloaded: version 2")
    });
    assert_eq!(project.get("/"), (200, "two".into()));
}

/// A top-level value that fails only when it's computed (a `try` on a
/// profile parameter the new code wants and `skate.toml` doesn't give)
/// can't be seen by `skate serve reload`, which sends SIGHUP; the server
/// logs the failure, with its trace, and keeps the old version.
#[test]
fn a_top_level_failure_keeps_the_old_version_serving() {
    let project = Project::new(DAEMON, &answering("one"));
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    project.write(
        "import @skate.http [Application, Request, Response];
import @skate.process [ProfileParameters];

type Parameters = { greeting: string };

constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.all());

constant respond = (context: {}, request: Request, response: Response): Response =>
    response.setText(parameters.greeting);

export constant app = Application.create(context = {}, onRequest = respond);
",
    );
    let output = project.reload();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    eventually("the failure", || project.log().contains("reload failed"));
    let log = project.log();
    let errors = at(&log, "error");
    assert!(
        errors[0].starts_with(
            "reload failed, so version 1 keeps serving: computing the top-level values stopped: "
        ),
        "{log}"
    );
    assert!(log.contains("greeting"), "{log}");
    assert!(
        errors.iter().any(|line| line.contains("src/index.sk8:6")),
        "{log}"
    );
    assert!(alive(pid));
    assert_eq!(project.get("/"), (200, "one".into()));
}

/// A `skate.toml` that changes a setting fixed at start is refused, by
/// `skate serve reload` before anything is sent and by the server on
/// SIGHUP, each naming every one with its old and new values; the old
/// version keeps serving on the old address. Put back, the rest of the
/// change reloads. A `[websockets]` setting is one of them (decisions:
/// *WebSockets and pub/sub*, 14).
#[test]
fn a_setting_fixed_at_start_is_refused_naming_it() {
    let project = Project::new(DAEMON, &answering("one"));
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    let (old, new) = (project.port, free_port());
    let toml = project.file("skate.toml").display().to_string();
    let path = project.path().display().to_string();
    project.configure(
        new,
        &format!(
            "{DAEMON}\n[profiles.production.limits]\ntime = '5s'\n\n[profiles.production.websockets]\nmessage = '1MB'\n"
        ),
    );
    let output = project.reload();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stderr),
        format!(
            "error: {toml} changes settings the server reads only as it starts, under `[profiles.production]`:
    server.address: 127.0.0.1:{old} → 127.0.0.1:{new}
    limits.time: '30s' → '5s'
    websockets.message: '64KB' → '1MB'
  Restart the server to use them (`skate serve stop {path}`, then start it as before), or change them back to reload the rest
not reloading: nothing was sent to process {pid}, which goes on serving as it was
"
        )
    );

    // Only the address, sent anyway.
    project.configure(new, DAEMON);
    project.write(&answering("two"));
    signal("HUP", pid);
    eventually("the refusal", || project.log().contains("reload refused"));
    let log = project.log();
    assert_eq!(
        at(&log, "error"),
        [
            format!(
                "reload refused, so version 1 keeps serving: {toml} changes a setting the server reads only as it starts, under `[profiles.production]`. Restart the server to use it (`skate serve stop {path}`, then `skate serve -d {path}`), or change it back to reload the rest"
            ),
            format!("  server.address: 127.0.0.1:{old} → 127.0.0.1:{new}"),
        ]
    );
    assert_eq!(get(old, "/"), (200, "one".into()));

    // The address put back: the code reloads.
    project.configure(old, DAEMON);
    assert_eq!(project.reload().status.code(), Some(0));
    eventually("the reload", || {
        project.log().contains("reloaded: version 2")
    });
    assert_eq!(get(old, "/"), (200, "two".into()));
}

/// The settings a reload applies take effect for the requests after it:
/// a changed profile parameter reaches the program, `log.requests`
/// turned on writes an entry for each request, and `log.minimum_level`
/// lowered to `debug` lets the app's `debug` entries through. The log
/// names exactly what changed, and the code didn't.
#[test]
fn a_changed_profile_parameter_and_log_setting_apply() {
    let greeting = "import @skate.http [Application, Request, Response];
import @skate.log [log];
import @skate.process [ProfileParameters];

type Parameters = { greeting: string };

constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.all());

constant respond = (context: {}, request: Request, response: Response): Response => {
    log('debug', `greeting {parameters.greeting}`);
    return response.setText(parameters.greeting);
};

export constant app = Application.create(context = {}, onRequest = respond);
";
    let project = Project::new(
        "[profiles.production.parameters]\ngreeting = 'hello'\n",
        greeting,
    );
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    assert_eq!(project.get("/before"), (200, "hello".into()));
    project.configure(
        project.port,
        "[profiles.production.parameters]\ngreeting = 'bonjour'\n\n[profiles.production.log]\nminimum_level = 'debug'\nrequests = true\n",
    );
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2");
    assert_eq!(project.get("/after"), (200, "bonjour".into()));
    let log = server.stop();
    let code = started_code(&log);
    let messages = messages(&log);
    assert!(
        messages.contains(&format!(
            "reloaded: version 2 (code {code}) serves new requests, and requests already running finish on version 1; changed: parameters, log.minimum_level, log.requests"
        )),
        "{log}"
    );
    assert!(
        messages.iter().any(|m| m.starts_with("GET /after 200 ")),
        "{log}"
    );
    assert!(
        !messages.iter().any(|m| m.starts_with("GET /before ")),
        "{log}"
    );
    // The app's `debug` entry, written by the second request only, with
    // where it was written.
    assert_eq!(
        at(&log, "debug")
            .iter()
            .map(|m| m.split(" (").next().unwrap())
            .collect::<Vec<_>>(),
        ["greeting bonjour"],
        "{log}"
    );
}

/// The old version's resources go once its last request has ended: the
/// connection its top-level `Database` kept pooled is closed, which
/// SQLite shows by removing the database's WAL file, while the new
/// version's database is open. The files each version may open are its
/// own: the new one's `[files]` lists only its database, which its
/// requests open, and the old one's only its own.
#[test]
fn the_old_version_s_database_connection_is_closed() {
    let database = |file: &str| {
        format!(
            "import @skate.http [Application, Request, Response];
import @skate.sql [sql, Database];

constant db = Database.configure('sqlite:{file}') ?? panic('settings');

constant respond = (context: {{}}, request: Request, response: Response): Response => {{
    constant mode = db.one(string, sql`PRAGMA journal_mode = WAL`) ?? panic('wal');
    constant made = db.execute(sql`CREATE TABLE IF NOT EXISTS hits (n INTEGER)`) ?? panic('table');
    constant added = db.execute(sql`INSERT INTO hits VALUES (1)`) ?? panic('insert');
    return response.setText(`{{mode}} {{made.affectedRows}} {{added.affectedRows}} {file}`);
}};

export constant app = Application.create(context = {{}}, onRequest = respond);
"
        )
    };
    let project = Project::new("[files]\nwrite = ['old.sqlite']\n", &database("old.sqlite"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "wal 0 1 old.sqlite".into()));
    // Pooled, and so open, between requests.
    assert!(project.file("old.sqlite-wal").exists());
    project.write(&database("new.sqlite"));
    project.configure(project.port, "[files]\nwrite = ['new.sqlite']\n");
    signal("HUP", server.pid());
    server.wait_for("version 1 has finished its last request");
    assert!(!project.file("old.sqlite-wal").exists());
    assert_eq!(project.get("/"), (200, "wal 0 1 new.sqlite".into()));
    assert!(project.file("new.sqlite-wal").exists());
    let log = server.stop();
    assert!(
        messages(&log)
            .iter()
            .any(|m| m.starts_with("reloaded: version 2 ")
                && m.ends_with("; changed: the code, files")),
        "{log}"
    );
}

/// An app whose `onStart` adds a row to `starts.sqlite`, and whose
/// `onRequest` answers with how many there are: how often `onStart` ran.
/// `start` is the body `onStart` runs first.
fn counting_starts(start: &str) -> String {
    format!(
        "import @skate.http [Application, Request, Response];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

type Context = {{ db: Database }};

constant db = Database.configure('sqlite:starts.sqlite') ?? panic('settings');

// Lets `span` pass.
constant pause = (span: Duration): void => {{
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {{}}
}};

constant prepare = (context: Context): Result<void, Error> => {{
    {start}
    try context.db.execute(sql`CREATE TABLE IF NOT EXISTS starts (n INTEGER)`);
    try context.db.execute(sql`INSERT INTO starts VALUES (1)`);
    return ok();
}};

constant respond = (context: Context, request: Request, response: Response): Response => {{
    constant count = context.db.one(integer, sql`SELECT count(*) FROM starts`) ?? panic('count');
    return response.setText(`{{count}}`);
}};

export constant app = Application.create(context = Context({{ db }}), onRequest = respond, onStart = prepare);
"
    )
}

/// `skate.toml`'s lines for [`counting_starts`]'s database.
const STARTS: &str = "[files]\nwrite = ['starts.sqlite']\n";

/// `onStart` runs once per version, before its first request: once as
/// the server starts, not per request (1 after two requests, not 0 or
/// 2), and once more for the version a reload loads, which then serves
/// (decisions: *Application value*).
#[test]
fn on_start_runs_once_per_version() {
    let project = Project::new(STARTS, &counting_starts(""));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "1".into()));
    assert_eq!(project.get("/"), (200, "1".into()));
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2 ");
    assert_eq!(project.get("/"), (200, "2".into()));
    assert_eq!(project.get("/"), (200, "2".into()));
    server.stop();
}

/// A reload whose `onStart` fails keeps the old version serving, and the
/// log says why, with where it failed. Its failure came before its row,
/// so the count is still the first version's.
#[test]
fn a_failed_on_start_keeps_the_old_version_serving() {
    let project = Project::new(STARTS, &counting_starts(""));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "1".into()));
    project.write(&counting_starts(
        "try context.db.execute(sql`INSERT INTO missing VALUES (1)`);",
    ));
    signal("HUP", server.pid());
    server.wait_for("reload failed");
    assert_eq!(project.get("/"), (200, "1".into()));
    let log = server.stop();
    let errors = at(&log, "error");
    assert!(
        errors[0].starts_with(
            "reload failed, so version 1 keeps serving: the application's `onStart` failed: "
        ) && errors[0].contains("no such table: missing"),
        "{log}"
    );
    assert!(
        errors
            .iter()
            .any(|line| line.contains("at prepare (src/index.sk8:")),
        "{log}"
    );
}

/// A failed `onStart` stops the server as it starts, saying why and
/// where, as a top-level value that fails does.
#[test]
fn a_failed_on_start_stops_the_server() {
    let project = Project::new(
        STARTS,
        &counting_starts("try context.db.execute(sql`INSERT INTO missing VALUES (1)`);"),
    );
    let _cleanup = Cleanup::of(&project);
    let output = project.serve(&[]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("not starting: the application's `onStart` failed: ")
            && stderr.contains("no such table: missing")
            && stderr.contains("at prepare (src/index.sk8:"),
        "{stderr}"
    );
}

/// Under `-d`, `onStart` runs in the server before it says it's ready,
/// so one that fails fails the command, in the terminal, and leaves
/// nothing running.
#[test]
fn a_failed_on_start_fails_dash_d() {
    let project = Project::new(
        &format!("{STARTS}{DAEMON}"),
        &counting_starts("try context.db.execute(sql`INSERT INTO missing VALUES (1)`);"),
    );
    let _cleanup = Cleanup::of(&project);
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("not starting: the application's `onStart` failed: ")
            && stderr.contains("no such table: missing"),
        "{stderr}"
    );
    assert!(!project.file("app.pid").exists(), "{stderr}");
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", project.port)).is_err(),
        "something is listening"
    );
}

/// `onStart` is a run under the request limits: one over `[limits] time`
/// is a failed load, as a top-level value over it would be.
#[test]
fn an_on_start_over_the_time_limit_fails_the_load() {
    let project = Project::new(
        &format!("{STARTS}[profiles.production.limits]\ntime = '1s'\n"),
        &counting_starts("pause(Duration.fromSeconds(5));"),
    );
    let _cleanup = Cleanup::of(&project);
    let output = project.serve(&[]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(
            "not starting: the application's `onStart` failed: stopped after 1 s, the time limit for a run"
        ),
        "{stderr}"
    );
}

/// SIGHUPs that come while a reload is loading make one more reload
/// once it has finished, however many there are, and never two at once:
/// the server ends up on the files as they were at the last signal.
#[test]
fn sighups_while_reloading_make_one_more_reload() {
    // Its top level takes two seconds, so the signals come while it
    // loads.
    let slow = |answer: &str| {
        answering(answer).replace(
            "export constant app",
            "constant loaded: integer = (): integer => {
    pause(Duration.fromSeconds(2));
    return 1;
}();

export constant app",
        )
    };
    let project = Project::new("", &answering("one"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    project.write(&slow("two"));
    signal("HUP", server.pid());
    server.wait_for("reloading (SIGHUP)");
    project.write(&slow("three"));
    signal("HUP", server.pid());
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 3");
    assert_eq!(project.get("/"), (200, "three".into()));
    // No fourth: the two signals made one reload.
    std::thread::sleep(Duration::from_millis(500));
    let log = server.stop();
    let info = at(&log, "info");
    assert_eq!(
        info.iter()
            .filter(|m| m.starts_with("SIGHUP while reloading"))
            .collect::<Vec<_>>(),
        [
            "SIGHUP while reloading: another reload starts when this one finishes, so the server ends up on the files as they are then",
            "SIGHUP while reloading: a reload is already waiting to start when this one finishes",
        ]
    );
    assert_eq!(
        info.iter()
            .filter(|m| m.starts_with("reloading (SIGHUP)"))
            .count(),
        2,
        "{log}"
    );
    assert!(!log.contains("version 4"), "{log}");
}

/// A server running a `.sk8r` reloads it from the disk: a new build
/// copied over it serves after SIGHUP.
#[test]
fn a_compiled_file_is_read_again() {
    let project = Project::new("", &answering("one"));
    let _cleanup = Cleanup::of(&project);
    let built = build(&project);
    let server = project.foreground_of(&built);
    assert_eq!(project.get("/"), (200, "one".into()));
    project.write(&answering("two"));
    build(&project);
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2");
    assert_eq!(project.get("/"), (200, "two".into()));
    let log = server.stop();
    assert!(
        messages(&log).contains(&format!("reloading (SIGHUP): reading {}", built.display())),
        "{log}"
    );
}

/// Builds the project into `app.sk8r` beside its `skate.toml`, as
/// `skate build` does.
fn build(project: &Project) -> PathBuf {
    let built = skate_semantics::Project::from_config(&project.file("skate.toml")).unwrap();
    let file = project.file("app.sk8r");
    std::fs::write(&file, skate_program::compile(&built).unwrap().to_bytes()).unwrap();
    file
}

/// With no server to reload, `skate serve reload` says so and exits
/// with 3, as `status` does for a server that isn't running; a profile
/// with no pid file is asked for one (E0722), in either place for
/// `--profile`.
#[test]
fn reload_without_a_server_says_so() {
    let project = Project::new(DAEMON, &answering("one"));
    let output = project.reload();
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        text(&output.stderr),
        format!(
            "error: not running: there's no pid file {}, so there's no server to reload. Start one with `skate serve -d {}`\n",
            project.file("app.pid").display(),
            project.path().display()
        )
    );
    let project = Project::new(
        "[profiles.qa.server]\naddress = '127.0.0.1:0'\nworkers = 2\nqueue = { capacity = 16, wait = '5s' }\nshutdown_timeout = '5s'\n\n[profiles.qa.limits]\ntime = '10s'\nmemory = '64MB'\nshared = '96MB'\nbody = '1MB'\n\n[profiles.qa.websockets]\nmaximum = 64\nmessage = '16KB'\nstate = '4KB'\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.log]\nminimum_level = 'debug'\nrequests = true\n[profiles.qa.timers]\nmaximum = 100000\n[profiles.qa.subscriptions]\nmaximum = 10000\nmessage = '64KB'\nbuffer = '1MB'\n",
        &answering("one"),
    );
    for args in [["reload", "--profile", "qa"], ["--profile", "qa", "reload"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .arg(project.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(
            text(&output.stderr).starts_with("error[E0722]: `skate serve reload` finds the server through its pid file, and profile `qa` names none"),
            "{}",
            text(&output.stderr)
        );
    }
}

/// Whether a process with this id exists.
fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// The process's resident memory, in bytes.
fn resident(pid: u32) -> u64 {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    text(&output.stdout).trim().parse::<u64>().unwrap() * 1024
}

/// The process's threads.
fn threads(pid: u32) -> usize {
    if let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) {
        return status
            .lines()
            .find_map(|line| line.strip_prefix("Threads:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
    }
    // macOS: a heading, then a line for each thread.
    let output = Command::new("ps")
        .args(["-M", "-p", &pid.to_string()])
        .output()
        .unwrap();
    text(&output.stdout).lines().count() - 1
}

/// [`answering`] `{answer} 200000`, from a top-level constant of about
/// 3 MB, copied by each worker that reads it.
fn large(answer: usize) -> String {
    answering(&answer.to_string())
        .replace(
            "export constant app",
            "constant numbers = (): integer[] => {
    mutable all: integer[] = [];
    while (all.length < 200_000) {
        all.push(all.length);
    }
    return all;
}();

export constant app",
        )
        .replace(
            &format!("response.setText('{answer}')"),
            &format!("response.setText(`{answer} {{numbers.length}}`)"),
        )
}

/// A reload whose constants would take more than `[limits] shared`
/// keeps the old version serving, and the log gives E0720 in full,
/// with the fixes; the limit raised again, the reload goes through.
#[test]
fn constants_over_the_shared_limit_keep_the_old_version_serving() {
    let project = Project::new("workers = 4\n", &large(1));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "1 200000".into()));
    project.write(&large(2));
    project.configure(
        project.port,
        "workers = 4\n\n[profiles.production.limits]\nshared = '1MB'\n",
    );
    signal("HUP", server.pid());
    server.wait_for("reload failed");
    let log = server.log();
    let errors = at(&log, "error");
    assert_eq!(
        errors[0],
        "reload failed, so version 1 keeps serving: the top-level constants would take more memory than `[limits] shared` allows"
    );
    assert!(
        errors[1].starts_with("  error[E0720]: the top-level constants would take "),
        "{log}"
    );
    assert!(
        errors.iter().any(|line| line.contains("shared = '")),
        "{log}"
    );
    assert_eq!(project.get("/"), (200, "1 200000".into()));
    project.configure(project.port, "workers = 4\n");
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2");
    assert_eq!(project.get("/"), (200, "2 200000".into()));
    server.stop();
}

/// Many reloads while requests keep coming leave nothing behind: every
/// replaced version says it has gone, and the server's threads and
/// memory after the last reload are what they were after the first few,
/// though each version's constants take megabytes on every worker.
#[test]
fn many_reloads_under_load_leave_nothing_behind() {
    let project = Project::new("workers = 4\n", &large(1));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    let pid = server.pid();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let load: Vec<_> = (0..4)
        .map(|_| {
            let (stop, port) = (Arc::clone(&stop), project.port);
            std::thread::spawn(move || {
                let mut answered = 0;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let (status, body) = get(port, "/");
                    assert_eq!(status, 200, "{body}");
                    assert!(body.ends_with(" 200000"), "{body}");
                    answered += 1;
                }
                answered
            })
        })
        .collect();
    const RELOADS: usize = 20;
    let mut early = (0, 0);
    for version in 2..=RELOADS + 1 {
        project.write(&large(version));
        signal("HUP", pid);
        server.wait_for(&format!("reloaded: version {version} "));
        if version == 6 {
            std::thread::sleep(Duration::from_millis(300));
            early = (resident(pid), threads(pid));
        }
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    for thread in load {
        assert!(thread.join().unwrap() > 0);
    }
    assert_eq!(project.get("/"), (200, format!("{} 200000", RELOADS + 1)));
    // Every replaced version has gone.
    server.wait_for(&format!("version {RELOADS} has finished its last request"));
    std::thread::sleep(Duration::from_millis(300));
    let log = server.log();
    let gone = messages(&log)
        .iter()
        .filter(|m| {
            m.ends_with(
                "has finished its last request: its top-level values and connections are released",
            )
        })
        .count();
    assert_eq!(gone, RELOADS, "{log}");
    let late = (resident(pid), threads(pid));
    // Fifteen more versions, each 3 MB on each of 4 workers: kept, they
    // would add 180 MB.
    assert!(
        late.0 < early.0 + 60 * 1024 * 1024,
        "resident memory grew from {} to {} bytes",
        early.0,
        late.0
    );
    assert!(
        late.1 <= early.1 + 2,
        "threads grew from {} to {}",
        early.1,
        late.1
    );
    server.stop();
}

// ---- WebSockets across a reload, a shutdown, and in the log ----
//
// The connections' own cases (frames, limits, the 1012 spread under a
// clock the test moves) are in `crates/skate-runtime/tests/websocket.rs`;
// the corpus app under a real server is `websocket.rs` here; status's
// counts are in `daemon.rs`.

/// Accepts a WebSocket on any path. Its functions log which code they
/// are, `old` or `new`: `onOpen` says `welcome`, each message is
/// answered with the code's name (after three seconds for `wait`),
/// and `onClose` logs the code it closed with. `onStart` sets a timer an
/// hour away, named for the code, which a released version drops.
fn chat(code: &str) -> String {
    format!(
        "import @skate.http [Application, Closed, Request, Response, WebSocket, WebSocketHandler];
import @skate.log [log];
import @skate.process [Timers];
import @skate.timestamp [Duration, Timestamp];

constant timers = Timers.create();

constant remind = (context: {{}}): Result<void, Error> => ok();

constant opened = (context: {{}}, socket: WebSocket, state: {{}}): Result<{{}}, Error> => {{
    log('info', 'opened on the {code} code');
    try socket.sendText('welcome');
    return ok(state);
}};

constant answer = (context: {{}}, socket: WebSocket, state: {{}}, text: string): Result<{{}}, Error> => {{
    if (text == 'wait') {{
        constant until = Timestamp.now() + Duration.fromSeconds(3);
        while (Timestamp.now() < until) {{}}
    }}
    try socket.sendText(`{code}: {{text}}`);
    return ok(state);
}};

constant goodbye = (context: {{}}, socket: WebSocket, state: {{}}, closed: Closed): Result<void, Error> => {{
    log('info', `goodbye {{closed.code}} from the {code} code`);
    return ok();
}};

constant handler = WebSocketHandler.create(onOpen = opened, onTextMessage = answer, onClose = goodbye);

constant prepare = (context: {{}}): Result<void, Error> => {{
    timers.set('{code}-reminder', Timestamp.now() + Duration.fromSeconds(3600), {{}}, remind);
    return ok();
}};

constant respond = (context: {{}}, request: Request, response: Response): Response =>
    response.upgrade(request, handler, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(context = {{}}, onRequest = respond, onStart = prepare);
"
    )
}

/// A WebSocket on `server`'s `path`, once `onOpen` has said `welcome`.
fn open(project: &Project, path: &str) -> Client {
    let mut client = Client::connect(project.port, path, "");
    assert_eq!(client.read(), "welcome");
    client
}

/// Waits for `client`'s close, answers it as a browser does, and gives
/// its code and when it came.
fn closed_at(mut client: Client) -> (u16, Instant) {
    let frame = client
        .frame_within(Duration::from_secs(10))
        .expect("a close within ten seconds");
    let when = Instant::now();
    assert_eq!(frame.opcode, CLOSE, "{frame:?}");
    let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
    client.close(code, "");
    (code, when)
}

/// A reload with two WebSockets open closes both with 1012, spread
/// evenly over the window (here `shutdown_timeout`, 2s, shorter than ten
/// seconds): the second a second after the first, not both at once and
/// not two seconds apart. Each `onClose` runs on the old code; a
/// handshake made after the reload, while the second is still open, runs
/// the new code; the reload line counts the connections, and the line
/// saying version 1 has gone comes after both closes, followed by the
/// timer it drops (decisions: *WebSockets and pub/sub*, 18; *Serving:
/// startup & reload*).
#[test]
fn a_reload_closes_the_old_versions_websockets_1012_spread_out() {
    let project = Project::new("shutdown_timeout = '2s'\n", &chat("old"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    let mut first = open(&project, "/first");
    first.text("hi");
    assert_eq!(first.read(), "old: hi");
    let second = open(&project, "/second");
    let waiting = [first, second].map(|client| std::thread::spawn(move || closed_at(client)));

    project.write(&chat("new"));
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2 ");
    let mut new = open(&project, "/third");
    new.text("hi");
    assert_eq!(new.read(), "new: hi");
    let answered = Instant::now();
    let [(first, at_first), (second, at_second)] = waiting.map(|thread| thread.join().unwrap());
    assert_eq!((first, second), (1012, 1012));
    assert!(
        answered < at_second,
        "the second closed before the new one answered"
    );
    let apart = at_second - at_first;
    assert!(
        apart >= Duration::from_millis(800) && apart <= Duration::from_millis(1500),
        "closed {apart:?} apart"
    );

    server.wait_for("version 1: 1 timer that hadn't fired was dropped (old-reminder)");
    let log = server.log();
    let info = at(&log, "info");
    let code = reloaded_code(&log, 2);
    assert!(
        info.contains(&format!(
            "reloaded: version 2 (code {code}) serves new requests, and requests already running finish on version 1; closing 2 connections of version 1 over 2s (code 1012); changed: the code"
        )),
        "{log}"
    );
    let goodbyes: Vec<usize> = info
        .iter()
        .enumerate()
        .filter(|(_, m)| m.starts_with("goodbye "))
        .map(|(i, _)| i)
        .collect();
    let said: Vec<&str> = goodbyes
        .iter()
        .map(|&i| info[i].split(" (src/").next().unwrap())
        .collect();
    assert_eq!(
        said,
        [
            "goodbye 1012 from the old code",
            "goodbye 1012 from the old code"
        ]
    );
    let released = info
        .iter()
        .position(|m| m.starts_with("version 1 has finished its last request"))
        .unwrap_or_else(|| panic!("{log}"));
    assert!(released > goodbyes[1], "{log}");
    assert_eq!(
        info[released + 1],
        "version 1: 1 timer that hadn't fired was dropped (old-reminder)"
    );
    drop(new);
    server.stop();
}

/// A reload that fails closes nothing: the connection keeps working on
/// the old code, and nothing says it's closing.
#[test]
fn a_failed_reload_closes_no_websocket() {
    let project = Project::new("", &chat("old"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    let mut client = open(&project, "/");
    project.write(&format!(
        "export constant count: integer = 'three';\n{}",
        chat("new")
    ));
    signal("HUP", server.pid());
    server.wait_for("reload failed, so version 1 keeps serving");
    client.text("still here");
    assert_eq!(client.read(), "old: still here");
    assert_eq!(client.frame_within(Duration::from_millis(500)), None);
    let log = server.log();
    assert!(!log.contains("closing"), "{log}");
    assert!(!log.contains("goodbye"), "{log}");
    client.close(1000, "");
    server.stop();
}

/// A reload closes a connection running an event only once the event
/// has ended: what it sends arrives before the 1012, though the reload
/// had asked for the close while it ran.
#[test]
fn a_reload_lets_a_websockets_event_in_flight_finish_first() {
    let project = Project::new("", &chat("old"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    let mut client = open(&project, "/");
    client.text("wait");
    std::thread::sleep(Duration::from_millis(200));
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2 ");
    assert_eq!(client.read(), "old: wait");
    assert_eq!(closed_at(client).0, 1012);
    server.wait_for("goodbye 1012 from the old code");
    server.stop();
}

/// SIGTERM sends each WebSocket 1001, and each one's `onClose` runs
/// before the server stops (decisions: *WebSockets and pub/sub*, 18).
#[test]
fn shutdown_closes_each_websocket_1001_and_runs_its_on_close() {
    let project = Project::new("", &chat("old"));
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    let clients = [open(&project, "/a"), open(&project, "/b")];
    let waiting = clients.map(|client| std::thread::spawn(move || closed_at(client).0));
    let log = server.stop();
    let codes = waiting.map(|thread| thread.join().unwrap());
    assert_eq!(codes, [1001, 1001]);
    let goodbyes: Vec<String> = at(&log, "info")
        .into_iter()
        .filter(|m| m.starts_with("goodbye "))
        .map(|m| m.split(" (src/").next().unwrap().to_string())
        .collect();
    assert_eq!(
        goodbyes,
        [
            "goodbye 1001 from the old code",
            "goodbye 1001 from the old code"
        ]
    );
}

/// Each line as (level, reference, message), with each duration in a
/// server line written `T`: `GET / 101 Tms`, `after T:`.
fn entries(log: &str) -> Vec<(String, String, String)> {
    log.lines()
        .filter_map(|line| {
            let level = line.get(25..32)?.trim_end().to_string();
            let reference = line.get(33..45)?.to_string();
            let mut message = line.get(46..)?.to_string();
            if let Some((before, after)) = message.split_once(" after ")
                && let Some((_, rest)) = after.split_once(':')
            {
                message = format!("{before} after T:{rest}");
            }
            if let Some(head) = message.strip_suffix("ms")
                && let Some((before, number)) = head.rsplit_once(' ')
                && number.bytes().all(|b| b.is_ascii_digit())
            {
                message = format!("{before} Tms");
            }
            if let Some((said, _)) = message.split_once(" (src/") {
                message = said.to_string();
            }
            Some((level, reference, message))
        })
        .collect()
}

/// With `log.requests` on, every line of one connection carries the
/// handshake's reference, from the handshake to its end, and another
/// connection's lines carry another: the 101, `onOpen`'s line, `onClose`'s
/// and the end line counting the messages each way (2 received, 3 sent,
/// not 3 and 2). A message over `websockets.message` is closed 1009 with
/// a warning naming the setting, whatever `log.requests` says
/// (decisions: *WebSockets and pub/sub*, logging).
#[test]
fn each_websockets_lines_carry_its_one_reference() {
    let project = Project::new(
        "\n[profiles.production.log]\nrequests = true\n\n[profiles.production.websockets]\nmessage = '1KB'\n",
        &chat("old"),
    );
    let _cleanup = Cleanup::of(&project);
    let server = project.foreground();
    let mut talker = open(&project, "/talk");
    for text in ["one", "two"] {
        talker.text(text);
        assert_eq!(talker.read(), format!("old: {text}"));
    }
    talker.close(1000, "done");
    assert_eq!(closed_at(talker).0, 1000);
    server.wait_for("GET /talk closed 1000");
    let mut big = open(&project, "/big");
    big.text(&"x".repeat(1025));
    assert_eq!(closed_at(big).0, 1009);
    server.wait_for("GET /big closed 1009 after ");
    eventually("the end of /big", || {
        server.log().matches("GET /big closed 1009").count() == 2
    });
    let log = server.stop();

    let entries = entries(&log);
    let of = |path: &str| -> (String, Vec<(String, String)>) {
        let reference = entries
            .iter()
            .find(|(_, _, m)| m.starts_with(&format!("GET {path} 101")))
            .unwrap_or_else(|| panic!("no handshake for {path}:\n{log}"))
            .1
            .clone();
        let lines = entries
            .iter()
            .filter(|(_, r, _)| *r == reference)
            .map(|(level, _, message)| (level.clone(), message.clone()))
            .collect();
        (reference, lines)
    };
    let pairs = |lines: &[(&str, &str)]| -> Vec<(String, String)> {
        lines
            .iter()
            .map(|(l, m)| (l.to_string(), m.to_string()))
            .collect()
    };
    let (talking, lines) = of("/talk");
    assert_eq!(
        lines,
        pairs(&[
            ("info", "GET /talk 101 Tms"),
            ("info", "opened on the old code"),
            ("info", "goodbye 1000 from the old code"),
            ("info", "GET /talk closed 1000 after T: 2 received, 3 sent"),
        ])
    );
    let (bigs, lines) = of("/big");
    assert_eq!(
        lines,
        pairs(&[
            ("info", "GET /big 101 Tms"),
            ("info", "opened on the old code"),
            (
                "warning",
                "GET /big closed 1009 after T: a message was over websockets.message (1KB)"
            ),
            ("info", "goodbye 1009 from the old code"),
            ("info", "GET /big closed 1009 after T: 0 received, 1 sent"),
        ])
    );
    assert_ne!(talking, bigs);
}
