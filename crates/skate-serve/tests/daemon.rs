//! `skate serve -d` and the commands for a running server (decisions:
//! *Daemon mode and server control*): the real program against a project
//! in a temporary directory. Every test that may start a server holds a
//! [`Cleanup`] first, which kills the server still holding that
//! directory's pid file when the test ends, however it ends.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

mod cleanup;
mod client;

use cleanup::Cleanup;
use client::{Client, Stream, address, socket_in};

/// Answers with the request's path.
const INDEX: &str = "import @skate.http [Application, Request, Response];

constant respond = (
    request: Request,
    response: Response,
    context: {},
): Response => response.setJson(string, request.url.path);

export constant app = Application.create(onRequest = respond, context = {});
";

/// The `[daemon]` table the tests run with: files beside `skate.toml`.
const DAEMON: &str = "[profiles.production.daemon]\npidFile = 'app.pid'\nlogFile = 'app.log'\n";

/// A project in a new temporary directory, listening on a Unix socket
/// there, [`socket`](Project::socket). `config` is the rest of
/// `skate.toml`.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Project {
    fn new(config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let socket = socket_in(dir.path());
        Project::in_dir(dir, &address(&socket), socket, config, index)
    }

    /// [`new`](Project::new), listening on `address` instead: a TCP
    /// address, for a case about one.
    fn on(address: &str, config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let socket = socket_in(dir.path());
        Project::in_dir(dir, address, socket, config, index)
    }

    fn in_dir(
        dir: tempfile::TempDir,
        address: &str,
        socket: PathBuf,
        config: &str,
        index: &str,
    ) -> Project {
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n[profiles.production.server]\naddress = '{address}'\n\n{config}",
                skate_config::read_current_minor()
            ),
        )
        .unwrap();
        std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
        Project { dir, socket }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `skate serve` with `args`, then the project. Started from the
    /// system's temporary directory, so nothing depends on where the
    /// tests run.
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
        let started = stderr
            .split("started in the background as process ")
            .nth(1)
            .unwrap_or_else(|| panic!("no startup line:\n{stderr}"));
        let (pid, rest) = started.split_once(", listening on ").unwrap();
        assert!(
            rest.starts_with(&format!("{}; its log is ", address(&self.socket))),
            "{stderr}"
        );
        assert!(
            rest.contains(&self.file("app.log").display().to_string()),
            "{stderr}"
        );
        pid.parse().unwrap()
    }

    /// A GET, answered: the status and the body.
    fn get(&self, target: &str) -> (u16, String) {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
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

    fn log(&self) -> String {
        std::fs::read_to_string(self.file("app.log")).unwrap_or_default()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The processes whose command line names the project's directory, which
/// is every server started for it: a list to check, never to kill from.
fn find_running(project: &Project) -> Vec<String> {
    let output = Command::new("pgrep")
        .args(["-f", &project.path().display().to_string()])
        .output()
        .unwrap();
    text(&output.stdout).lines().map(str::to_string).collect()
}

/// Waits for `done`, up to thirty seconds: a server takes a few
/// milliseconds to start or stop, and a busy machine can make that
/// seconds, so the deadline is only for what never happens.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "timed out waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether a process with this id exists.
fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn signal(name: &str, pid: u32) {
    let status = Command::new("kill")
        .args([&format!("-{name}"), &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

/// `-d` returns once the server is serving, so the first request after it
/// is answered; the server holds its pid file with its own id, and its
/// log starts with the settings it runs under.
#[test]
fn the_server_is_serving_when_dash_d_returns() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    assert_eq!(project.get("/first"), (200, "\"/first\"".to_string()));
    assert_eq!(
        std::fs::read_to_string(project.file("app.pid")).unwrap(),
        format!("{pid}\n")
    );
    assert!(alive(pid));
    let log = project.log();
    let lines: Vec<&str> = log.lines().map(|line| line.get(46..).unwrap()).collect();
    assert_eq!(
        lines[0],
        format!(
            "settings from {}, profile `production`; working directory {}",
            project.file("skate.toml").display(),
            project.path().display()
        )
    );
    let listening = format!("listening on {} (", address(&project.socket));
    assert!(
        lines.iter().any(|line| line.starts_with(&listening)),
        "{log}"
    );
    // Logs only to the file: the log file is the server's standard
    // error, and it's made readable by its owner and group only.
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(project.file("app.log"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o007, 0, "{mode:o}");
    signal("TERM", pid);
    eventually("the server to stop", || !alive(pid));
}

/// A project that doesn't compile, or a top-level constant that fails, or an
/// address in use: `-d` fails, saying why as the foreground would, and
/// leaves no server and no pid file behind.
#[test]
fn a_server_that_cant_start_is_reported_where_it_was_started() {
    let project = Project::new(DAEMON, "export constant count: integer = 'three';\n");
    let _cleanup = Cleanup::of(project.path());
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("error[E0304]"), "{stderr}");
    assert!(
        stderr.contains("not starting: the project has errors"),
        "{stderr}"
    );
    assert!(!project.file("app.pid").exists());
    assert_eq!(find_running(&project), Vec::<String>::new());

    // A failure in the server itself, after it was forked: the terminal
    // and the log both say why.
    let project = Project::new(
        DAEMON,
        &format!("export constant port: integer = panic('no port configured');\n{INDEX}"),
    );
    let _cleanup = Cleanup::of(project.path());
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let refusal = "not starting: computing the top-level constants stopped: no port configured";
    assert!(stderr.contains(refusal), "{stderr}");
    assert!(stderr.contains("at port (src/index.sk8:1:33)"), "{stderr}");
    let log = project.log();
    assert!(log.contains(refusal), "{log}");
    assert!(log.contains("at port (src/index.sk8:1:33)"), "{log}");
    assert!(!project.file("app.pid").exists());
    assert_eq!(find_running(&project), Vec::<String>::new());

    // The address is in use: a TCP port this test holds, so nothing
    // else can take it first.
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let project = Project::on(&format!("127.0.0.1:{port}"), DAEMON, INDEX);
    let _cleanup = Cleanup::of(project.path());
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "not starting: couldn't listen on 127.0.0.1:{port}: "
        )),
        "{stderr}"
    );
    // The fix is the lines to write, with the next port filled in.
    assert!(
        stderr.contains(&format!(
            "Another server is listening there: stop it, or give this profile another address in skate.toml, under `[profiles.production.server]`: `address = '127.0.0.1:{}'`",
            port + 1
        )),
        "{stderr}"
    );
    assert!(!project.file("app.pid").exists());
    assert_eq!(find_running(&project), Vec::<String>::new());
}

/// The pid file is locked for the server's life: a second server with
/// the same file refuses, naming the first.
#[test]
fn a_second_server_with_the_same_pid_file_refuses() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    // What the other tests find none of when a server didn't start.
    assert_eq!(find_running(&project), [pid.to_string()]);
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "not starting: process {pid} is already running with this profile's pid file, {}. Stop it with `skate serve stop {}`, or give this profile a `pidFile` of its own",
            project.file("app.pid").display(),
            project.path().display()
        )),
        "{stderr}"
    );
    // In the foreground too, and the first is untouched.
    let output = project.serve(&[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains(&format!("process {pid} is already running")));
    assert_eq!(
        std::fs::read_to_string(project.file("app.pid")).unwrap(),
        format!("{pid}\n")
    );
    assert_eq!(project.get("/still"), (200, "\"/still\"".to_string()));
    assert_eq!(find_running(&project), [pid.to_string()]);
}

