//! WebSockets in a real server, tested with a raw client written frame
//! by frame (`client/`) (decisions: *WebSockets and pub/sub*, 1 to 5, 11 to
//! 15; `@skate.http.websocket.sk8`). The server runs the corpus's app:
//!
//! - it accepts a page's `upgrade`, checks the `Origin`, and keeps its
//!   state across messages;
//! - it sends text and JSON, takes and sends binary messages byte for
//!   byte, and closes with its code;
//! - it closes 1011 for a failure or a state over `websockets.state`,
//!   1003 for a message it has no function for, and 1009 for one over
//!   `websockets.message`;
//! - one connection's events wait for one another, and another
//!   connection's don't.
//!
//! The same app under a test's client, with no server, is
//! `corpus/features/websocket`. The last tests are of what a reload and
//! a shutdown do to the connections, and the log's lines for each
//! (decision 18, and the logging section). They start and reload the
//! server as `reload.rs` does.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::{
    ACCEPT, BINARY, CLOSE, CONTINUATION, Client, PING, PONG, address, ask, handshake, socket_in,
};

/// The corpus's app, as it's served.
fn corpus_app() -> String {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/features/websocket/src/index.sk8");
    std::fs::read_to_string(path).unwrap()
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
    fn new(config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
        };
        std::fs::create_dir_all(project.file("src")).unwrap();
        std::fs::write(
            project.file("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\ntrustedOrigins = ['https://chat.example.com']\n\n[profiles.production.server]\naddress = '{}'\n{config}",
                skate_config::read_current_minor(),
                address(&project.socket)
            ),
        )
        .unwrap();
        std::fs::write(project.file("src/index.sk8"), index).unwrap();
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

    fn pid(&self) -> u32 {
        self.child.id()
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

    /// Opens a WebSocket on `path`, with `extra` headers.
    fn connect(&self, path: &str, extra: &str) -> Client {
        let (stream, head) = ask(&self.socket, &handshake(path, extra));
        assert!(head.starts_with("HTTP/1.1 101"), "{head}\n{}", self.log());
        Client { stream, head }
    }

    /// The status a handshake on `path`, with `extra` headers, gets.
    fn status(&self, path: &str, extra: &str) -> u16 {
        let (_, head) = ask(&self.socket, &handshake(path, extra));
        head[9..12].parse().unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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

/// Waits up to [`WAIT`] for `done`.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < WAIT, "timed out waiting: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The messages of `log`'s lines at `level`.
fn at(log: &str, level: &str) -> Vec<String> {
    log.lines()
        .filter(|line| line.get(25..32).map(str::trim_end) == Some(level))
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

/// The corpus's app, served with `websockets.state` at 1KB and
/// `websockets.message` at 4KB as the case runs it.
fn corpus_server() -> (Project, Server) {
    let project = Project::new(
        "\n[profiles.production.websockets]\nstate = '1KB'\nmessage = '4KB'\n",
        &corpus_app(),
    );
    let server = project.serve();
    (project, server)
}

/// A route's handler upgrades: the 101 carries the accept key, `onOpen`
/// speaks first, and each message is answered with the count the state
/// carried from the one before (1, 2, 3, where a state not carried would
/// give 1, 1, 1). The client's close is answered with its code, and
/// `onClose` ran with it (decisions: *WebSockets and pub/sub*, 2 to 4).
#[test]
fn a_page_upgrades_and_its_state_carries_from_message_to_message() {
    let (_project, server) = corpus_server();
    let mut client = server.connect("/count", "");
    assert_eq!(client.header("sec-websocket-accept"), Some(ACCEPT));
    assert_eq!(client.header("upgrade"), Some("websocket"));
    assert_eq!(client.read(), "ready");
    for text in ["a", "b", "c"] {
        client.text(text);
    }
    assert_eq!(
        [client.read(), client.read(), client.read()],
        ["a 1", "b 2", "c 3"]
    );
    client.close(4001, "done here");
    assert_eq!(client.closed(), (4001, "done here".to_string()));
}

/// `sendJson` sends the value as JSON text, every escape intact.
#[test]
fn send_json_sends_the_value_as_json() {
    let (_project, server) = corpus_server();
    let mut client = server.connect("/json", "");
    client.text("say \"hi\"\n");
    assert_eq!(client.read(), r#"{"seen":1,"text":"say \"hi\"\n"}"#);
}

/// `socket.close(4000, reason)` closes with that code and its 123-byte
/// reason, after what was sent before it (decisions: *WebSockets and
/// pub/sub*, 15).
#[test]
fn close_sends_its_code_and_reason() {
    let (_project, server) = corpus_server();
    let mut client = server.connect("/late", "");
    client.text("close");
    assert_eq!(client.closed(), (4000, "€".repeat(41)));
}

/// The `Origin` is checked inside `upgrade`, always: none passes, the
/// site's own scheme and host in other capitals passes, another host is
/// refused 403 and logged, a trusted origin passes, the same host with
/// `http://` against a trusted `https://` is refused, and so is the
/// site's own host with `https://`, since this server is `http`.
#[test]
fn the_origin_is_checked_against_the_site_and_the_trusted_origins() {
    let (_project, server) = corpus_server();
    let statuses = [
        "",
        "Origin: http://APP.example.com\r\n",
        "Origin: https://evil.example\r\n",
        "Origin: https://chat.example.com\r\n",
        "Origin: http://chat.example.com\r\n",
        "Origin: https://app.example.com\r\n",
    ]
    .map(|origin| server.status("/count", origin));
    assert_eq!(statuses, [101, 101, 403, 101, 403, 403]);
    server.wait_for("refused a cross-origin WebSocket: GET /count (origin: https://evil.example)");
}

/// A function that fails is logged with what it failed with, and the
/// connection is closed 1011; so is one whose state is over
/// `websockets.state`, the log naming the setting (decisions:
/// *WebSockets and pub/sub*, 4).
#[test]
fn a_failure_or_a_state_over_the_limit_closes_1011() {
    let (_project, server) = corpus_server();
    let mut failing = server.connect("/fails", "");
    assert_eq!(failing.read(), "ready");
    failing.text("one");
    failing.text("fail");
    assert_eq!(failing.closed(), (1011, String::new()));
    server.wait_for("GET /fails: the WebSocket's `onTextMessage` failed: the disk is full");
    server.wait_for("GET /fails closed 1011 after ");
    let mut big = server.connect("/big", "");
    big.text("short");
    big.text(&"x".repeat(2000));
    assert_eq!(big.closed(), (1011, String::new()));
    let line = server.wait_for("GET /big: the WebSocket's `onTextMessage` returned a state of ");
    assert!(
        line.contains("more than `websockets.state` allows (1KB)"),
        "{line}"
    );
}

/// A message of a kind the handler has no function for closes 1003, and
/// the warning names the function to add: text to a handler with only
/// `onOpen`, text to one with only `onBinaryMessage`, and binary to one
/// with no `onBinaryMessage`, though text on that connection had just
/// been answered (decisions: *WebSockets and pub/sub*, 11 and the `on*`
/// names).
#[test]
fn a_message_with_no_function_for_it_closes_1003() {
    let (_project, server) = corpus_server();
    let mut push = server.connect("/push", "");
    assert_eq!(push.read(), "welcome");
    push.text("hi");
    assert_eq!(push.closed(), (1003, String::new()));
    server.wait_for(
        "GET /push closed 1003: a text message arrived, and its handler has no `onTextMessage`",
    );
    let mut bytes = server.connect("/bytes", "");
    bytes.send(BINARY, b"\x01");
    assert_eq!(bytes.read_bytes(), b"\x01");
    bytes.text("hi");
    assert_eq!(bytes.closed(), (1003, String::new()));
    server.wait_for(
        "GET /bytes closed 1003: a text message arrived, and its handler has no `onTextMessage`",
    );
    let mut count = server.connect("/count", "");
    assert_eq!(count.read(), "ready");
    count.text("a");
    assert_eq!(count.read(), "a 1");
    count.send(BINARY, b"\x00\x01");
    assert_eq!(count.closed(), (1003, String::new()));
    server.wait_for(
        "GET /count closed 1003: a binary message arrived, and its handler has no `onBinaryMessage`",
    );
}

/// Every byte value, 0x00 to 0xff, comes back from `onBinaryMessage`
/// through `sendBytes` exactly, as a binary message: a NUL, bytes UTF-8
/// never uses and continuations with nothing before them, which a text
/// path would replace or refuse. A message of no bytes comes back as
/// one, not as nothing (decisions: *WebSockets and pub/sub*, 11).
#[test]
fn every_byte_value_comes_back_exactly() {
    let (_project, server) = corpus_server();
    let mut client = server.connect("/bytes", "");
    let every: Vec<u8> = (0..=255).collect();
    client.send(BINARY, &every);
    assert_eq!(client.read_bytes(), every);
    client.send(BINARY, b"");
    assert_eq!(client.read_bytes(), b"");
    let backwards: Vec<u8> = (0..=255).rev().collect();
    client.send(BINARY, &backwards);
    assert_eq!(client.read_bytes(), backwards);
}

/// A binary message sent in three pieces, with a ping between the second
/// and third, reaches `onBinaryMessage` once, whole, as bytes: its length
/// is the three pieces' together, and its bytes come back in order. The
/// pong comes first.
#[test]
fn a_binary_message_in_pieces_arrives_whole() {
    let (_project, server) = corpus_server();
    let mut client = server.connect("/measure", "");
    let pieces: [&[u8]; 3] = [b"\x00\xff", b"\x80\x01\x02", b"\xfe"];
    client.send_frame(BINARY, pieces[0], false);
    client.send_frame(CONTINUATION, pieces[1], false);
    client.send(PING, b"still there?");
    client.send_frame(CONTINUATION, pieces[2], true);
    let pong = client.frame();
    assert_eq!(
        (pong.opcode, pong.payload),
        (PONG, b"still there?".to_vec())
    );
    assert_eq!(client.read(), "6");
    assert_eq!(client.read_bytes(), pieces.concat());
    assert_eq!(client.frame_within(Duration::from_millis(300)), None);
}

/// Text and binary on one connection each reach their own function, in
/// the order they were sent, with the state counting across both (1, 2,
/// 3, 4, where a state kept per kind would give 1, 1, 2, 2); the binary
/// handler's own bytes come back between its text.
#[test]
fn text_and_binary_on_one_connection_each_reach_their_function_in_order() {
    let (_project, server) = corpus_server();
    let mut client = server.connect("/mixed", "");
    client.text("a");
    client.send(BINARY, b"\x01");
    client.text("b");
    client.send(BINARY, b"\x02\x03");
    assert_eq!(client.read(), "text a 1");
    assert_eq!(client.read(), "bytes 01 2");
    assert_eq!(client.read_bytes(), b"\x01");
    assert_eq!(client.read(), "text b 3");
    assert_eq!(client.read(), "bytes 0203 4");
    assert_eq!(client.read_bytes(), b"\x02\x03");
}

/// `websockets.message` (4KB here) applies to binary as to text: a binary
/// message of exactly 4096 bytes arrives whole, one of 4097 closes 1009,
/// and so does one whose pieces are each under the limit but together
/// over it, checked as they arrive (decisions: *WebSockets and pub/sub*,
/// 14).
#[test]
fn a_binary_message_over_websockets_message_closes_1009() {
    let (_project, server) = corpus_server();
    let mut fits = server.connect("/measure", "");
    let exactly: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    fits.send(BINARY, &exactly);
    assert_eq!(fits.read(), "4096");
    assert_eq!(fits.read_bytes(), exactly);
    let mut over = server.connect("/measure", "");
    over.send(BINARY, &[0x80; 4097]);
    assert_eq!(over.closed(), (1009, "message too big".to_string()));
    let mut pieces = server.connect("/measure", "");
    pieces.send_frame(BINARY, &[0xff; 1500], false);
    pieces.send_frame(CONTINUATION, &[0xff; 1500], false);
    pieces.send_frame(CONTINUATION, &[0xff; 1500], true);
    assert_eq!(pieces.closed(), (1009, "message too big".to_string()));
    server.wait_for("GET /measure closed 1009 after ");
}

/// A message may come in many pieces, but not in empty ones without
/// end: 1,000 pieces arrive as one message, and a message kept open with
/// empty pieces is closed 1008 once their headers pass 64KB (about
/// 11,000 of them), before it's ever whole.
#[test]
fn a_message_in_endless_empty_pieces_closes_1008() {
    let (_project, server) = corpus_server();
    let mut many = server.connect("/measure", "");
    many.send_frame(BINARY, b"\x01", false);
    for _ in 0..998 {
        many.send_frame(CONTINUATION, b"\x02", false);
    }
    many.send_frame(CONTINUATION, b"\x03", true);
    assert_eq!(many.read(), "1000");
    let mut endless = server.connect("/measure", "");
    endless.send_frame(BINARY, b"\x01", false);
    // Sent until the server stops reading; what it does with them is
    // the close.
    for _ in 0..12_000 {
        if endless.try_send_frame(CONTINUATION, b"", false).is_err() {
            break;
        }
    }
    assert_eq!(endless.closed(), (1008, "too many pieces".to_string()));
    server.wait_for("GET /measure closed 1008 after ");
    assert!(
        server.log().contains(
            "a message came in too many pieces for its size: the pieces' own headers took more than 64KB"
        ),
        "{}",
        server.log()
    );
}

/// Each ping is answered with a pong, up to 64 pings and pongs in one
/// `websockets.ping` (30s by default); the 65th closes 1008.
#[test]
fn more_than_64_pings_in_a_ping_period_close_1008() {
    let (_project, server) = corpus_server();
    let mut client = server.connect("/measure", "");
    for n in 0..64 {
        client.send(PING, format!("{n}").as_bytes());
        let pong = client.frame();
        assert_eq!(
            (pong.opcode, pong.payload),
            (PONG, format!("{n}").into_bytes())
        );
    }
    client.send(PING, b"one more");
    assert_eq!(client.closed(), (1008, "too many pings".to_string()));
    let log = server.wait_for("GET /measure closed 1008 after ");
    assert!(
        log.contains("the client sent more than 64 pings and pongs in 30s"),
        "{log}"
    );
}

/// A binary message bigger than 64KB, whose length takes the frame's
/// eight-byte form both ways, arrives whole and goes back whole.
#[test]
fn a_large_binary_message_arrives_and_goes_back_whole() {
    let project = Project::new(
        "\n[profiles.production.websockets]\nstate = '1KB'\nmessage = '1MB'\n",
        &corpus_app(),
    );
    let server = project.serve();
    let mut client = server.connect("/measure", "");
    let large: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 256) as u8).collect();
    client.send(BINARY, &large);
    assert_eq!(client.read(), "200000");
    assert_eq!(client.read_bytes(), large);
}

/// Waits in its handler on `wait` messages: a run that holds its worker,
/// as a slow database call does.
const SLOW: &str = "import @skate.http [Application, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.timestamp [Duration, Timestamp];

constant answer = (socket: WebSocket, state: {}, text: string, context: {}): Result<{}, Error> => {
    if (text == 'wait') {
        constant until = Timestamp.now() + Duration.fromMilliseconds(1500);
        while (Timestamp.now() < until) {}
    }
    try socket.sendText(text);
    return ok(state);
};

constant respond = (request: Request, response: Response, context: {}): Response =>
    response
        .upgrade(request, WebSocketHandler.create(onTextMessage = answer), context)
        .catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = {});
";

/// Two connections' events run side by side, and one connection's in
/// order: while A's first message holds a worker for 1.5 s, B's is
/// answered at once, and A's second waits for its first (decisions:
/// *WebSockets and pub/sub*, 1).
#[test]
fn one_connection_waits_for_itself_and_not_for_another() {
    let project = Project::new("workers = 4\n", SLOW);
    let server = project.serve();
    let mut a = server.connect("/", "");
    let mut b = server.connect("/", "");
    let started = Instant::now();
    a.text("wait");
    a.text("after");
    std::thread::sleep(Duration::from_millis(100));
    b.text("quick");
    assert_eq!(b.read(), "quick");
    assert!(
        started.elapsed() < Duration::from_millis(1000),
        "B waited {:?}",
        started.elapsed()
    );
    // Nothing of A's yet: its second message waits behind its first.
    assert_eq!(a.frame_within(Duration::from_millis(500)), None);
    assert_eq!([a.read(), a.read()], ["wait", "after"]);
    assert!(started.elapsed() >= Duration::from_millis(1500));
}

/// Events a second through eight workers, for the record: eight
/// connections each sending `count` messages and reading each answer.
/// Run with `cargo test --release -p skate-serve --test websocket --
/// --ignored --nocapture`.
#[test]
#[ignore]
fn events_per_second_through_eight_workers() {
    let project = Project::new("workers = 8\n", &corpus_app());
    let server = project.serve();
    let count = 5000;
    let started = Instant::now();
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let mut client = server.connect("/pair", "");
            std::thread::spawn(move || {
                for _ in 0..count {
                    client.text("go");
                    client.read();
                    client.read();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let events = 8 * count;
    let rate = events as f64 / started.elapsed().as_secs_f64();
    println!(
        "{events} events in {:?}: {rate:.0} a second",
        started.elapsed()
    );
}

// ---- WebSockets across a reload, a shutdown, and in the log ----
//
// The connections' own cases (frames, limits, the 1012 spread under a
// clock the test moves) are in `crates/skate-runtime/tests/websocket.rs`;
// the reload harness's other cases are `reload.rs` here; status's counts
// are in `daemon.rs`.

/// Accepts a WebSocket on any path. Its functions log which code they
/// are, `old` or `new`: `onOpen` says `welcome`, each message is
/// answered with the code's name (after three seconds for `wait`),
/// and `onClose` logs the code it closed with. `onStart` sets a timer an
/// hour away, named for the code, which a released version drops.
fn chat(code: &str) -> String {
    format!(
        "import @skate.http [Application, Request, Response];
import @skate.http.websocket [Closed, WebSocket, WebSocketHandler];
import @skate.log [log];
import @skate.process [Timers];
import @skate.timestamp [Duration, Timestamp];

constant timers = Timers.create();

constant remind = (context: {{}}): Result<void, Error> => ok();

constant opened = (socket: WebSocket, state: {{}}, context: {{}}): Result<{{}}, Error> => {{
    log('info', 'opened on the {code} code');
    try socket.sendText('welcome');
    return ok(state);
}};

constant answer = (socket: WebSocket, state: {{}}, text: string, context: {{}}): Result<{{}}, Error> => {{
    if (text == 'wait') {{
        constant until = Timestamp.now() + Duration.fromSeconds(3);
        while (Timestamp.now() < until) {{}}
    }}
    try socket.sendText(`{code}: {{text}}`);
    return ok(state);
}};

constant goodbye = (socket: WebSocket, state: {{}}, closed: Closed, context: {{}}): Result<void, Error> => {{
    log('info', `goodbye {{closed.code}} from the {code} code`);
    return ok();
}};

constant handler = WebSocketHandler.create(onOpen = opened, onTextMessage = answer, onClose = goodbye);

constant prepare = (context: {{}}): Result<void, Error> => {{
    timers.set('{code}-reminder', Timestamp.now() + Duration.fromSeconds(3600), {{}}, remind);
    return ok();
}};

constant respond = (request: Request, response: Response, context: {{}}): Response =>
    response.upgrade(request, handler, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = {{}}, onStart = prepare);
"
    )
}

/// A WebSocket on `server`'s `path`, once `onOpen` has said `welcome`.
fn open(project: &Project, path: &str) -> Client {
    let mut client = Client::connect(&project.socket, path, "");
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
    let server = project.serve();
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
    let reloaded = info
        .iter()
        .find(|m| m.starts_with("reloaded: version 2 (code "))
        .unwrap_or_else(|| panic!("{log}"));
    let code = &reloaded["reloaded: version 2 (code ".len()..][..12];
    assert_eq!(
        *reloaded,
        format!(
            "reloaded: version 2 (code {code}) serves new requests, and requests already running finish on version 1; closing 2 connections of version 1 over 2s (code 1012); changed: the code"
        )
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
    let server = project.serve();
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
    let server = project.serve();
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
    let server = project.serve();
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
    let server = project.serve();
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

/// The bytes of a binary message are a value of the run it's given to,
/// counted against `[limits] memory` like any other: with 1MB, a message
/// of 300,000 bytes is measured and sent back, and one of 2,000,000 (well
/// under `websockets.message`) fails its run, logged naming the limit,
/// and closes 1011 (decisions: *WebSockets and pub/sub*, 1).
#[test]
fn a_binary_message_counts_against_the_runs_memory() {
    let project = Project::new(
        "\n[profiles.production.limits]\nmemory = '1MB'\nbody = '1MB'\n\n[profiles.production.websockets]\nmessage = '4MB'\nbuffer = '4MB'\n",
        &corpus_app(),
    );
    let server = project.serve();
    let mut client = server.connect("/measure", "");
    let fits = vec![0xff; 300_000];
    client.send(BINARY, &fits);
    assert_eq!(client.read(), "300000");
    assert_eq!(client.read_bytes(), fits);
    client.send(BINARY, &vec![0xff; 2_000_000]);
    assert_eq!(client.closed(), (1011, String::new()));
    let line = server.wait_for("GET /measure: ");
    assert!(
        line.contains("`onBinaryMessage` failed: stopped when its values took more than 1 MB, the memory limit for a run"),
        "{line}"
    );
}
