//! WebSockets in a real server, spoken to by a raw client written here
//! frame by frame (decisions: *WebSockets and pub/sub*, 1 to 5, 11 to
//! 15; `docs/language.md` §12, "WebSockets"): the corpus's app, served,
//! accepts a page's `upgrade`, keeps its state across messages, sends
//! text and JSON, closes with its code, checks the `Origin`, and closes
//! 1011 for a failure or a state over `websockets.state` and 1003 for a
//! message it has no function for; one connection's events wait for one
//! another while another connection's don't. The same app under a test's
//! client, with no server, is `corpus/features/websocket`.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The corpus's app, as it's served.
fn corpus_app() -> String {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/features/websocket/src/index.sk8");
    std::fs::read_to_string(path).unwrap()
}

/// A project in a new temporary directory, listening on a free port.
struct Project {
    dir: tempfile::TempDir,
    port: u16,
}

impl Project {
    /// `config` is the rest of `skate.toml` after the server's address:
    /// lines before any heading are the server's (`workers = 4`).
    fn new(config: &str, index: &str) -> Project {
        let project = Project {
            dir: tempfile::tempdir().unwrap(),
            port: free_port(),
        };
        std::fs::create_dir_all(project.file("src")).unwrap();
        std::fs::write(
            project.file("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\ntrustedOrigins = ['https://chat.example.com']\n\n[profiles.production.server]\naddress = '127.0.0.1:{}'\n{config}",
                skate_config::toolchain(),
                project.port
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
        let server = Server {
            child,
            log: Arc::clone(&log),
            port: self.port,
        };
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                log.lock().unwrap().push_str(&format!("{line}\n"));
            }
        });
        server.wait_for("listening on ");
        server
    }
}

/// A server in the foreground, its log read as it's written.
struct Server {
    child: Child,
    log: Arc<Mutex<String>>,
    port: u16,
}

impl Server {
    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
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
        let (stream, head) = ask(self.port, &handshake(path, extra));
        assert!(head.starts_with("HTTP/1.1 101"), "{head}\n{}", self.log());
        Client { stream, head }
    }

    /// The status a handshake on `path`, with `extra` headers, gets.
    fn status(&self, path: &str, extra: &str) -> u16 {
        let (_, head) = ask(self.port, &handshake(path, extra));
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

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// RFC 6455 §1.3's sample key, and the accept key it gives.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

const TEXT: u8 = 0x1;
const BINARY: u8 = 0x2;
const CLOSE: u8 = 0x8;

const MASK: [u8; 4] = [0x37, 0xfa, 0x21, 0x3d];

fn handshake(path: &str, extra: &str) -> String {
    format!(
        "GET {path} HTTP/1.1\r\nHost: app.example.com\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n{extra}\r\n"
    )
}

/// Sends `request` and reads the response's head.
fn ask(port: u16, request: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    (stream, String::from_utf8(head).unwrap())
}

/// A frame as the server sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Frame {
    opcode: u8,
    payload: Vec<u8>,
}

/// A client written frame by frame.
struct Client {
    stream: TcpStream,
    /// The 101's head.
    head: String,
}

impl Client {
    fn send(&mut self, opcode: u8, payload: &[u8]) {
        let mut out = vec![0x80 | opcode];
        match payload.len() {
            n if n < 126 => out.push(0x80 | n as u8),
            n => {
                out.push(0x80 | 126);
                out.extend((n as u16).to_be_bytes());
            }
        }
        out.extend(MASK);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ MASK[i % 4]));
        self.stream.write_all(&out).unwrap();
    }

    fn text(&mut self, text: &str) {
        self.send(TEXT, text.as_bytes());
    }

    fn close(&mut self, code: u16, reason: &str) {
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend(reason.as_bytes());
        self.send(CLOSE, &payload);
    }

    /// The next frame, waiting up to `wait`.
    fn frame_within(&mut self, wait: Duration) -> Option<Frame> {
        self.stream.set_read_timeout(Some(wait)).unwrap();
        let mut head = [0u8; 2];
        match self.stream.read(&mut head[..1]) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return None;
            }
            Err(error) => panic!("{error}"),
        }
        self.stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        self.stream.read_exact(&mut head[1..]).unwrap();
        let length = match head[1] & 0x7f {
            126 => {
                let mut n = [0; 2];
                self.stream.read_exact(&mut n).unwrap();
                u16::from_be_bytes(n) as usize
            }
            n => n as usize,
        };
        let mut payload = vec![0; length];
        self.stream.read_exact(&mut payload).unwrap();
        Some(Frame {
            opcode: head[0] & 0x0f,
            payload,
        })
    }

    fn frame(&mut self) -> Frame {
        self.frame_within(Duration::from_secs(5))
            .expect("a frame within five seconds")
    }

    /// The next message's text.
    fn read(&mut self) -> String {
        let frame = self.frame();
        assert_eq!(frame.opcode, TEXT, "{frame:?}");
        String::from_utf8(frame.payload).unwrap()
    }

    /// The close the server sent next, with no message before it.
    fn closed(&mut self) -> (u16, String) {
        let frame = self.frame();
        assert_eq!(frame.opcode, CLOSE, "{frame:?}");
        let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
        (
            code,
            String::from_utf8(frame.payload[2..].to_vec()).unwrap(),
        )
    }

    /// The 101's header, by its lower-case name.
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (n, v) = line.split_once(": ")?;
            n.eq_ignore_ascii_case(name).then_some(v)
        })
    }
}

/// The corpus's app, served with `websockets.state` at 1KB as the case
/// runs it.
fn corpus_server() -> (Project, Server) {
    let project = Project::new(
        "\n[profiles.production.websockets]\nstate = '1KB'\n",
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
/// site's own host in other capitals passes, another host is refused
/// 403 and logged, a trusted origin passes, and the same host with
/// `http://` against a trusted `https://` is refused (decisions:
/// *WebSockets and pub/sub*, 12).
#[test]
fn the_origin_is_checked_against_the_site_and_the_trusted_origins() {
    let (_project, server) = corpus_server();
    let statuses = [
        "",
        "Origin: https://APP.example.com\r\n",
        "Origin: https://evil.example\r\n",
        "Origin: https://chat.example.com\r\n",
        "Origin: http://chat.example.com\r\n",
    ]
    .map(|origin| server.status("/count", origin));
    assert_eq!(statuses, [101, 101, 403, 101, 403]);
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

/// A message of a kind the handler has no function for closes 1003:
/// text to a handler with only `onOpen`, and binary to any.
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
    let mut count = server.connect("/count", "");
    assert_eq!(count.read(), "ready");
    count.send(BINARY, b"\x00\x01");
    assert_eq!(count.closed(), (1003, String::new()));
}

/// Waits in its handler on `wait` messages: a run that holds its worker,
/// as a slow database call does.
const SLOW: &str =
    "import @skate.http [Application, Request, Response, WebSocket, WebSocketHandler];
import @skate.timestamp [Duration, Timestamp];

constant answer = (context: {}, socket: WebSocket, state: {}, text: string): Result<{}, Error> => {
    if (text == 'wait') {
        constant until = Timestamp.now() + Duration.fromMilliseconds(1500);
        while (Timestamp.now() < until) {}
    }
    try socket.sendText(text);
    return ok(state);
};

constant respond = (context: {}, request: Request, response: Response): Response =>
    response
        .upgrade(request, WebSocketHandler.create(onTextMessage = answer), context)
        .catch((error) => ok(response.answer(error)));

export constant app = Application.create(context = {}, onRequest = respond);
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
