//! Reloading a running server, the real program against a project in a
//! temporary directory, in the foreground and with `-d` (decisions:
//! *Serving: startup & reload*, and the reload part of *Daemon mode and
//! server control*; `tools/reloading`). What a reload
//! does to the WebSockets the server holds is in `websocket.rs`. Every
//! test holds a [`Cleanup`] before it starts a server, which kills the
//! one still holding the project's pid file when the test ends, however
//! it ends; a [`Foreground`] kills its own.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod cleanup;
mod client;

use cleanup::Cleanup;
use client::{address, socket_in};

/// Answers every request with `answer`, and `/slow` after three seconds.
fn make_answering_app(answer: &str) -> String {
    format!(
        "import @skate.http [Application, Request, Response];
import @skate.timestamp [Duration, Timestamp];

// Lets `span` pass.
constant pause = (span: Duration): void => {{
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {{}}
}};

constant respond = (request: Request, response: Response, context: {{}}): Response => {{
    if (request.url.path == '/slow') {{
        pause(Duration.fromSeconds(3));
    }}
    return response.setText('{answer}');
}};

export constant app = Application.create(onRequest = respond, context = {{}});
"
    )
}

/// The `[daemon]` table the tests run with: files beside `skate.toml`.
const DAEMON: &str = "[profiles.production.daemon]\npidFile = 'app.pid'\nlogFile = 'app.log'\n";