/// These tests' own [`Cleanup`] kills the server holding the pid file and
/// nothing else: not a process that only has the project's directory on
/// its command line, nor the one a pid file nobody holds names.
#[test]
fn the_cleanup_kills_only_the_server_holding_the_pid_file() {
    let project = Project::new(DAEMON, INDEX);
    let cleanup = Cleanup::of(project.path());
    let pid = project.start();
    let mut bystander = Command::new("tail")
        .arg("-f")
        .arg(project.file("skate.toml"))
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let found = find_running(&project);
    drop(cleanup);
    let after_server = bystander.try_wait().unwrap();

    std::fs::write(project.file("app.pid"), format!("{}\n", bystander.id())).unwrap();
    drop(Cleanup::of(project.path()));
    // A signal takes a moment to show.
    std::thread::sleep(Duration::from_millis(100));
    let after_stale = bystander.try_wait().unwrap();

    // Before the assertions, so a failure leaves it behind neither.
    let _ = bystander.kill();
    let _ = bystander.wait();
    assert!(found.contains(&bystander.id().to_string()), "{found:?}");
    assert_eq!(after_server, None, "killed with the server");
    assert_eq!(after_stale, None, "killed for a pid file nobody holds");
    eventually("the server to die", || !alive(pid));
}

/// A pid file nobody holds was left by a server that's gone: the next
/// one takes it over, and says so.
#[test]
fn a_stale_pid_file_is_replaced() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(project.path());
    std::fs::write(project.file("app.pid"), "999999\n").unwrap();
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "replacing the pid file {}, left by process 999999, which isn't running",
            project.file("app.pid").display()
        )),
        "{stderr}"
    );
    let pid: u32 = stderr
        .split("started in the background as process ")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(project.file("app.pid")).unwrap(),
        format!("{pid}\n")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .args(["stop"])
        .arg(project.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
}

