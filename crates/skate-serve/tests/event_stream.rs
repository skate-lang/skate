//! Event streams in a real server, read by a raw client as the bytes
//! arrive (`client/`) (decisions: *WebSockets and pub/sub*, 18, 29 and
//! 30; `std/http#event-streams`):
//!
//! - one group sends to event streams and WebSockets alike, with no run
//!   per member;
//! - a message's lines are written as one event;
//! - one stream past `eventStreams.maximum` is answered 503, and
//!   WebSockets keep their own maximum;
//! - a reload ends the old version's streams, spread out. Each has
//!   already been sent its `retry:`, and its `onClose` runs on the old
//!   code;
//! - a shutdown ends every stream.
//!
//! The same features under a test's client are in
//! `corpus/features/event_stream`; the runtime's own cases
//! (the keep-alive, a stalled reader) are `skate-runtime`'s
//! `event_stream.rs`.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::{Client, Stream, address, ask, opening, socket_in};

/// The app the tests serve, its lines tagged with `code` so a reload can
/// be told apart.
///
/// - `GET /events` opens an event stream, which joins the group `all`
///   and says `{code}: ready`; its `onClose` logs `goodbye from the
///   {code} code`.
/// - `GET /socket` opens a WebSocket, which joins `all` and says `ready`.
/// - `POST /announce?text=t` sends `t` to `all` and answers with how many
///   are in it; with `hold`, it then holds its worker for three seconds.
fn app(code: &str) -> String {
    format!(
        "import @skate.http [Application, EventStream, EventStreamHandler, Request, Response, Routes];
import @skate.http.groups [ConnectionGroups];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.log [log];
import @skate.timestamp [Duration, Timestamp];

type Context = {{ groups: ConnectionGroups }};

constant watch = (stream: EventStream, state: {{}}, context: Context): Result<{{}}, Error> => {{
    context.groups.add(stream, 'all');
    try stream.sendText('{code}: ready');
    return ok(state);
}};

constant goodbye = (stream: EventStream, state: {{}}, context: Context): Result<void, Error> => {{
    log('info', 'goodbye from the {code} code');
    return ok();
}};

constant join = (socket: WebSocket, state: {{}}, context: Context): Result<{{}}, Error> => {{
    context.groups.add(socket, 'all');
    try socket.sendText('ready');
    return ok(state);
}};

constant events = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    ok(response.setEventStream(request, EventStreamHandler.create(onOpen = watch, onClose = goodbye), context));

constant openSocket = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    response.upgrade(request, WebSocketHandler.create(onOpen = join), context);

constant announce = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {{
    context.groups.sendText('all', request.url.query.get('text') ?? '');
    constant counted = context.groups.count('all');
    if (request.url.query.get('hold') != null) {{
        constant until = Timestamp.now() + Duration.fromSeconds(3);
        while (Timestamp.now() < until) {{}}
    }}
    return ok(response.setText(`{{counted}}`));
}};

constant pages = Routes.create(Context)
    .add('GET', '/events', events)
    .add('GET', '/socket', openSocket)
    .add('POST', '/announce', announce)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    onRequest = respond,
    context = Context({{ groups: ConnectionGroups.create() }}),
);
"
    )
}

/// A project in a new temporary directory, listening on a Unix socket
/// there.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Project {
    /// `config` is the rest of `skate.toml` after the server's address:
    /// lines before any heading are the server's (`workers = 4`).
    fn new(config: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
        };
        std::fs::create_dir_all(project.file("src")).unwrap();
        std::fs::write(
            project.file("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n[profiles.production.server]\naddress = '{}'\n{config}",
                skate_config::read_current_minor(),
                address(&project.socket)
            ),
        )
        .unwrap();
        project.write(&app("old"));
        project
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Writes `src/index.sk8` again, for a reload.
    fn write(&self, index: &str) {
        std::fs::write(self.file("src/index.sk8"), index).unwrap();
    }

    /// `skate serve` in the foreground, once it's listening.
    fn serve(&self) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(self.path())
            .current_dir(std::env::temp_dir())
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
        let server = Server {
            child,
            log,
            reader: Some(reader),
            socket: self.socket.clone(),
        };
        server.wait_for("listening on ");
        server
    }
}

/// A server in the foreground, its log read as it's written.
struct Server {
    child: Child,
    log: Arc<Mutex<String>>,
    /// Reads the server's stderr into `log`, a line at a time, until the
    /// server exits.
    reader: Option<std::thread::JoinHandle<()>>,
    socket: PathBuf,
}