/// A project in a new temporary directory, listening on a Unix socket
/// there.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Project {
    /// `config` is the rest of `skate.toml`, after the address: lines
    /// before any heading are the server's (`workers = 4`).
    fn new(config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
        };
        std::fs::create_dir_all(project.file("src")).unwrap();
        project.configure(&project.socket, config);
        project.write(index);
        project
    }

    /// Writes `skate.toml` again: the address on `socket`, then
    /// `config`.
    fn configure(&self, socket: &Path, config: &str) {
        std::fs::write(
            self.file("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n[profiles.production.server]\naddress = '{}'\n{config}",
                skate_config::read_current_minor(),
                address(socket)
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
        let stderr = decode_text(&output.stderr);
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
        self.foreground_of(self.path(), &[])
    }

    /// [`foreground`](Project::foreground) for `target`, the project or
    /// a `.sk8r`, with environment variables set.
    fn foreground_of(&self, target: &Path, env: &[(&str, &str)]) -> Foreground {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(target)
            .envs(env.iter().copied())
            .current_dir(std::env::temp_dir())
            // Not the harness's own: a server that outlived its test
            // would hold it open.
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let log = Arc::new(Mutex::new(String::new()));
        let kept = Arc::clone(&log);
        let reader = std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                kept.lock().unwrap().push_str(&format!("{line}\n"));
            }
        });
        let server = Foreground {
            child,
            log,
            reader: Some(reader),
        };
        server.wait_for("listening on ");
        server
    }

    /// A GET, answered: the status and the body.
    fn get(&self, target: &str) -> (u16, String) {
        get(&self.socket, target)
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

/// A GET to the server on `socket`, answered: the status and the body.
fn get(socket: &Path, target: &str) -> (u16, String) {
    let mut stream = UnixStream::connect(socket).unwrap();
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
    /// Reads the server's stderr into `log`, a line at a time, until the
    /// server exits.
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Foreground {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Waits for a log line whose message starts with `start`. An entry
    /// of several lines is read a line at a time, so the lines after the
    /// one found may not be in the log yet: wait for the one you need.
    fn wait_for(&self, start: &str) {
        let started = Instant::now();
        while !read_messages(&self.log())
            .iter()
            .any(|m| m.starts_with(start))
        {
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for a line starting {start:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Sends SIGTERM and waits for a clean exit; returns the whole log,
    /// once every line the server wrote has been read.
    fn stop(mut self) -> String {
        signal("TERM", self.child.id());
        let exit = self.child.wait().unwrap();
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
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
fn read_messages(log: &str) -> Vec<String> {
    log.lines()
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

/// The lines of `log` at `level`, as messages.
fn select_level(log: &str, level: &str) -> Vec<String> {
    log.lines()
        .filter(|line| line.get(25..32).map(str::trim_end) == Some(level))
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

/// The code the startup line names: `… (4 workers, production; version
/// 1, code 0123456789ab)`.
fn read_started_code(log: &str) -> String {
    let line = read_messages(log)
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
fn read_reloaded_code(log: &str, version: u64) -> String {
    let start = format!("reloaded: version {version} (code ");
    let line = read_messages(log)
        .into_iter()
        .find(|m| m.starts_with(&start))
        .unwrap_or_else(|| panic!("no {start:?}:\n{log}"));
    line[start.len()..start.len() + 12].to_string()
}

fn decode_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// How long to wait for what a server does: a reload compiles the
/// project, which a debug build takes its time over.
const WAIT: Duration = Duration::from_secs(15);

/// Waits up to [`WAIT`] for `done`.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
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
    let project = Project::new("", &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "one".into()));
    project.write(&make_answering_app("two"));
    signal("HUP", server.pid());
    server.wait_for("version 1 has finished its last request");
    assert_eq!(project.get("/"), (200, "two".into()));

    let log = server.log();
    let first = read_started_code(&log);
    let second = read_reloaded_code(&log, 2);
    assert_ne!(first, second);
    let info = select_level(&log, "info");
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
            "version 1 has finished its last request: its top-level constants and connections are released".to_string(),
        ]
    );

    // The same files again: the same code, and nothing else changed.
    signal("HUP", server.pid());
    server.wait_for("version 2 has finished its last request");
    let log = server.log();
    assert!(
        select_level(&log, "info").contains(&format!(
            "reloaded: version 3 (code {second}) serves new requests, and requests already running finish on version 2; only the top-level constants were computed again, and nothing else changed"
        )),
        "{log}"
    );
    assert_eq!(project.get("/"), (200, "two".into()));
    let log = server.stop();
    assert!(select_level(&log, "error").is_empty(), "{log}");
}

/// `skate serve reload` checks the project, sends SIGHUP to the server
/// in the background named by the pid file, and says where to look; the
/// server's log file says the rest, and the next request gets the new
/// answer.
#[test]
fn skate_serve_reload_reloads_a_server_in_the_background() {
    let project = Project::new(DAEMON, &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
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
        ("server.address", address(&project.socket)),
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
    project.write(&make_answering_app("two"));
    let output = project.reload();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(decode_text(&output.stdout), "");
    assert_eq!(
        decode_text(&output.stderr),
        format!(
            "sent SIGHUP to process {pid}. It goes on serving while it reloads, and its log says when the new version is serving, or why the old one still is; a server started with `-d` logs to {}\n",
            project.file("app.log").display()
        )
    );
    wait_until("the reload", || {
        project.log().contains("reloaded: version 2")
    });
    assert_eq!(project.get("/"), (200, "two".into()));
    assert!(
        read_messages(&project.log()).contains(&format!(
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
    assert!(output.status.success(), "{}", decode_text(&output.stderr));
    assert!(!project.file("app.pid").exists());
    assert!(!project.file("app.pid.settings").exists());
}

/// A request is pinned to the version it started on: one running while
/// the reload happens finishes with the old answer, while a request made
/// after it gets the new one; the old version goes only once that
/// request has ended.
#[test]
fn a_request_running_through_a_reload_finishes_on_the_old_version() {
    let project = Project::new("workers = 4\n", &make_answering_app("old"));
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    let socket = project.socket.clone();
    let slow = std::thread::spawn(move || get(&socket, "/slow"));
    // The slow request is running on version 1.
    std::thread::sleep(Duration::from_millis(300));
    project.write(&make_answering_app("new"));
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
    let project = Project::new(DAEMON, &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    project.write(&format!(
        "export constant count: integer = 'three';\n{}",
        make_answering_app("two")
    ));
    let output = project.reload();
    let stderr = decode_text(&output.stderr);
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
    wait_until("the failure", || project.log().contains("reload failed"));
    let log = project.log();
    let errors = select_level(&log, "error");
    assert_eq!(
        errors[0],
        "reload failed, so version 1 keeps serving: the project has errors"
    );
    assert!(errors[1].starts_with("  error[E0304]"), "{log}");
    assert_eq!(project.get("/"), (200, "one".into()));

    project.write(&make_answering_app("two"));
    assert_eq!(project.reload().status.code(), Some(0));
    wait_until("the reload", || {
        project.log().contains("reloaded: version 2")
    });
    assert_eq!(project.get("/"), (200, "two".into()));
}

/// A top-level constant that fails only when it's computed (a `try` on a
/// profile parameter the new code wants and `skate.toml` doesn't give)
/// can't be seen by `skate serve reload`, which sends SIGHUP; the server
/// logs the failure, with its trace, and keeps the old version.
#[test]
fn a_top_level_failure_keeps_the_old_version_serving() {
    let project = Project::new(DAEMON, &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    project.write(
        "import @skate.http [Application, Request, Response];
import @skate.process [ProfileParameters];

type Parameters = { greeting: string };

constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.read());

constant respond = (request: Request, response: Response, context: {}): Response =>
    response.setText(parameters.greeting);

export constant app = Application.create(onRequest = respond, context = {});
",
    );
    let output = project.reload();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        decode_text(&output.stderr)
    );
    wait_until("the failure", || project.log().contains("reload failed"));
    let log = project.log();
    let errors = select_level(&log, "error");
    assert!(
        errors[0].starts_with(
            "reload failed, so version 1 keeps serving: computing the top-level constants stopped: "
        ),
        "{log}"
    );
    assert!(log.contains("greeting"), "{log}");
    assert!(
        errors.iter().any(|line| line.contains("src/index.sk8:6")),
        "{log}"
    );
    assert!(is_alive(pid));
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
    let project = Project::new(DAEMON, &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    let (old, new) = (&project.socket, project.file("other.sock"));
    let toml = project.file("skate.toml").display().to_string();
    let path = project.path().display().to_string();
    project.configure(
        &new,
        &format!(
            "{DAEMON}\n[profiles.production.limits]\ntime = '5s'\n\n[profiles.production.websockets]\nmessage = '1MB'\n"
        ),
    );
    let output = project.reload();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        decode_text(&output.stderr),
        format!(
            "error: {toml} changes settings the server reads only as it starts, under `[profiles.production]`:
    server.address: {} → {}
    limits.time: '30s' → '5s'
    websockets.message: '64KB' → '1MB'
  Restart the server to use them (`skate serve stop {path}`, then start it as before), or change them back to reload the rest
not reloading: nothing was sent to process {pid}, which goes on serving as it was
",
            address(old),
            address(&new)
        )
    );

    // Only the address, sent anyway.
    project.configure(&new, DAEMON);
    project.write(&make_answering_app("two"));
    signal("HUP", pid);
    wait_until("the refusal", || project.log().contains("reload refused"));
    let log = project.log();
    assert_eq!(
        select_level(&log, "error"),
        [
            format!(
                "reload refused, so version 1 keeps serving: {toml} changes a setting the server reads only as it starts, under `[profiles.production]`. Restart the server to use it (`skate serve stop {path}`, then `skate serve -d {path}`), or change it back to reload the rest"
            ),
            format!("  server.address: {} → {}", address(old), address(&new)),
        ]
    );
    assert_eq!(get(old, "/"), (200, "one".into()));

    // The address put back: the code reloads.
    project.configure(old, DAEMON);
    assert_eq!(project.reload().status.code(), Some(0));
    wait_until("the reload", || {
        project.log().contains("reloaded: version 2")
    });
    assert_eq!(get(old, "/"), (200, "two".into()));
}

/// The settings a reload applies take effect for the requests after it:
/// a changed profile parameter reaches the program, `log.requests`
/// turned on writes an entry for each request, and `log.minimumLevel`
/// lowered to `debug` lets the app's `debug` entries through. The log
/// names exactly what changed, and the code didn't.
#[test]
fn a_changed_profile_parameter_and_log_setting_apply() {
    let greeting = "import @skate.http [Application, Request, Response];
import @skate.log [log];
import @skate.process [ProfileParameters];

type Parameters = { greeting: string };

constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.read());

constant respond = (request: Request, response: Response, context: {}): Response => {
    log('debug', `greeting {parameters.greeting}`);
    return response.setText(parameters.greeting);
};

export constant app = Application.create(onRequest = respond, context = {});
";
    let project = Project::new(
        "[profiles.production.parameters]\ngreeting = 'hello'\n",
        greeting,
    );
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    assert_eq!(project.get("/before"), (200, "hello".into()));
    project.configure(&project.socket,
        "[profiles.production.parameters]\ngreeting = 'bonjour'\n\n[profiles.production.log]\nminimumLevel = 'debug'\nrequests = true\n",
    );
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2");
    assert_eq!(project.get("/after"), (200, "bonjour".into()));
    let log = server.stop();
    let code = read_started_code(&log);
    let messages = read_messages(&log);
    assert!(
        messages.contains(&format!(
            "reloaded: version 2 (code {code}) serves new requests, and requests already running finish on version 1; changed: parameters, log.minimumLevel, log.requests"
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
        select_level(&log, "debug")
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

constant respond = (request: Request, response: Response, context: {{}}): Response => {{
    constant mode = db.fetchOne(string, sql`PRAGMA journal_mode = WAL`) ?? panic('wal');
    constant made = db.execute(sql`CREATE TABLE IF NOT EXISTS hits (n INTEGER)`) ?? panic('table');
    constant added = db.execute(sql`INSERT INTO hits VALUES (1)`) ?? panic('insert');
    return response.setText(`{{mode}} {{made.affectedRows}} {{added.affectedRows}} {file}`);
}};

export constant app = Application.create(onRequest = respond, context = {{}});
"
        )
    };
    let project = Project::new("[files]\nwrite = ['old.sqlite']\n", &database("old.sqlite"));
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "wal 0 1 old.sqlite".into()));
    // Pooled, and so open, between requests.
    assert!(project.file("old.sqlite-wal").exists());
    project.write(&database("new.sqlite"));
    project.configure(&project.socket, "[files]\nwrite = ['new.sqlite']\n");
    signal("HUP", server.pid());
    server.wait_for("version 1 has finished its last request");
    assert!(!project.file("old.sqlite-wal").exists());
    assert_eq!(project.get("/"), (200, "wal 0 1 new.sqlite".into()));
    assert!(project.file("new.sqlite-wal").exists());
    let log = server.stop();
    assert!(
        read_messages(&log)
            .iter()
            .any(|m| m.starts_with("reloaded: version 2 ")
                && m.ends_with("; changed: the code, files")),
        "{log}"
    );
}

/// An app whose `onStart` adds a row to `starts.sqlite`, and whose
/// `onRequest` answers with how many there are: how often `onStart` ran.
/// `start` is the body `onStart` runs first.
fn make_counting_app(start: &str) -> String {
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

constant respond = (request: Request, response: Response, context: Context): Response => {{
    constant count = context.db.fetchOne(integer, sql`SELECT count(*) FROM starts`) ?? panic('count');
    return response.setText(`{{count}}`);
}};

export constant app = Application.create(onRequest = respond, context = Context({{ db }}), onStart = prepare);
"
    )
}

/// `skate.toml`'s lines for [`make_counting_app`]'s database.
const STARTS: &str = "[files]\nwrite = ['starts.sqlite']\n";

/// `onStart` runs once per version, before its first request: once as
/// the server starts, not per request (1 after two requests, not 0 or
/// 2), and once more for the version a reload loads, which then serves
/// (decisions: *Application value*).
#[test]
fn on_start_runs_once_per_version() {
    let project = Project::new(STARTS, &make_counting_app(""));
    let _cleanup = Cleanup::of(project.path());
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
    let project = Project::new(STARTS, &make_counting_app(""));
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "1".into()));
    project.write(&make_counting_app(
        "try context.db.execute(sql`INSERT INTO missing VALUES (1)`);",
    ));
    signal("HUP", server.pid());
    server.wait_for("reload failed");
    assert_eq!(project.get("/"), (200, "1".into()));
    let log = server.stop();
    let errors = select_level(&log, "error");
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

/// A reload whose `onStart` refuses the program (`refuse`) keeps the
/// old version serving, and the log shows the diagnostic with the line
/// it points at, as a reload whose top level refused does: `onStart` is
/// part of the load.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_reload_whose_on_start_refuses_keeps_the_old_version_serving() {
    let project = Project::new(STARTS, &make_counting_app(""));
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "1".into()));
    project.write(
        &make_counting_app("refuse([Diagnostic({ code: 'notReady', message: 'the table isn\\'t ready', primary: Label({ location: SourceLocation({ file: 'src/index.sk8', line: 2, column: 8 }), message: 'imported here' }), help: 'make it ready' })]);")
            .replace(
                "import @skate.http",
                "import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];\nimport @skate.http",
            ),
    );
    signal("HUP", server.pid());
    server.wait_for("reload failed");
    assert_eq!(project.get("/"), (200, "1".into()));
    let log = server.stop();
    let errors = select_level(&log, "error");
    assert_eq!(
        errors[0],
        "reload failed, so version 1 keeps serving: the application's `onStart` refused the program",
        "{log}"
    );
    assert!(
        errors[1].starts_with("  error[app/notReady]: the table isn't ready"),
        "{log}"
    );
    assert!(
        errors.iter().any(|line| line.contains("src/index.sk8:2:8")),
        "{log}"
    );
}

/// A failed `onStart` stops the server as it starts, saying why and
/// where, as a top-level constant that fails does.
#[test]
fn a_failed_on_start_stops_the_server() {
    let project = Project::new(
        STARTS,
        &make_counting_app("try context.db.execute(sql`INSERT INTO missing VALUES (1)`);"),
    );
    let _cleanup = Cleanup::of(project.path());
    let output = project.serve(&[]);
    let stderr = decode_text(&output.stderr);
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
        &make_counting_app("try context.db.execute(sql`INSERT INTO missing VALUES (1)`);"),
    );
    let _cleanup = Cleanup::of(project.path());
    let output = project.serve(&["-d"]);
    let stderr = decode_text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("not starting: the application's `onStart` failed: ")
            && stderr.contains("no such table: missing"),
        "{stderr}"
    );
    assert!(!project.file("app.pid").exists(), "{stderr}");
    assert!(
        UnixStream::connect(&project.socket).is_err(),
        "something is listening"
    );
}

/// `onStart` is a run under the request limits: one over `[limits] time`
/// is a failed load, as a top-level constant over it would be.
#[test]
fn an_on_start_over_the_time_limit_fails_the_load() {
    let project = Project::new(
        &format!("{STARTS}[profiles.production.limits]\ntime = '1s'\n"),
        &make_counting_app("pause(Duration.fromSeconds(5));"),
    );
    let _cleanup = Cleanup::of(project.path());
    let output = project.serve(&[]);
    let stderr = decode_text(&output.stderr);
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
        make_answering_app(answer).replace(
            "export constant app",
            "constant loaded: integer = (): integer => {
    pause(Duration.fromSeconds(2));
    return 1;
}();

export constant app",
        )
    };
    let project = Project::new("", &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    project.write(&slow("two"));
    signal("HUP", server.pid());
    server.wait_for("reloading (SIGHUP)");
    project.write(&slow("three"));
    // Each signal once the last has been seen: two that come before the
    // server looks are one, as with any signal.
    signal("HUP", server.pid());
    server.wait_for("SIGHUP while reloading: another reload starts");
    signal("HUP", server.pid());
    server.wait_for("SIGHUP while reloading: a reload is already waiting");
    server.wait_for("reloaded: version 3");
    assert_eq!(project.get("/"), (200, "three".into()));
    // No fourth: the two signals made one reload.
    std::thread::sleep(Duration::from_millis(500));
    let log = server.stop();
    let info = select_level(&log, "info");
    assert_eq!(
        info.iter()
            .filter(|m| m.starts_with("SIGHUP while reloading"))
            .collect::<Vec<_>>(),
        [
            "SIGHUP while reloading: another reload starts when this one finishes, and loads the files as they are then",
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
    let project = Project::new("", &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
    let built = build(&project);
    let server = project.foreground_of(&built, &[]);
    assert_eq!(project.get("/"), (200, "one".into()));
    project.write(&make_answering_app("two"));
    build(&project);
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2");
    assert_eq!(project.get("/"), (200, "two".into()));
    let log = server.stop();
    assert!(
        read_messages(&log).contains(&format!("reloading (SIGHUP): reading {}", built.display())),
        "{log}"
    );
}

/// A `.sk8r` that this Skate can't compile, built by another patch of it,
/// changes nothing: the version before keeps serving, and the log names
/// the Skate that can run the file.
// describes: "tools/build"
#[test]
fn a_built_file_this_skate_can_not_compile_keeps_the_old_one() {
    let project = Project::new("", &make_answering_app("one"));
    let _cleanup = Cleanup::of(project.path());
    let built = build(&project);
    let server = project.foreground_of(&built, &[]);
    let read = |bytes: &[u8]| {
        skate_program::Bundle::from_bytes(bytes, skate_config::LARGEST_BUILD_SIZE).unwrap()
    };
    let mut bundle = read(&std::fs::read(&built).unwrap());
    bundle.built_by = format!("{}.999", skate_config::read_current_minor());
    bundle.contents.files[0]
        .text
        .push_str("constant count: integer = 'three';\n");
    let bytes = bundle.to_bytes(skate_config::DEFAULT_BUILD_SIZE).unwrap();
    std::fs::write(&built, bytes).unwrap();
    signal("HUP", server.pid());
    server.wait_for("reload failed, so version 1 keeps serving");
    // Inside the diagnostic, so not at the start of its line.
    let fix = format!("help: run it with Skate {} for now", bundle.built_by);
    wait_until("the fix", || server.log().contains(&fix));
    assert_eq!(project.get("/"), (200, "one".into()));
    server.stop();
}

/// Builds the project into `app.sk8r` beside its `skate.toml`, as
/// `skate build` does.
fn build(project: &Project) -> PathBuf {
    let built = skate_semantics::Project::from_config(&project.file("skate.toml")).unwrap();
    let file = project.file("app.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&built)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();
    file
}

/// With no server to reload, `skate serve reload` says so and exits
/// with 3, as `status` does for a server that isn't running; a profile
/// with no pid file is asked for one (E0722), in either place for
/// `--profile`.
#[test]
fn reload_without_a_server_says_so() {
    let project = Project::new(DAEMON, &make_answering_app("one"));
    let output = project.reload();
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        decode_text(&output.stderr),
        format!(
            "error: not running: there's no pid file {}, so there's no server to reload. Start one with `skate serve -d {}`\n",
            project.file("app.pid").display(),
            project.path().display()
        )
    );
    let project = Project::new(
        "[profiles.qa.server]\naddress = '127.0.0.1:0'\nworkers = 2\nqueue = { capacity = 16, wait = '5s' }\nconnections = { maximum = 64, stall = '30s' }\nshutdownTimeout = '5s'\n\n[profiles.qa.limits]\ntime = '10s'\nmemory = '64MB'\nshared = '96MB'\nbody = '1MB'\nbodies = '256MB'\nminimumUploadPerSecond = '8KB'\n\n[profiles.qa.websockets]\nmaximum = 64\nmessage = '16KB'\nstate = '4KB'\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.eventStreams]\nmaximum = 64\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.log]\nminimumLevel = 'debug'\nrequests = true\n[profiles.qa.timers]\nmaximum = 100000\n[profiles.qa.subscriptions]\nmaximum = 10000\nmessage = '64KB'\nbuffer = '1MB'\n",
        &make_answering_app("one"),
    );
    for args in [["reload", "--profile", "qa"], ["--profile", "qa", "reload"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .arg(project.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(
            decode_text(&output.stderr).starts_with("error[E0722]: `skate serve reload` finds the server through its pid file, and profile `qa` names none"),
            "{}",
            decode_text(&output.stderr)
        );
    }
}

/// Whether a process with this id exists.
fn is_alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// The memory the process holds now, in bytes. On macOS that's its
/// physical footprint rather than its resident size: pages the
/// allocator has freed stay resident until the system wants them, so
/// resident memory only climbs, to the most the process has needed at
/// once, and a busy machine makes that more.
fn measure_holding(pid: u32) -> u64 {
    if cfg!(target_os = "macos") {
        let output = Command::new("footprint")
            .args(["-f", "bytes", "--noCategories"])
            .arg(pid.to_string())
            .output()
            .unwrap();
        let out = decode_text(&output.stdout);
        return out
            .lines()
            .find_map(|line| line.trim().strip_prefix("phys_footprint: "))
            .and_then(|bytes| bytes.strip_suffix(" B"))
            .and_then(|bytes| bytes.parse().ok())
            .unwrap_or_else(|| panic!("no footprint:\n{out}{}", decode_text(&output.stderr)));
    }
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    decode_text(&output.stdout).trim().parse::<u64>().unwrap() * 1024
}

/// What the process holds once it has settled: the least [`measure_holding`]
/// reads, once half a second has passed without a reading a megabyte
/// below the least before it. What a replaced version released leaves
/// in steps, as each worker drops its copies and the allocator hands
/// the pages back, and more slowly on a busy machine, so a reading
/// taken just after the version has gone is anywhere from what the
/// server keeps to three times it; the requests in flight move it by a
/// few pages either way.
fn measure_settled(pid: u32) -> u64 {
    let started = Instant::now();
    let mut least = measure_holding(pid);
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_millis(500) && started.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(100));
        let now = measure_holding(pid);
        if now + (1 << 20) < least {
            since = Instant::now();
        }
        least = least.min(now);
    }
    least
}

/// The median of the slopes between every two of `points` (Theil and
/// Sen's estimate): how much `y` grows with each step of `x`, which a
/// few points far off the line can't move.
fn estimate_slope(points: &[(f64, f64)]) -> f64 {
    let mut slopes: Vec<f64> = points
        .iter()
        .enumerate()
        .flat_map(|(i, &(x1, y1))| {
            points[i + 1..]
                .iter()
                .map(move |&(x2, y2)| (y2 - y1) / (x2 - x1))
        })
        .collect();
    slopes.sort_by(f64::total_cmp);
    let middle = slopes.len() / 2;
    if slopes.len().is_multiple_of(2) {
        (slopes[middle - 1] + slopes[middle]) / 2.0
    } else {
        slopes[middle]
    }
}

/// The process's threads.
fn count_threads(pid: u32) -> usize {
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
    decode_text(&output.stdout).lines().count() - 1
}

/// [`make_answering_app`] `{answer} 200000`, from a top-level constant of about
/// 3 MB, copied by each worker that reads it.
fn make_large_app(answer: usize) -> String {
    make_answering_app(&answer.to_string())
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
    let project = Project::new("workers = 4\n", &make_large_app(1));
    let _cleanup = Cleanup::of(project.path());
    let server = project.foreground();
    assert_eq!(project.get("/"), (200, "1 200000".into()));
    project.write(&make_large_app(2));
    project.configure(
        &project.socket,
        "workers = 4\n\n[profiles.production.limits]\nshared = '1MB'\n",
    );
    signal("HUP", server.pid());
    server.wait_for("reload failed");
    // The entry's lines are read one at a time: up to its help, which
    // comes after the diagnostic's headline.
    wait_until("the help", || server.log().contains("shared = '"));
    let log = server.log();
    let errors = select_level(&log, "error");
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
    project.configure(&project.socket, "workers = 4\n");
    signal("HUP", server.pid());
    server.wait_for("reloaded: version 2");
    assert_eq!(project.get("/"), (200, "2 200000".into()));
    server.stop();
}

/// Many reloads while requests keep coming leave nothing behind: every
/// replaced version says it has gone, the server's threads after the
/// last reload are what they were after the first few, and the memory
/// it holds once it has settled doesn't grow from one version to the
/// next, though each version's constants take megabytes on every
/// worker. The memory is judged by its trend across the reloads, which
/// one reading far off can't move, rather than by two readings.
#[test]
fn many_reloads_under_load_leave_nothing_behind() {
    let project = Project::new("workers = 4\n", &make_large_app(1));
    let _cleanup = Cleanup::of(project.path());
    // The server's allocator hands freed pages back to the system at
    // once, rather than keeping them a while for reuse, so what the
    // server holds is what it hasn't released.
    let server = project.foreground_of(project.path(), &[("MIMALLOC_PURGE_DELAY", "0")]);
    let pid = server.pid();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let load: Vec<_> = (0..4)
        .map(|_| {
            let (stop, socket) = (Arc::clone(&stop), project.socket.clone());
            std::thread::spawn(move || {
                let mut answered = 0;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let (status, body) = get(&socket, "/");
                    assert_eq!(status, 200, "{body}");
                    assert!(body.ends_with(" 200000"), "{body}");
                    answered += 1;
                }
                answered
            })
        })
        .collect();
    // Measured over 20 reloads, three times, what the server held grew
    // by 0.13 to 0.34 MB a version over versions 4 to 13, and by -0.03
    // to 0.19 MB over versions 6 to 21: the ten versions from the
    // fourth tell a version left behind (13 MB, below) from none as
    // plainly as sixteen from the sixth, in little over half the time.
    const RELOADS: usize = 12;
    // The first few versions are left out of the trend: the allocator
    // and the workers are still growing to what the server needs.
    const SETTLED: usize = 4;
    let mut held = Vec::new();
    let mut early = 0;
    for version in 2..=RELOADS + 1 {
        project.write(&make_large_app(version));
        signal("HUP", pid);
        server.wait_for(&format!("reloaded: version {version} "));
        server.wait_for(&format!(
            "version {} has finished its last request",
            version - 1
        ));
        if version >= SETTLED {
            held.push((version as f64, measure_settled(pid) as f64));
        }
        if version == SETTLED {
            early = count_threads(pid);
        }
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    for thread in load {
        assert!(thread.join().unwrap() > 0);
    }
    assert_eq!(project.get("/"), (200, format!("{} 200000", RELOADS + 1)));
    // Every replaced version has gone.
    let log = server.log();
    let gone = read_messages(&log)
        .iter()
        .filter(|m| {
            m.ends_with(
                "has finished its last request: its top-level constants and connections are released",
            )
        })
        .count();
    assert_eq!(gone, RELOADS, "{log}");
    // Measured: a version whose constants stayed on the workers adds
    // 13 MB, its copies on 4 workers, and one kept whole once it has
    // gone adds 19 MB, while what the server holds settles to within a
    // megabyte from one version to the next. The bound is half of one
    // worker's copy.
    const MB: f64 = 1024.0 * 1024.0;
    let growth = estimate_slope(&held);
    assert!(
        growth < 1.5 * MB,
        "the memory the server holds grew by {:.1} MB with each reload: {}",
        growth / MB,
        held.iter()
            .map(|(version, bytes)| format!("version {version}: {:.0} MB", bytes / MB))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let late = count_threads(pid);
    assert!(late <= early + 2, "threads grew from {early} to {late}");
    server.stop();
}