/// `status` says whether the server is running, for people and as JSON,
/// with LSB's exit codes: 0 running, 3 not.
#[test]
fn status_says_whether_the_server_is_running() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(project.path());
    let status = |format: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg("status")
            .args(format)
            .arg(project.path())
            .output()
            .unwrap();
        (
            output.status.code(),
            text(&output.stdout),
            text(&output.stderr),
        )
    };
    let pid_file = project.file("app.pid").display().to_string();
    let (code, stdout, stderr) = status(&[]);
    assert_eq!(code, Some(3), "{stderr}");
    assert_eq!(
        stdout,
        format!(
            "not running    there's no pid file, so no server holds it\nprofile        production\naddress        {}\npid file       {pid_file}\n",
            address(&project.socket)
        )
    );
    let (code, stdout, _) = status(&["--format", "json"]);
    assert_eq!(code, Some(3));
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        document,
        serde_json::json!({
            "schemaVersion": 1,
            "diagnostics": [],
            "server": {
                "running": false,
                "pid": null,
                "since": null,
                "profile": "production",
                "address": address(&project.socket),
                "pidFile": pid_file,
                "counts": null,
            }
        })
    );

    let before = jiff::Timestamp::now();
    let pid = project.start();
    // The server may answer before it writes its first counts, and
    // `status` then says that there are none yet.
    eventually("the first counts", || {
        !status(&[]).1.contains("counted        none yet")
    });
    let (code, stdout, stderr) = status(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    let (first, rest) = stdout.split_once('\n').unwrap();
    let since = first
        .strip_prefix(&format!("running        process {pid}, since "))
        .unwrap_or_else(|| panic!("{stdout}"));
    let since: jiff::Timestamp = since.parse().unwrap();
    // To the second, written as the server started.
    assert!(since.as_second() >= before.as_second(), "{since} {before}");
    assert!(since <= jiff::Timestamp::now(), "{since}");
    // Then what the server counts, below.
    assert!(
        rest.starts_with(&format!(
            "profile        production\naddress        {}\npid file       {pid_file}\nworkers        ",
            address(&project.socket)
        )),
        "{rest}"
    );
    let (code, stdout, _) = status(&["--format", "json"]);
    assert_eq!(code, Some(0));
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(document["server"]["running"], true);
    assert_eq!(document["server"]["pid"], pid);
    assert_eq!(document["server"]["since"], since.to_string());
    assert_eq!(document["server"]["pidFile"], pid_file);

    // A pid file left by a server that's gone isn't a running server.
    signal("KILL", pid);
    eventually("the server to die", || !alive(pid));
    let (code, stdout, _) = status(&[]);
    assert_eq!(code, Some(3));
    assert!(
        stdout.starts_with(&format!(
            "not running    the pid file names process {pid}, which stopped without removing it\n"
        )),
        "{stdout}"
    );
}

/// Puts every WebSocket in the group `room` as it opens, and says
/// `joined`; `onStart` sets a timer an hour away.
const ROOM: &str =
    "import @skate.http [Application, EventStream, EventStreamHandler, Request, Response];
import @skate.http.groups [ConnectionGroups];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.process [Timers];
import @skate.timestamp [Duration, Timestamp];

type Context = { groups: ConnectionGroups };

constant timers = Timers.create();

constant remind = (context: {}): Result<void, Error> => ok();

constant join = (socket: WebSocket, state: {}, context: Context): Result<{}, Error> => {
    context.groups.add(socket, 'room');
    try socket.sendText('joined');
    return ok(state);
};