impl Server {
    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Sends SIGTERM and waits for a clean exit; returns the log.
    fn stop(mut self) -> String {
        signal("TERM", self.child.id());
        let exit = self.child.wait().unwrap();
        // Every line the server wrote, once the reader has read them.
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
        let log = self.log();
        assert!(exit.success(), "{log}");
        log
    }

    /// The log's messages, at every level.
    fn messages(&self) -> Vec<String> {
        self.log()
            .lines()
            .map(|line| line.get(46..).unwrap_or_default().to_string())
            .collect()
    }

    /// Waits for a line whose message starts with `start`, and gives it.
    fn wait_for(&self, start: &str) -> String {
        let started = Instant::now();
        loop {
            if let Some(found) = self.messages().into_iter().find(|m| m.starts_with(start)) {
                return found;
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for a line starting {start:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opens an event stream on `/events`, and reads its `retry:` and its
    /// `ready`: it's in the group then. Gives the `retry:`'s wait.
    fn watch(&self, code: &str) -> (Stream, u64) {
        let mut stream = Stream::open(&self.socket, "/events");
        let retry = stream.block();
        let wait = retry
            .strip_prefix("retry: ")
            .and_then(|rest| rest.strip_suffix("\n\n"))
            .and_then(|wait| wait.parse().ok())
            .unwrap_or_else(|| panic!("not a retry first: {retry:?}"));
        assert_eq!(stream.event(), format!("data: {code}: ready\n\n"));
        (stream, wait)
    }

    /// Opens a WebSocket on `/socket`, and reads its `ready`.
    fn join(&self) -> Client {
        let mut client = Client::connect(&self.socket, "/socket", "");
        assert_eq!(client.read(), "ready");
        client
    }

    /// Sends a `POST` to `target` without waiting for the answer.
    fn post(&self, target: &str) -> UnixStream {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "POST {target} HTTP/1.1\r\nHost: app.example.com\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        stream
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The answer to a request: its status line, and its body.
fn answer(mut stream: UnixStream) -> (String, String) {
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    (head.lines().next().unwrap().to_string(), body.to_string())
}

/// How long to wait for what a server does.
const WAIT: Duration = Duration::from_secs(20);

fn signal(name: &str, pid: u32) {
    let status = Command::new("kill")
        .args([&format!("-{name}"), &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

/// The messages of `log`'s lines at `level`.
fn at(log: &str, level: &str) -> Vec<String> {
    log.lines()
        .filter(|line| line.get(25..32).map(str::trim_end) == Some(level))
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

/// A group of fifty streams and fifty WebSockets, and one worker.
/// The run that sends to it holds that worker for three seconds after
/// sending, so a run per member would have to wait for it: every member
/// of either kind has the message while the `POST` that sent it is still
/// unanswered. A message of two lines reaches a stream as one event of
/// two `data:` lines, and a WebSocket whole (decisions: *WebSockets and
/// pub/sub*, 1, 29 and 30).
#[test]
fn streams_and_websockets_in_one_group_get_one_send_with_no_run_per_member() {
    let project = Project::new("workers = 1\n");
    let server = project.serve();
    let mut streams: Vec<Stream> = (0..50).map(|_| server.watch("old").0).collect();
    let mut sockets: Vec<Client> = (0..50).map(|_| server.join()).collect();
    let sent = Instant::now();
    let mut post = server.post("/announce?text=news&hold");
    for stream in &mut streams {
        assert_eq!(stream.event(), "data: news\n\n");
    }
    for socket in &mut sockets {
        assert_eq!(socket.read(), "news");
    }
    let read = sent.elapsed();
    post.set_nonblocking(true).unwrap();
    let mut byte = [0];
    // A byte read here fails the case below, so it's no loss to take it.
    let unanswered = post.read(&mut byte);
    assert!(
        matches!(&unanswered, Err(error) if error.kind() == ErrorKind::WouldBlock),
        "the POST was answered before the members read the message ({unanswered:?}, after {read:?})"
    );
    post.set_nonblocking(false).unwrap();
    let (status, body) = answer(post);
    assert_eq!((status.as_str(), body.as_str()), ("HTTP/1.1 200 OK", "100"));

    let (_, body) = answer(server.post("/announce?text=a%0Ab"));
    assert_eq!(body, "100");
    assert_eq!(streams[0].event(), "data: a\ndata: b\n\n");
    assert_eq!(sockets[0].read(), "a\nb");
}

/// `eventStreams.maximum` streams open, and one more is answered 503,
/// logged naming the setting; WebSockets have their own maximum, so one
/// still opens.
#[test]
fn one_stream_past_the_maximum_is_answered_503_and_websockets_still_open() {
    let project = Project::new("\n[profiles.production.eventStreams]\nmaximum = 2\n");
    let server = project.serve();
    let _streams = [server.watch("old"), server.watch("old")];
    let (_, head) = ask(&server.socket, &opening("/events"));
    assert!(head.starts_with("HTTP/1.1 503"), "{head}");
    server.wait_for("GET /events 503 ");
    assert!(
        server
            .log()
            .contains("eventStreams.maximum (2) streams are open"),
        "{}",
        server.log()
    );
    let _socket = server.join();
}

/// A reload ends the old version's two streams, spread over the window
/// (here `shutdown_timeout`, 2s): the second a second after the first.
/// Each was told a `retry:` of one to five seconds as it opened, the two
/// different, so their browsers reconnect, and not at once; each
/// `onClose` runs on the old code; a stream opened after the reload
/// runs the new code and stays open; the reload line counts the old
/// version's connections (decisions: *WebSockets and pub/sub*, 18 and
/// 30).
#[test]
fn a_reload_ends_the_old_versions_streams_spread_out() {
    let project = Project::new("shutdown_timeout = '2s'\n");
    let server = project.serve();
    let (first, first_wait) = server.watch("old");
    let (second, second_wait) = server.watch("old");
    for wait in [first_wait, second_wait] {
        assert!((1000..=5000).contains(&wait), "{wait}");
    }
    assert_ne!(first_wait, second_wait);
    let waiting = [first, second].map(|mut stream| std::thread::spawn(move || stream.end()));

    project.write(&app("new"));
    signal("HUP", server.child.id());
    server.wait_for("reloaded: version 2 ");
    let (mut new, _) = server.watch("new");
    let [(first, at_first), (second, at_second)] = waiting.map(|thread| thread.join().unwrap());
    assert_eq!((first.as_str(), second.as_str()), ("", ""));
    let apart = at_second - at_first;
    assert!(
        apart >= Duration::from_millis(800) && apart <= Duration::from_millis(1500),
        "ended {apart:?} apart"
    );
    let reloaded = server.wait_for("reloaded: version 2 ");
    assert!(
        reloaded.contains("closing 2 connections of version 1 over 2s"),
        "{reloaded}"
    );
    server.wait_for("version 1 has finished its last request");
    let goodbyes: Vec<String> = at(&server.log(), "info")
        .into_iter()
        .filter(|m| m.starts_with("goodbye "))
        .map(|m| m.split(" (src/").next().unwrap().to_string())
        .collect();
    assert_eq!(
        goodbyes,
        ["goodbye from the old code", "goodbye from the old code"]
    );
    let (_, body) = answer(server.post("/announce?text=after"));
    assert_eq!(body, "1");
    assert_eq!(new.event(), "data: after\n\n");
    assert!(!new.ended);
    drop(new);
    server.stop();
}

/// SIGTERM ends each stream, and each one's `onClose` runs before the
/// server stops (decisions: *WebSockets and pub/sub*, 18 and 30).
#[test]
fn shutdown_ends_each_stream_and_runs_its_on_close() {
    let project = Project::new("");
    let server = project.serve();
    let streams = [server.watch("old").0, server.watch("old").0];
    let waiting = streams.map(|mut stream| std::thread::spawn(move || stream.end().0));
    let log = server.stop();
    let rest = waiting.map(|thread| thread.join().unwrap());
    assert_eq!(rest, ["", ""]);
    let goodbyes = at(&log, "info")
        .into_iter()
        .filter(|m| m.starts_with("goodbye "))
        .count();
    assert_eq!(goodbyes, 2, "{log}");
}

/// The startup log gives event streams' worst case and idle figure, as
/// it does WebSockets'.
#[test]
fn the_startup_log_sizes_the_event_streams() {
    let project =
        Project::new("\n[profiles.production.eventStreams]\nmaximum = 10\nbuffer = '64KB'\n");
    let server = project.serve();
    let line = server.wait_for("event streams: ");
    assert_eq!(
        line,
        "event streams: up to 10, at most 860KB (60KB when idle)"
    );
    let _ = server.stop();
}
