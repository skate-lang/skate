//! `ConnectionGroups` in a real server, tested with a raw client
//! (decisions: *WebSockets and pub/sub*, 13 and 29;
//! `std/http/groups#connection-groups`):
//!
//! - a send in one run reaches connections whose events ran on other
//!   workers;
//! - sending runs no code per member, so a thousand members have the
//!   message while the only worker is still busy in the run that sent it;
//! - a member that doesn't read is closed 1013, and the others go on
//!   getting every message;
//! - each version of the program sends to its own groups;
//! - groups a request made are gone when it ends.
//!
//! The language side, under a test's client, is
//! `corpus/features/connection_groups`.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::{address, socket_in, wait_up_to};

/// The app the tests serve.
///
/// - `GET /socket` opens a connection, which joins the group `all` and
///   says `ready`.
/// - `POST /announce?text=t` sends `t` to `all` and answers with how many
///   are in it; with `hold`, it then holds its worker for three seconds.
/// - `POST /flood?n=7` sends `7` and 60KB of `x` to `all`.
/// - `GET /fresh` opens a connection whose context holds groups the
///   `GET`'s own run made, which went when it ended.
const APP: &str = "import @skate.http [Application, Request, Response, Routes];
import @skate.http.groups [ConnectionGroups];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.timestamp [Duration, Timestamp];

type Context = { groups: ConnectionGroups };

constant join = (socket: WebSocket, state: {}, context: Context): Result<{}, Error> => {
    context.groups.add(socket, 'all');
    try socket.sendText('ready');
    return ok(state);
};

constant open = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    response.upgrade(request, WebSocketHandler.create(onOpen = join), context);

constant fresh = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    response.upgrade(
        request,
        WebSocketHandler.create(onOpen = join),
        Context({ groups: ConnectionGroups.create() }),
    );

constant announce = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    context.groups.sendText('all', request.url.query.get('text') ?? '');
    constant counted = context.groups.count('all');
    if (request.url.query.get('hold') != null) {
        constant until = Timestamp.now() + Duration.fromSeconds(3);
        while (Timestamp.now() < until) {}
    }
    return ok(response.setText(`{counted}`));
};

constant flood = (request: Request, response: Response, context: Context): Result<Response, Error> => {
    constant n = request.url.query.get('n') ?? '';
    context.groups.sendText('all', `{n} {''.padEnd(61440, 'x')}`);
    return ok(response.setText(`{context.groups.count('all')}`));
};