constant handler = WebSocketHandler.create(onOpen = join);

constant watch = (stream: EventStream, state: {}, context: Context): Result<{}, Error> => {
    context.groups.add(stream, 'room');
    try stream.sendText('joined');
    return ok(state);
};

constant watcher = EventStreamHandler.create(onOpen = watch);

constant prepare = (context: Context): Result<void, Error> => {
    timers.set('reminder', Timestamp.now() + Duration.fromSeconds(3600), {}, remind);
    return ok();
};

constant respond = (request: Request, response: Response, context: Context): Response =>
    (request.url.path == '/events')
        ? response.setEventStream(request, watcher, context)
        : response.upgrade(request, handler, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    onRequest = respond,
    context = Context({ groups: ConnectionGroups.create() }),
    onStart = prepare,
);
";

/// `skate serve status` (`--format json` given as `json`), with its exit
/// code and standard output.
fn status_of(project: &Project, json: bool) -> (Option<i32>, String) {
    let format: &[&str] = if json { &["--format", "json"] } else { &[] };
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("status")
        .args(format)
        .arg(project.path())
        .output()
        .unwrap();
    (output.status.code(), text(&output.stdout))
}

/// `status` shows what the server counts, which it rewrites beside its
/// pid file every five seconds: the workers, the WebSockets open of
/// `websockets.maximum`, the groups and their members, the timers
/// waiting and the subscriptions, and when they were counted. Two
/// connections opened show within a rewrite or two. The file is
/// replaced whole: a reader that reads it over and over across a rewrite
/// never finds part of one. A server that was killed leaves its last
/// counts behind, and `status` doesn't show them as live (decisions:
/// *WebSockets and pub/sub*, 36).
#[test]
fn status_shows_what_the_server_counts() {
    let project = Project::new(&format!("workers = 2\n\n{DAEMON}"), ROOM);
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    let counted = project.file("app.pid.status");
    let (code, before) = status_of(&project, false);
    assert_eq!(code, Some(0), "{before}");
    assert!(
        before.contains("\nconnections    0 open of 2048 (0 WebSocket, 0 event streams)\n"),
        "{before}"
    );

    let mut clients = [
        Client::connect(&project.socket, "/", ""),
        Client::connect(&project.socket, "/", ""),
    ];
    for client in &mut clients {
        assert_eq!(client.read(), "joined");
    }
    let mut stream = Stream::open(&project.socket, "/events");
    assert_eq!(stream.event(), "data: joined\n\n");
    // Read over and over until a rewrite shows them, each read whole.
    let started = Instant::now();
    let mut reads = 0;
    let file = loop {
        let text = std::fs::read_to_string(&counted).unwrap();
        let file: serde_json::Value = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("read part of a file ({error}):\n{text}"));
        reads += 1;
        if file["counts"]["connections"]["open"] == 3 {
            break file;
        }
        assert!(
            started.elapsed() < Duration::from_secs(12),
            "no rewrite counted the connections:\n{text}"
        );
    };
    assert!(reads > 100, "only {reads} reads");
    assert_eq!(file["pid"], pid);

    let (code, stdout) = status_of(&project, false);
    assert_eq!(code, Some(0), "{stdout}");
    let counts: Vec<&str> = stdout.lines().skip(4).collect();
    assert_eq!(
        counts[..5],
        [
            "workers        2 (0 busy), 0 requests waiting",
            "connections    3 open of 2048 (2 WebSocket, 1 event stream)",
            "groups         1 (3 members), 0 connections closed since start because their buffer was full",
            "timers         1 waiting",
            "subscriptions  0",
        ]
    );
    let at = file["counts"]["at"].as_str().unwrap();
    let counted_line = counts[5];
    assert!(
        counted_line.starts_with("counted        ")
            && counted_line.ends_with(&format!("s ago, at {at}")),
        "{stdout}"
    );
    assert_eq!(counts.len(), 6, "{stdout}");

    let (code, stdout) = status_of(&project, true);
    assert_eq!(code, Some(0));
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        document["server"]["counts"],
        serde_json::json!({
            "at": at,
            "workers": { "running": 2, "busy": 0 },
            "requestsWaiting": 0,
            "connections": { "open": 3, "maximum": 2048, "webSockets": 2, "eventStreams": 1 },
            "groups": { "count": 1, "members": 3, "fellBehind": 0 },
            "timers": 1,
            "subscriptions": 0,
            "versions": [
                { "version": 1, "serving": true, "webSockets": 2, "eventStreams": 1, "timers": 1, "subscriptions": 0 }
            ],
        })
    );

    // Killed: the counts stay behind, and aren't shown as live.
    signal("KILL", pid);
    eventually("the server to die", || !alive(pid));
    assert!(counted.exists());
    let (code, stdout) = status_of(&project, false);
    assert_eq!(code, Some(3));
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    assert!(!stdout.contains("connections"), "{stdout}");
    let (code, stdout) = status_of(&project, true);
    assert_eq!(code, Some(3));
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(document["server"]["running"], false);
    assert_eq!(document["server"]["counts"], serde_json::Value::Null);
}

/// A server that stops removes its counts with its pid file.
#[test]
fn a_stopped_server_removes_its_counts() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(project.path());
    project.start();
    let counted = project.file("app.pid.status");
    eventually("the first counts", || counted.exists());
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("stop")
        .arg(project.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!counted.exists());
    assert!(!project.file("app.pid").exists());
}

/// `stop` sends SIGTERM and waits until the server has gone, and the pid
/// file with it; stopping a server that isn't running succeeds.
#[test]
fn stop_stops_the_server_and_removes_its_pid_file() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    let stop = || {
        Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg("stop")
            .arg(project.path())
            .output()
            .unwrap()
    };
    let output = stop();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stderr), format!("stopped process {pid}\n"));
    // Gone when `stop` returns: no waiting here.
    assert!(!alive(pid));
    assert!(!project.file("app.pid").exists());
    let log = project.log();
    assert!(log.contains("shutting down\n"), "{log}");
    assert!(log.ends_with("stopped\n"), "{log}");

    let output = stop();
    assert!(output.status.success());
    assert_eq!(
        text(&output.stderr),
        format!(
            "not running: there's no pid file {}, so there's nothing to stop\n",
            project.file("app.pid").display()
        )
    );
}

/// SIGUSR1 opens the log file again: once rotation has moved it away,
/// new entries go to a new file at `logFile`, and none to the old one.
#[test]
fn sigusr1_opens_the_log_file_again() {
    let project = Project::new(
        &format!("{DAEMON}\n[profiles.production.log]\nrequests = true\n"),
        INDEX,
    );
    let _cleanup = Cleanup::of(project.path());
    let pid = project.start();
    project.get("/before");
    std::fs::rename(project.file("app.log"), project.file("app.log.1")).unwrap();
    signal("USR1", pid);
    eventually("a new log file", || project.file("app.log").exists());
    project.get("/after");
    eventually("the request's entry", || {
        project.log().contains("GET /after")
    });
    let old = std::fs::read_to_string(project.file("app.log.1")).unwrap();
    assert!(old.contains("GET /before 200"), "{old}");
    assert!(!old.contains("/after"), "{old}");
    let new = project.log();
    let messages: Vec<&str> = new.lines().map(|line| line.get(46..).unwrap()).collect();
    assert_eq!(
        messages[0],
        format!(
            "opened the log file {} again (SIGUSR1)",
            project.file("app.log").display()
        )
    );
    assert!(messages[1].starts_with("GET /after 200 "), "{new}");
    assert_eq!(messages.len(), 2, "{new}");
}