constant pages = Routes.create(Context)
    .add('GET', '/socket', open)
    .add('GET', '/fresh', fresh)
    .add('POST', '/announce', announce)
    .add('POST', '/flood', flood)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    onRequest = respond,
    context = Context({ groups: ConnectionGroups.create() }),
);
";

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
        std::fs::write(project.file("src/index.sk8"), APP).unwrap();
        project
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `skate serve` in the foreground, once it's listening.
    fn serve(&self) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(self.dir.path())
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
            socket: self.socket.clone(),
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
    socket: PathBuf,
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

    /// Opens a WebSocket on `/socket` and waits for its `ready`: it's in
    /// the group then.
    fn join(&self) -> Client {
        let mut client = self.connect("/socket");
        assert_eq!(client.read(), "ready");
        client
    }

    /// Opens a WebSocket on `path`.
    fn connect(&self, path: &str) -> Client {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: app.example.com\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let head = read_head(&mut stream);
        assert!(head.starts_with("HTTP/1.1 101"), "{head}\n{}", self.log());
        Client { stream }
    }

    fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args([&format!("-{name}"), &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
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

fn read_head(stream: &mut UnixStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    String::from_utf8(head).unwrap()
}

/// How long to wait for what a server does.
const WAIT: Duration = Duration::from_secs(30);

const TEXT: u8 = 0x1;
const CLOSE: u8 = 0x8;

/// A client that only reads.
struct Client {
    stream: UnixStream,
}

impl Client {
    /// The next frame: its opcode and payload.
    fn frame(&mut self) -> (u8, Vec<u8>) {
        let mut head = [0u8; 2];
        self.stream.read_exact(&mut head).unwrap();
        let length = match head[1] & 0x7f {
            126 => {
                let mut n = [0; 2];
                self.stream.read_exact(&mut n).unwrap();
                u16::from_be_bytes(n) as usize
            }
            127 => {
                let mut n = [0; 8];
                self.stream.read_exact(&mut n).unwrap();
                u64::from_be_bytes(n) as usize
            }
            n => n as usize,
        };
        let mut payload = vec![0; length];
        self.stream.read_exact(&mut payload).unwrap();
        (head[0] & 0x0f, payload)
    }

    /// The code of the close that comes next.
    fn closed(&mut self) -> u16 {
        let (opcode, payload) = self.frame();
        assert_eq!(opcode, CLOSE, "{:?}", String::from_utf8_lossy(&payload));
        u16::from_be_bytes([payload[0], payload[1]])
    }

    /// The next message's text.
    fn read(&mut self) -> String {
        let (opcode, payload) = self.frame();
        assert_eq!(opcode, TEXT, "{:?}", String::from_utf8_lossy(&payload));
        String::from_utf8(payload).unwrap()
    }
}

/// Raises this process's limit on open files to at least `need`, as
/// far as the hard limit allows: a thousand clients are a thousand
/// sockets, past the 256 macOS gives a process by default.
fn open_files(need: u64) {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let limit = getrlimit(Resource::Nofile);
    if limit.current.is_some_and(|current| current < need) {
        let maximum = limit.maximum.map_or(need, |maximum| maximum.min(need));
        setrlimit(
            Resource::Nofile,
            Rlimit {
                current: Some(maximum),
                maximum: limit.maximum,
            },
        )
        .unwrap();
    }
}

/// Eight connections, opened through eight workers, and one `POST`: the
/// run that sends, on one worker, reaches every connection, whichever
/// worker ran its `onOpen` (decisions: *WebSockets and pub/sub*, 29).
#[test]
fn a_send_in_one_run_reaches_connections_whose_events_ran_on_other_workers() {
    let project = Project::new("workers = 8\n");
    let server = project.serve();
    let mut clients: Vec<Client> = (0..8).map(|_| server.join()).collect();
    let (status, body) = answer(server.post("/announce?text=hello"));
    assert_eq!((status.as_str(), body.as_str()), ("HTTP/1.1 200 OK", "8"));
    for client in &mut clients {
        assert_eq!(client.read(), "hello");
    }
}

/// A thousand members, and one worker. The run that sends to them holds
/// that worker for three seconds after sending, so a run per member
/// would have to wait for it: every member has the message while the
/// `POST` that sent it is still unanswered (decisions: *WebSockets and
/// pub/sub*, 1 and 29).
#[test]
fn a_thousand_members_have_the_message_while_the_only_worker_is_still_busy() {
    open_files(4096);
    let project = Project::new("workers = 1\n\n[profiles.production.websockets]\nmaximum = 1100\n");
    let server = project.serve();
    let mut clients: Vec<Client> = (0..1000).map(|_| server.join()).collect();
    let sent = Instant::now();
    let mut post = server.post("/announce?text=news&hold");
    for client in &mut clients {
        assert_eq!(client.read(), "news");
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
    assert!(read < Duration::from_secs(3), "{read:?}");
    post.set_nonblocking(false).unwrap();
    let (status, body) = answer(post);
    assert_eq!(
        (status.as_str(), body.as_str()),
        ("HTTP/1.1 200 OK", "1000")
    );
}

/// One member reads everything sent to the group and the other reads
/// nothing. Once the silent one is more than `websockets.buffer` behind
/// (what its socket's buffers hold, and 64KB more), it's closed 1013 and
/// leaves the group; the reader got every message, and goes on getting
/// them (decisions: *WebSockets and pub/sub*, 13 and 29).
#[test]
fn a_member_that_doesnt_read_is_closed_1013_and_the_other_gets_every_message() {
    let project = Project::new("\n[profiles.production.websockets]\nbuffer = '64KB'\n");
    let server = project.serve();
    let mut reader = server.join();
    let mut silent = server.join();
    let mut sent = 0;
    while !server.log().contains("closed 1013") {
        assert!(
            sent < 2000,
            "the silent member wasn't closed:\n{}",
            server.log()
        );
        let (_, members) = answer(server.post(&format!("/flood?n={sent}")));
        assert!(members == "2" || members == "1", "{members}");
        let message = reader.read();
        assert_eq!(message.len(), format!("{sent} ").len() + 61440);
        assert!(message.starts_with(&format!("{sent} ")), "{sent}");
        sent += 1;
    }
    server.wait_for("GET /socket closed 1013");
    // The reader is still in the group, alone.
    let (_, members) = answer(server.post("/announce?text=after"));
    assert_eq!(members, "1");
    assert_eq!(reader.read(), "after");
    // What the silent one gets, after the floods its socket held, is the
    // close.
    loop {
        let (opcode, payload) = silent.frame();
        if opcode == CLOSE {
            assert_eq!(u16::from_be_bytes([payload[0], payload[1]]), 1013);
            break;
        }
        assert_eq!(opcode, TEXT);
    }
}

/// Each version of the program has its own groups: after a reload, the
/// new version's send reaches the connection it accepted and not one the
/// old version accepted that's still open, though both joined `all`
/// (decisions: *WebSockets and pub/sub*, 18 and 29). The reload closes
/// the old version's two 1012, five seconds apart: the first at once,
/// and the second, the one watched, only later.
#[test]
fn each_version_sends_to_its_own_groups() {
    let project = Project::new("workers = 2\n");
    let server = project.serve();
    let mut first = server.join();
    let mut old = server.join();
    server.signal("HUP");
    server.wait_for("reloaded: version 2 ");
    let (opcode, payload) = first.frame();
    assert_eq!(
        (opcode, u16::from_be_bytes([payload[0], payload[1]])),
        (CLOSE, 1012)
    );
    let mut new = server.join();
    let (_, members) = answer(server.post("/announce?text=two"));
    assert_eq!(members, "1");
    assert_eq!(new.read(), "two");
    wait_up_to(&old.stream, Duration::from_millis(500));
    let mut byte = [0];
    let nothing = old.stream.read(&mut byte);
    assert!(
        matches!(&nothing, Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)),
        "the old version's connection got {nothing:?}"
    );
}

/// Groups made by a run are gone when it ends, as a `Shared` value made
/// there is: a connection given them panics using them, which closes it
/// 1011, and the log says to make them at the top level.
#[test]
fn groups_a_request_made_are_gone_when_it_ends() {
    let project = Project::new("");
    let server = project.serve();
    let mut client = server.connect("/fresh");
    assert_eq!(client.closed(), 1011);
    server.wait_for(
        "GET /fresh: the WebSocket's `onOpen` failed: these `ConnectionGroups` were made by a run that has ended, or by a version of the program that a reload replaced: make them at the top level and pass them in the context, where every run reaches the same ones",
    );
}