/// A profile that names a pid file has it in the foreground too, with
/// the server's own id, and it's gone once the server stops.
#[test]
fn the_foreground_writes_and_removes_the_pid_file() {
    let project = Project::new("[profiles.production.daemon]\npidFile = 'app.pid'\n", INDEX);
    let _cleanup = Cleanup::of(project.path());
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(project.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid_file = project.file("app.pid");
    eventually("the pid file", || {
        std::fs::read_to_string(&pid_file).is_ok_and(|text| text.ends_with('\n'))
    });
    assert_eq!(
        std::fs::read_to_string(&pid_file).unwrap(),
        format!("{}\n", child.id())
    );
    eventually("the server to listen", || {
        UnixStream::connect(&project.socket).is_ok()
    });
    signal("TERM", child.id());
    assert!(child.wait().unwrap().success());
    assert!(!pid_file.exists());
}

/// Answers as [`INDEX`] does, after a top level that takes a while to
/// compute: long enough that a server accepting connections before its
/// signal handlers were in place would be found doing so.
const SLOW: &str = "import @skate.http [Application, Request, Response];

constant warm = (): integer => {
    mutable i = 0;
    while (i < 300_000) {
        i += 1;
    }
    return i;
};

export constant warmed = warm();

constant respond = (
    request: Request,
    response: Response,
    context: {},
): Response => response.setJson(string, request.url.path);

export constant app = Application.create(onRequest = respond, context = {});
";

/// Connects to the socket until it accepts, with no pause between
/// tries, so a signal sent next comes as soon after as it can. `started`
/// is the process that was started, which stops early if the server
/// can't start.
///
/// A Unix socket rather than a port: a port free when the test picked
/// it can be taken by another test's server before this one binds it,
/// and connecting as fast as it can from many tests at once uses up the
/// ports outgoing connections are given. The server sets its signal
/// handlers before it listens on either.
fn first_accepted(socket: &Path, started: &mut std::process::Child) {
    let since = Instant::now();
    while UnixStream::connect(socket).is_err() {
        if let Some(status) = started.try_wait().unwrap() {
            assert!(status.success(), "the server stopped before it listened");
        }
        assert!(
            since.elapsed() < Duration::from_secs(60),
            "the server never listened"
        );
    }
}

/// SIGTERM sent the instant a server first accepts a connection is
/// handled as one sent later is: the server stops, removes its pid file
/// and exits with 0. Its handlers are installed before it listens, so
/// the signal's default action, which would kill it, never applies once
/// anything can connect. Twenty times, since a race is lost only now and
/// then.
#[test]
fn sigterm_as_the_port_first_accepts_stops_the_server_cleanly() {
    for attempt in 0..20 {
        let project = Project::new("[profiles.production.daemon]\npidFile = 'app.pid'\n", SLOW);
        let _cleanup = Cleanup::of(project.path());
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(project.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        first_accepted(&project.socket, &mut child);
        rustix::process::kill_process(
            rustix::process::Pid::from_raw(child.id() as i32).unwrap(),
            rustix::process::Signal::TERM,
        )
        .unwrap();
        // A signal that comes as a handler is being set can be lost, and
        // the server then serves on: a failure, not a wait for ever.
        let since = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if since.elapsed() > Duration::from_secs(60) {
                let _ = child.kill();
                panic!("attempt {attempt}: the server didn't stop on SIGTERM");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let output = child.wait_with_output().unwrap();
        let stderr = text(&output.stderr);
        assert!(
            output.status.success(),
            "attempt {attempt}: {:?}\n{stderr}",
            output.status
        );
        assert!(
            stderr.ends_with("stopped\n"),
            "attempt {attempt}:\n{stderr}"
        );
        assert!(!project.file("app.pid").exists(), "attempt {attempt}");
    }
}

/// The same in the background: SIGTERM sent to the server the instant
/// it first accepts a connection, by the id in its pid file, stops it
/// cleanly, without waiting for `-d` to return.
#[test]
fn sigterm_as_the_port_first_accepts_stops_a_background_server_cleanly() {
    for attempt in 0..10 {
        let project = Project::new(DAEMON, SLOW);
        let _cleanup = Cleanup::of(project.path());
        let mut starting = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg("-d")
            .arg(project.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        first_accepted(&project.socket, &mut starting);
        let pid_file = project.file("app.pid");
        let pid: u32 = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|text| text.trim_end().parse().ok())
            .unwrap_or_else(|| panic!("attempt {attempt}: the pid file, once it listens"));
        rustix::process::kill_process(
            rustix::process::Pid::from_raw(pid as i32).unwrap(),
            rustix::process::Signal::TERM,
        )
        .unwrap();
        // `-d` first: the server is its child, so until it has returned,
        // a server that has exited is still there for it to collect.
        let waited = starting.wait_with_output().unwrap();
        assert!(waited.status.success(), "attempt {attempt}");
        eventually("the server to stop", || !alive(pid));
        let log = project.log();
        assert!(log.ends_with("stopped\n"), "attempt {attempt}:\n{log}");
        assert!(!pid_file.exists(), "attempt {attempt}");
    }
}

/// `-d` with no `[daemon]` files, and `stop` and `status` with no pid
/// file, are refused with the lines to add (E0722).
#[test]
fn the_daemon_files_are_asked_for_with_the_lines_to_add() {
    let project = Project::new("", INDEX);
    let _cleanup = Cleanup::of(project.path());
    let output = project.serve(&["-d"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    let name = project
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        stderr.starts_with(&format!(
            "error[E0722]: `skate serve -d` needs a pid file and a log file, and profile `production` names neither
 │
 ├ note: A server in the background has no terminal: it writes its log to `logFile`, and its process id to `pidFile`, where `skate serve stop` and `skate serve status` find it.
 ╰ help: add them to skate.toml (these relative paths start at the working directory, {}):
             [profiles.production.daemon]
             pidFile = '{name}.pid'
             logFile = '{name}.log'
",
            project.path().display()
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains("not starting: the profile names no files for a server in the background"),
        "{stderr}"
    );
    // The lines it gives are lines that work.
    let mut config = std::fs::read_to_string(project.file("skate.toml")).unwrap();
    config.push_str(&format!(
        "\n[profiles.production.daemon]\npidFile = '{name}.pid'\nlogFile = '{name}.log'\n"
    ));
    std::fs::write(project.file("skate.toml"), config).unwrap();
    let output = project.serve(&["-d"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(project.get("/"), (200, "\"/\"".to_string()));
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("stop")
        .arg(project.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));

    // One file named, the other asked for under the same heading.
    let project = Project::new("[profiles.production.daemon]\npidFile = 'app.pid'\n", INDEX);
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("error[E0722]: `skate serve -d` needs a pid file and a log file, and profile `production` names no `logFile`"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "help: add it under `[profiles.production.daemon]`, beside `pidFile` (these relative paths start at the working directory, {}):\n             logFile = '",
            project.path().display()
        )),
        "{stderr}"
    );

    for command in ["stop", "status"] {
        let project = Project::new("", INDEX);
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(command)
            .arg(project.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = text(&output.stderr);
        assert!(
            stderr.starts_with(&format!(
                "error[E0722]: `skate serve {command}` finds the server through its pid file, and profile `production` names none"
            )),
            "{stderr}"
        );
        assert!(
            stderr.contains("[profiles.production.daemon]\n"),
            "{stderr}"
        );
    }
}

/// The commands' names are reserved: in a folder holding a project named
/// like one, the bare command is refused as ambiguous, and `./stop`
/// serves the project.
#[test]
fn a_project_named_like_a_command_is_written_with_a_path() {
    let parent = tempfile::tempdir().unwrap();
    std::fs::create_dir(parent.path().join("stop")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("stop")
        .current_dir(parent.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        "error: `skate serve stop` could mean two things here: `stop` is a command of `skate serve`, and there's also a folder named `stop` in this directory. To serve that project, write `skate serve ./stop`; to stop the server of the project here, name it: `skate serve stop skate.toml`\n"
    );
    // Before the command, a project or `-d` is refused, never guessed at.
    for (args, says) in [
        (
            ["app", "stop"],
            "error: the project goes after the command: `skate serve stop ./app`\n",
        ),
        (
            ["-d", "stop"],
            "error: `-d` starts a server in the background, and `skate serve stop` doesn't take it: run `skate serve stop`\n",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .current_dir(parent.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(text(&output.stderr), says);
    }
    // `./stop` is the project: here, one with no `skate.toml`.
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("./stop")
        .current_dir(parent.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr).contains("not starting: couldn't read ./stop/skate.toml"),
        "{}",
        text(&output.stderr)
    );
}

/// The rotated logs beside `app.log`, by name.
fn rotated(project: &Project) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(project.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("app.log."))
        .collect();
    names.sort();
    names
}

fn gunzip(path: &Path) -> String {
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    text
}

/// `rotateLog` as a real server starts, on the system's clock, with what
/// an earlier run left: a `logFile` last written in an earlier period is
/// renamed for that period and compressed, a rotated file left
/// uncompressed is compressed, and then only the newest `keepLogs` of
/// the server's own compressed files are kept; a name it doesn't write
/// is left alone. What happens at each boundary is the `Rotator`'s own
/// test, in `src/rotate.rs`, on a clock that test moves. (decisions:
/// *Daemon mode and server control*, log rotation; `tools/log#rotating`.)
#[test]
fn the_server_rotates_and_trims_what_an_earlier_run_left_as_it_starts() {
    let project = Project::new(
        &format!(
            "{DAEMON}rotateLog = '1d'\nkeepLogs = 2\n\n[profiles.production.log]\nrequests = true\n"
        ),
        INDEX,
    );
    let _cleanup = Cleanup::of(project.path());
    // The log an earlier run last wrote to on 4 March 2020.
    std::fs::write(project.file("app.log"), "the fourth\n").unwrap();
    let fourth: jiff::Timestamp = "2020-03-04T05:06:07Z".parse().unwrap();
    std::fs::File::options()
        .write(true)
        .open(project.file("app.log"))
        .unwrap()
        .set_modified(fourth.try_into().unwrap())
        .unwrap();
    // A file it renamed and was stopped before it compressed it.
    std::fs::write(project.file("app.log.2020-03-03"), "the third\n").unwrap();
    // Two it compressed, and one it didn't write.
    for (name, text) in [
        ("app.log.2020-03-01.gz", "the first\n"),
        ("app.log.2020-03-02.gz", "the second\n"),
    ] {
        let mut encoder = flate2::write::GzEncoder::new(
            std::fs::File::create(project.file(name)).unwrap(),
            flate2::Compression::default(),
        );
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap();
    }
    std::fs::write(project.file("app.log.old.gz"), "not the server's\n").unwrap();

    let pid = project.start();
    let shown = |name: &str| project.file(name).display().to_string();
    let expected = [
        format!(
            "compressed {}, a rotated log that wasn't compressed yet",
            shown("app.log.2020-03-03")
        ),
        format!(
            "compressed {}, a rotated log that wasn't compressed yet",
            shown("app.log.2020-03-04")
        ),
        format!(
            "deleted {}: keepLogs keeps only the newest 2 rotated logs",
            shown("app.log.2020-03-01.gz")
        ),
        format!(
            "deleted {}: keepLogs keeps only the newest 2 rotated logs",
            shown("app.log.2020-03-02.gz")
        ),
    ];
    // The rotation's lines in the new log, after their time and level.
    let said = || -> Vec<String> {
        project
            .log()
            .lines()
            .filter_map(|line| line.get(46..))
            .filter(|message| message.starts_with("compressed ") || message.starts_with("deleted "))
            .map(str::to_string)
            .collect()
    };
    // Waited for as `eventually` does, then compared, so a rotation
    // that does too little fails with what it did.
    let started = Instant::now();
    while said().len() < expected.len() && started.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(said(), expected);
    assert_eq!(
        rotated(&project),
        [
            "app.log.2020-03-03.gz",
            "app.log.2020-03-04.gz",
            "app.log.old.gz"
        ]
    );
    assert_eq!(
        gunzip(&project.file("app.log.2020-03-03.gz")),
        "the third\n"
    );
    assert_eq!(
        gunzip(&project.file("app.log.2020-03-04.gz")),
        "the fourth\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.file("app.log.old.gz")).unwrap(),
        "not the server's\n"
    );
    // This run's log holds only its own entries.
    assert_eq!(project.get("/now"), (200, "\"/now\"".to_string()));
    eventually("the request's entry", || {
        project.log().contains("GET /now 200")
    });
    assert!(!project.log().contains("the fourth"), "{}", project.log());
    signal("TERM", pid);
    eventually("the server to stop", || !alive(pid));
}

/// A profile that rotates its log, run in the foreground: the log stays
/// on standard error, and the server says it isn't rotating it.
#[test]
fn the_foreground_says_it_doesnt_rotate_the_log() {
    let project = Project::new(&format!("{DAEMON}rotateLog = '1d'\nkeepLogs = 14\n"), INDEX);
    let _cleanup = Cleanup::of(project.path());
    let child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(project.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    eventually("the server to listen", || {
        UnixStream::connect(&project.socket).is_ok()
    });
    // Answered once it's serving, with its signal handlers in place: it
    // listens before that.
    assert_eq!(project.get("/"), (200, "\"/\"".to_string()));
    signal("TERM", child.id());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stderr = text(&output.stderr);
    let messages: Vec<&str> = stderr.lines().map(|line| line.get(46..).unwrap()).collect();
    assert_eq!(
        messages[1],
        "not rotating the log: `rotateLog` rotates `logFile`, which only a server started with `-d` writes. In the foreground the log goes to standard error, for the supervisor to keep",
        "{stderr}"
    );
    assert!(!project.file("app.log").exists());
}
