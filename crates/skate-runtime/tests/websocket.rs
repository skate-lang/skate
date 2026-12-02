//! WebSockets held by the runtime, with no Skate surface yet: a test-only
//! handler accepts a connection on `/ws` and echoes each message, and a
//! raw client written here speaks the protocol frame by frame, so each
//! case can send what a browser never would (decisions: *WebSockets and
//! pub/sub*; the stage corpora arrive with the Skate API, which reaches
//! these through `Handler::event`).

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use skate_config::{Address, QueueSettings, ServerSettings, WebSocketSettings, Workers};
use skate_runtime::{
    Bound, Clock, Current, Event, EventKind, EventReply, Handler, ManualClock, Outcome, Outgoing,
    Reply, Request, Response, Settings, serve,
};

/// Accepts a WebSocket on `/ws` and echoes each message, prefixed with
/// its own name when it has one (`twice` is echoed twice); answers
/// anything else with 200. Each connection keeps a count of the messages
/// it has echoed, and every event is written down with the count it was
/// given, after the name of the handler that ran it.
struct Echo {
    name: &'static str,
    events: Arc<Mutex<Vec<String>>>,
    version: u64,
    /// Whether it logs every request, and so each connection's ends.
    logs: bool,
}

impl Echo {
    /// Version `version`, named `name`, writing to `running`'s events.
    fn on(running: &Running, name: &'static str, version: u64, logs: bool) -> Box<Echo> {
        Box::new(Echo {
            name,
            events: Arc::clone(&running.events),
            version,
            logs,
        })
    }
}

impl Handler for Echo {
    fn handle(&self, request: Request, mut reply: Reply) {
        if request.target == "/ws" {
            reply.send(Response::hold(Arc::new(0u32)));
        } else {
            reply.send(Response::text(200, "plain"));
        }
    }

    fn event(&self, event: Event, mut reply: EventReply) {
        let count = *event.held.downcast_ref::<u32>().expect("a count");
        let line = match &event.kind {
            EventKind::Opened => format!("opened #{count}"),
            EventKind::Text(text) => format!("text {text:?} #{count}"),
            EventKind::Binary(data) => format!("binary {data:?} #{count}"),
            EventKind::Closed { code, reason } => format!("closed {code} {reason:?} #{count}"),
        };
        self.events
            .lock()
            .unwrap()
            .push(format!("{}{line}", self.name));
        let outgoing = match event.kind {
            // Fails: the reply is dropped unsent.
            EventKind::Text(text) if text == "fail" => return,
            EventKind::Text(text) if text == "sleep" => {
                std::thread::sleep(Duration::from_millis(1500));
                Some(Outgoing::Text(text.into()))
            }
            EventKind::Text(text) if text == "close" => {
                event.outbound.close(4000, "asked");
                None
            }
            EventKind::Text(text) if text == "twice" => {
                let _ = event.outbound.send(Outgoing::Text(text.clone().into()));
                Some(Outgoing::Text(text.into()))
            }
            EventKind::Text(text) => Some(Outgoing::Text(format!("{}{text}", self.name).into())),
            EventKind::Binary(data) => Some(Outgoing::Binary(data.into())),
            _ => None,
        };
        let echoed = match outgoing {
            Some(outgoing) => u32::from(event.outbound.send(outgoing).is_ok()),
            None => 0,
        };
        reply.send(Outcome::Continue(Arc::new(count + echoed)));
    }

    fn version(&self) -> u64 {
        self.version
    }

    fn logs_requests(&self) -> bool {
        self.logs
    }
}

/// The log, kept for the test to read.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        std::io::stderr().write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Kept {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

struct Running {
    address: SocketAddr,
    current: Arc<Current>,
    events: Arc<Mutex<Vec<String>>>,
    log: Kept,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    /// Shuts the server down as SIGTERM does, and waits for it to stop.
    /// Returns how long that took.
    fn stop(mut self) -> Duration {
        let started = Instant::now();
        let _ = self.stop.take().unwrap().send(());
        self.thread.take().unwrap().join().unwrap();
        started.elapsed()
    }

    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }

    /// Waits up to five seconds for `count` events.
    fn wait_for_events(&self, count: usize) -> Vec<String> {
        eventually("the events", || self.events().len() >= count);
        self.events()
    }
}

/// The settings each case starts from: the defaults, but for a smaller
/// message limit.
fn websockets() -> WebSocketSettings {
    WebSocketSettings {
        message: 1024,
        ..skate_config::Config::default().profiles[0].websockets
    }
}

fn server(websockets: WebSocketSettings, clock: Clock, shutdown_timeout: Duration) -> Running {
    let server = ServerSettings {
        address: Address::Tcp("127.0.0.1:0".into()),
        workers: Workers::Fixed(2),
        queue: QueueSettings {
            capacity: 16,
            wait: Duration::from_secs(5),
        },
        connections: skate_config::ConnectionSettings {
            maximum: 1024,
            stall: Duration::from_secs(30),
        },
        shutdown_timeout,
    };
    server_with(server, websockets, clock)
}

fn server_with(server: ServerSettings, websockets: WebSocketSettings, clock: Clock) -> Running {
    let log = Kept::default();
    let settings = Settings {
        server,
        time: Duration::from_secs(5),
        body: 1024,
        bodies: 1 << 20,
        minimum_upload_per_second: 8 << 10,
        websockets,
        event_streams: skate_config::Config::default().profiles[0].event_streams,
        clock,
        log: Arc::new(skate_log::Log::to(
            Box::new(log.clone()),
            skate_log::Level::Info,
        )),
    };
    let events = Arc::new(Mutex::new(Vec::new()));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (ready, bound) = mpsc::channel();
    let current = Current::new(Box::new(Echo {
        name: "",
        events: Arc::clone(&events),
        version: 1,
        logs: false,
    }));
    let serving = Arc::clone(&current);
    let thread = std::thread::spawn(move || {
        serve(
            settings,
            serving,
            move || async move {
                let _ = stopped.await;
            },
            |bound| ready.send(bound.clone()).unwrap(),
        )
        .unwrap();
    });
    let Bound::Tcp(address) = bound.recv_timeout(Duration::from_secs(5)).unwrap() else {
        unreachable!()
    };
    Running {
        address,
        current,
        events,
        log,
        stop: Some(stop),
        thread: Some(thread),
    }
}

/// A server on the system's clock, which a case's clients still open
/// when it stops don't keep for long.
fn plain(websockets: WebSocketSettings) -> Running {
    server(websockets, Clock::System, Duration::from_secs(1))
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timed out waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// RFC 6455 §1.3's sample key, and the accept key it gives.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

const TEXT: u8 = 0x1;
const BINARY: u8 = 0x2;
const CONTINUATION: u8 = 0x0;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;

/// A frame as the server sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

impl Frame {
    /// A close frame's code and reason.
    fn close(&self) -> (u16, String) {
        assert_eq!(self.opcode, CLOSE, "{self:?}");
        let code = u16::from_be_bytes([self.payload[0], self.payload[1]]);
        (code, String::from_utf8(self.payload[2..].to_vec()).unwrap())
    }
}

/// A client written frame by frame.
struct Client {
    stream: TcpStream,
}

/// The bytes of a frame: masked, as a client must, unless `mask` is
/// `None`.
fn frame(fin: bool, opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = vec![if fin { 0x80 } else { 0 } | opcode];
    let masked = if mask.is_some() { 0x80 } else { 0 };
    match payload.len() {
        n if n < 126 => out.push(masked | n as u8),
        n if n <= 0xFFFF => {
            out.push(masked | 126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(masked | 127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    match mask {
        Some(key) => {
            out.extend(key);
            out.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
        }
        None => out.extend(payload),
    }
    out
}

const MASK: Option<[u8; 4]> = Some([0x37, 0xfa, 0x21, 0x3d]);

/// Sends `request` and reads the response's head.
fn ask(address: SocketAddr, request: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(address).unwrap();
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

fn handshake(path: &str, extra: &str) -> String {
    format!(
        "GET {path} HTTP/1.1\r\nHost: test\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n{extra}\r\n"
    )
}

/// A response head's header, by its lower-case name.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (n, v) = line.split_once(": ")?;
        n.eq_ignore_ascii_case(name).then_some(v)
    })
}

impl Client {
    fn connect(running: &Running) -> Client {
        let (stream, head) = ask(running.address, &handshake("/ws", ""));
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        Client { stream }
    }

    fn send(&mut self, fin: bool, opcode: u8, payload: &[u8]) {
        self.raw(&frame(fin, opcode, payload, MASK));
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
    }

    fn text(&mut self, text: &str) {
        self.send(true, TEXT, text.as_bytes());
    }

    fn close(&mut self, code: u16, reason: &str) {
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend(reason.as_bytes());
        self.send(true, CLOSE, &payload);
    }

    /// The next frame, waiting up to five seconds.
    fn frame(&mut self) -> Frame {
        self.next_within(Duration::from_secs(5))
            .expect("a frame within five seconds")
    }

    /// The next frame, if one starts arriving within `wait`; `None` when
    /// none does, or the server has closed the connection.
    fn next_within(&mut self, wait: Duration) -> Option<Frame> {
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
            127 => {
                let mut n = [0; 8];
                self.stream.read_exact(&mut n).unwrap();
                u64::from_be_bytes(n) as usize
            }
            n => n as usize,
        };
        assert_eq!(head[1] & 0x80, 0, "a server's frames are unmasked");
        let mut payload = vec![0; length];
        self.stream.read_exact(&mut payload).unwrap();
        Some(Frame {
            fin: head[0] & 0x80 != 0,
            opcode: head[0] & 0x0f,
            payload,
        })
    }

    /// Whether nothing arrives within `wait`, the connection still open.
    fn quiet_for(&mut self, wait: Duration) -> bool {
        self.stream.set_read_timeout(Some(wait)).unwrap();
        let mut byte = [0];
        matches!(
            self.stream.read(&mut byte),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
        )
    }

    /// Whether the server has closed the connection, within five
    /// seconds, with nothing more sent.
    fn closed(&mut self) -> bool {
        self.stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut byte = [0];
        matches!(self.stream.read(&mut byte), Ok(0))
            || matches!(self.stream.read(&mut byte), Err(error) if error.kind() == ErrorKind::ConnectionReset)
    }

    /// Reads frames until a close, returning its code and reason.
    fn close_frame(&mut self) -> (u16, String) {
        loop {
            let frame = self.frame();
            if frame.opcode == CLOSE {
                return frame.close();
            }
        }
    }
}

fn text_frame(text: &str) -> Frame {
    Frame {
        fin: true,
        opcode: TEXT,
        payload: text.as_bytes().to_vec(),
    }
}

/// The handshake (RFC 6455 §4.2.2): 101, with the accept key for the
/// RFC's sample key, and no extension, even when the client offers
/// `permessage-deflate` (decisions: *WebSockets and pub/sub*, 16, 17).
/// Then a message goes there and back, and the handler heard it open.
#[test]
fn a_handshake_is_answered_101_with_the_accept_key_and_no_compression() {
    let running = plain(websockets());
    let (stream, head) = ask(
        running.address,
        &handshake(
            "/ws",
            "Sec-WebSocket-Extensions: permessage-deflate; client_max_window_bits\r\n",
        ),
    );
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    assert_eq!(header(&head, "sec-websocket-accept"), Some(ACCEPT));
    assert_eq!(header(&head, "upgrade"), Some("websocket"));
    assert_eq!(header(&head, "connection"), Some("Upgrade"));
    assert_eq!(header(&head, "sec-websocket-extensions"), None, "{head}");
    let mut client = Client { stream };
    client.text("hello");
    assert_eq!(client.frame(), text_frame("hello"));
    assert_eq!(
        running.wait_for_events(2),
        ["opened #0", "text \"hello\" #0"]
    );
    running.stop();
}

/// A request a handler means to hold that isn't a handshake the server
/// can accept is answered 426, saying what it should have been, and
/// held by no one: a missing key, version 12, a key that isn't 16
/// bytes, and a `POST`.
#[test]
fn a_request_that_isnt_a_handshake_is_answered_426() {
    let running = plain(websockets());
    let key = format!("Sec-WebSocket-Key: {KEY}\r\n");
    let cases = [
        handshake("/ws", "").replace(&key, ""),
        handshake("/ws", "").replace("Version: 13", "Version: 12"),
        handshake("/ws", "").replace(KEY, "AAAAAAAAAAAAAAAAAAAA"),
        handshake("/ws", "Content-Length: 0\r\n").replace("GET", "POST"),
    ];
    for request in cases {
        let (_, head) = ask(running.address, &request);
        assert!(head.starts_with("HTTP/1.1 426"), "{request}\n{head}");
        assert_eq!(header(&head, "upgrade"), Some("websocket"), "{head}");
        assert_eq!(header(&head, "sec-websocket-version"), Some("13"), "{head}");
    }
    assert_eq!(running.events(), Vec::<String>::new());
    let log = running.log.text();
    assert!(
        log.contains("GET /ws 426 ")
            && log.contains(
                "not a WebSocket handshake: its `Sec-WebSocket-Key` isn't 16 bytes in base64"
            ),
        "{log}"
    );
    running.stop();
}

/// A message in three fragments, with a ping between the second and the
/// third, reaches the handler whole and once, and the pong comes back
/// before the echo (RFC 6455 §5.4: control frames may come between
/// fragments).
#[test]
fn a_fragmented_message_with_a_ping_inside_arrives_whole_after_the_pong() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    client.send(false, TEXT, b"one ");
    client.send(false, CONTINUATION, b"two ");
    client.send(true, PING, b"are you there");
    client.send(true, CONTINUATION, b"three");
    assert_eq!(
        client.frame(),
        Frame {
            fin: true,
            opcode: PONG,
            payload: b"are you there".to_vec()
        }
    );
    assert_eq!(client.frame(), text_frame("one two three"));
    client.close(1000, "");
    assert_eq!(client.close_frame().0, 1000);
    assert_eq!(
        running.wait_for_events(3),
        [
            "opened #0",
            "text \"one two three\" #0",
            "closed 1000 \"\" #1"
        ]
    );
    running.stop();
}

/// A frame from a client that isn't masked is a protocol error (RFC
/// 6455 §5.1): closed 1002.
#[test]
fn an_unmasked_frame_is_closed_1002() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    client.raw(&frame(true, TEXT, b"hello", None));
    assert_eq!(client.close_frame().0, 1002);
    assert!(client.closed());
    let log = running.log.text();
    assert!(
        log.contains("GET /ws closed 1002 after ")
            && log.contains("the client broke the WebSocket protocol"),
        "{log}"
    );
    running.stop();
}

/// A control frame's payload is at most 125 bytes (RFC 6455 §5.5): a
/// ping of 126 is closed 1002, and one of 125 is answered.
#[test]
fn a_control_frame_over_125_bytes_is_closed_1002() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    client.send(true, PING, &[b'p'; 125]);
    assert_eq!(client.frame().payload, vec![b'p'; 125]);
    client.send(true, PING, &[b'p'; 126]);
    assert_eq!(client.close_frame().0, 1002);
    running.stop();
}

/// Text ending in half a UTF-8 sequence is closed 1007, while the same
/// bytes as a binary message are echoed (decisions: *WebSockets and
/// pub/sub*, 11).
#[test]
fn text_that_isnt_utf8_is_closed_1007_and_the_same_bytes_as_binary_are_not() {
    let running = plain(websockets());
    // "é" is c3 a9: the text ends after its first byte.
    let half = [b'c', b'a', b'f', 0xc3];
    let mut client = Client::connect(&running);
    client.send(true, BINARY, &half);
    assert_eq!(
        client.frame(),
        Frame {
            fin: true,
            opcode: BINARY,
            payload: half.to_vec()
        }
    );
    client.send(true, TEXT, &half);
    assert_eq!(client.close_frame().0, 1007);
    assert!(running.log.text().contains("closed 1007 after "));
    running.stop();
}

/// `websockets.message` at its boundary (decisions: *WebSockets and
/// pub/sub*, 14): a message of exactly the limit is echoed, and one
/// byte more is closed 1009.
#[test]
fn a_message_of_exactly_the_limit_passes_and_one_byte_more_is_closed_1009() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    let exactly = "x".repeat(1024);
    client.text(&exactly);
    assert_eq!(client.frame(), text_frame(&exactly));
    client.text(&"x".repeat(1025));
    assert_eq!(client.close_frame().0, 1009);
    let log = running.log.text();
    assert!(
        log.contains("GET /ws closed 1009 after ")
            && log.contains("a message was over websockets.message (1KB)"),
        "{log}"
    );
    running.stop();
}

/// An oversize message is never held whole: sent as fragments, the
/// close arrives once the fragment that passes the limit does, before
/// the last one is sent.
#[test]
fn an_oversize_message_is_closed_as_its_fragments_arrive() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    client.send(false, TEXT, &[b'x'; 600]);
    assert!(client.quiet_for(Duration::from_millis(100)));
    client.send(false, CONTINUATION, &[b'x'; 600]);
    assert_eq!(client.frame().close().0, 1009);
    // Only now would the last fragment have gone.
    let _ = client
        .stream
        .write_all(&frame(true, CONTINUATION, b"end", MASK));
    drop(client);
    assert_eq!(
        running.wait_for_events(2),
        ["opened #0", "closed 1009 \"message too big\" #0"]
    );
    running.stop();
}

/// `websockets.maximum` at its boundary: that many open at once, one
/// more handshake answered 503 with `retry-after` and logged at
/// `error`, and once one has closed, there's room again.
#[test]
fn one_handshake_past_the_maximum_is_answered_503() {
    let running = plain(WebSocketSettings {
        maximum: 2,
        ..websockets()
    });
    let mut first = Client::connect(&running);
    let mut second = Client::connect(&running);
    let (_, head) = ask(running.address, &handshake("/ws", ""));
    assert!(head.starts_with("HTTP/1.1 503"), "{head}");
    assert_eq!(header(&head, "retry-after"), Some("1"));
    let log = running.log.text();
    assert!(
        log.contains("error")
            && log.contains("GET /ws 503 ")
            && log.contains("websockets.maximum (2) connections are open"),
        "{log}"
    );
    first.close(1000, "");
    assert_eq!(first.close_frame().0, 1000);
    assert!(first.closed());
    eventually("the place given up", || {
        ask(running.address, &handshake("/ws", ""))
            .1
            .starts_with("HTTP/1.1 101")
    });
    second.text("still here");
    assert_eq!(second.frame(), text_frame("still here"));
    running.stop();
}

/// The client's close is echoed with its code and reason, and the
/// handler hears it; a reason of 123 bytes, the most a close may carry,
/// passes whole (decisions: *WebSockets and pub/sub*, 15).
#[test]
fn the_clients_close_is_echoed_and_a_reason_of_123_bytes_passes() {
    let running = plain(websockets());
    let reason = "r".repeat(123);
    let mut client = Client::connect(&running);
    client.close(1000, &reason);
    assert_eq!(client.close_frame(), (1000, reason.clone()));
    assert!(client.closed());
    assert_eq!(
        running.wait_for_events(2),
        [
            "opened #0".to_string(),
            format!("closed 1000 {reason:?} #0")
        ]
    );
    running.stop();
}

/// An event that fails closes the connection with 1011, and the
/// connection's `Closed` event gets what the last event that succeeded
/// left: a count of 1, not the 0 it started with.
#[test]
fn a_failed_event_closes_1011_and_closed_gets_the_last_good_value() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    client.text("one");
    assert_eq!(client.frame(), text_frame("one"));
    client.text("fail");
    assert_eq!(client.close_frame().0, 1011);
    client.close(1011, "");
    assert_eq!(
        running.wait_for_events(4),
        [
            "opened #0",
            "text \"one\" #0",
            "text \"fail\" #1",
            "closed 1011 \"\" #1"
        ]
    );
    assert!(running.log.text().contains("GET /ws closed 1011 after "));
    running.stop();
}

/// A connection's events run on the handler that accepted it, whatever
/// has replaced it since; a new connection gets the new one
/// (decisions: *WebSockets and pub/sub*, 18).
#[test]
fn a_connections_events_run_on_the_handler_that_accepted_it() {
    let running = plain(websockets());
    let mut old = Client::connect(&running);
    running
        .current
        .replace(Echo::on(&running, "new: ", 2, false));
    old.text("hi");
    assert_eq!(old.frame(), text_frame("hi"));
    let mut new = Client::connect(&running);
    new.text("hi");
    assert_eq!(new.frame(), text_frame("new: hi"));
    running.stop();
}

/// Ping and pong under a clock the test moves (decisions: *WebSockets
/// and pub/sub*, 14): a ping after `ping` of silence and not a moment
/// before; the connection closed after twice `ping` with no answer.
#[test]
fn a_silent_client_is_pinged_and_then_closed() {
    let clock = ManualClock::new();
    let running = server(
        websockets(),
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(5),
    );
    let ping = Duration::from_secs(30);
    let tick = Duration::from_millis(1);
    let mut client = Client::connect(&running);
    assert!(clock.wait_for_timer(ping));
    clock.advance(ping - tick);
    assert!(client.quiet_for(Duration::from_millis(150)));
    clock.advance(tick);
    assert_eq!(client.frame().opcode, PING);
    assert!(clock.wait_for_timer(ping * 2));
    clock.advance(ping - tick);
    assert!(client.quiet_for(Duration::from_millis(150)));
    clock.advance(tick);
    assert!(client.closed());
    assert_eq!(
        running.wait_for_events(2),
        ["opened #0", "closed 1006 \"\" #0"]
    );
    running.stop();
}

/// A pong resets the silence: pinged at 30s and answered at 40s, the
/// connection isn't closed at 60s, and is pinged again at 70s instead.
#[test]
fn a_pong_resets_the_silence() {
    let clock = ManualClock::new();
    let running = server(
        websockets(),
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(5),
    );
    let ping = Duration::from_secs(30);
    let tick = Duration::from_millis(1);
    let mut client = Client::connect(&running);
    assert!(clock.wait_for_timer(ping));
    clock.advance(ping);
    assert_eq!(client.frame().opcode, PING);
    clock.advance(Duration::from_secs(10));
    client.send(true, PONG, b"");
    // Heard at 40s: the next ping is due at 70s.
    assert!(clock.wait_for_timer(Duration::from_secs(70)));
    clock.advance(Duration::from_secs(20));
    assert!(client.quiet_for(Duration::from_millis(150)));
    clock.advance(Duration::from_secs(10) - tick);
    assert!(client.quiet_for(Duration::from_millis(150)));
    clock.advance(tick);
    assert_eq!(client.frame().opcode, PING);
    running.stop();
}

/// A close the server sends waits five seconds for the client's, and
/// not a moment longer: then the connection is dropped (decisions:
/// *WebSockets and pub/sub*, 15).
#[test]
fn a_server_close_gives_the_client_five_seconds() {
    let clock = ManualClock::new();
    let running = server(
        websockets(),
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(5),
    );
    let tick = Duration::from_millis(1);
    let mut client = Client::connect(&running);
    client.text("close");
    assert_eq!(client.close_frame(), (4000, "asked".into()));
    let wait = Duration::from_secs(5);
    assert!(clock.wait_for_timer(wait));
    clock.advance(wait - tick);
    assert!(client.quiet_for(Duration::from_millis(150)));
    clock.advance(tick);
    assert!(client.closed());
    assert_eq!(
        running.wait_for_events(3),
        ["opened #0", "text \"close\" #0", "closed 4000 \"asked\" #0"]
    );
    running.stop();
}

/// A client that never reads is closed 1013 once more than
/// `websockets.buffer` waits for it, with a warning naming the setting,
/// and a second client on the same server is unaffected (decisions:
/// *WebSockets and pub/sub*, 13).
#[test]
fn a_client_that_never_reads_is_closed_1013_and_another_is_unaffected() {
    let running = plain(WebSocketSettings {
        message: 64 << 10,
        buffer: 64 << 10,
        ..websockets()
    });
    // A small receive window, so the server's writes back up soon.
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    socket.connect(&running.address.into()).unwrap();
    let mut stream: TcpStream = socket.into();
    stream.write_all(handshake("/ws", "").as_bytes()).unwrap();
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let mut slow = Client { stream };
    let mut writer = slow.stream.try_clone().unwrap();
    let message = frame(true, TEXT, &[b'x'; 16 << 10], MASK);
    let log = running.log.clone();
    let sending = std::thread::spawn(move || {
        let started = Instant::now();
        while !log.text().contains("closed 1013") && started.elapsed() < Duration::from_secs(10) {
            if writer.write_all(&message).is_err() {
                break;
            }
        }
    });
    eventually("the close", || running.log.text().contains("closed 1013"));
    let mut other = Client::connect(&running);
    other.text("unaffected");
    assert_eq!(other.frame(), text_frame("unaffected"));
    sending.join().unwrap();
    assert_eq!(slow.close_frame().0, 1013);
    let log = running.log.text();
    assert!(
        log.contains("GET /ws closed 1013 after ")
            && log.contains("the client fell more than websockets.buffer (64KB) behind"),
        "{log}"
    );
    other.text("still");
    assert_eq!(other.frame(), text_frame("still"));
    running.stop();
}

/// Shutdown (SIGTERM) sends every connection 1001 and waits for the
/// clients' replies, then stops well inside `shutdown_timeout`, each
/// connection's `Closed` event having run (decisions: *WebSockets and
/// pub/sub*, 18). Before the server kept its own table, an upgraded
/// connection was forgotten and never told.
#[test]
fn shutdown_closes_every_connection_1001() {
    let running = server(websockets(), Clock::System, Duration::from_secs(10));
    let mut clients = [Client::connect(&running), Client::connect(&running)];
    running.wait_for_events(2);
    let events = Arc::clone(&running.events);
    let stopping = std::thread::spawn(move || running.stop());
    for client in &mut clients {
        assert_eq!(client.close_frame().0, 1001);
        client.close(1001, "");
        assert!(client.closed());
    }
    let took = stopping.join().unwrap();
    assert!(took < Duration::from_secs(5), "{took:?}");
    let closed: Vec<String> = events
        .lock()
        .unwrap()
        .iter()
        .filter(|event| event.starts_with("closed"))
        .cloned()
        .collect();
    assert_eq!(closed, ["closed 1001 \"\" #0", "closed 1001 \"\" #0"]);
}

/// A client that never answers the 1001 doesn't hold the server past
/// `shutdown_timeout`, and the warning counts it.
#[test]
fn shutdown_stops_within_its_timeout_with_a_client_that_never_answers() {
    let running = server(websockets(), Clock::System, Duration::from_secs(1));
    let mut client = Client::connect(&running);
    running.wait_for_events(1);
    let log = running.log.clone();
    let stopping = std::thread::spawn(move || running.stop());
    assert_eq!(client.close_frame().0, 1001);
    let took = stopping.join().unwrap();
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert!(
        log.text()
            .contains("closing 1 connection still open after shutdown_timeout"),
        "{}",
        log.text()
    );
}

/// An event with no room in the queue waits for `server.queue.wait`,
/// reading nothing meanwhile, and then the connection is closed 1013,
/// logged at `error` naming the queue (decisions: *WebSockets and
/// pub/sub*, 13). One worker busy, one event waiting in a queue of one:
/// a third connection's message finds no room.
#[test]
fn an_event_with_no_room_in_the_queue_is_closed_1013() {
    let running = server_with(
        ServerSettings {
            address: Address::Tcp("127.0.0.1:0".into()),
            workers: Workers::Fixed(1),
            queue: QueueSettings {
                capacity: 1,
                wait: Duration::from_millis(200),
            },
            connections: skate_config::ConnectionSettings {
                maximum: 1024,
                stall: Duration::from_secs(30),
            },
            shutdown_timeout: Duration::from_secs(1),
        },
        websockets(),
        Clock::System,
    );
    let mut busy = Client::connect(&running);
    let mut waiting = Client::connect(&running);
    let mut refused = Client::connect(&running);
    running.wait_for_events(3);
    busy.text("sleep");
    eventually("the worker busy", || {
        running
            .events()
            .iter()
            .any(|event| event.starts_with("text \"sleep\""))
    });
    waiting.text("queued");
    std::thread::sleep(Duration::from_millis(50));
    refused.text("no room");
    assert_eq!(refused.close_frame().0, 1013);
    let log = running.log.text();
    assert!(
        log.contains("error")
            && log.contains("GET /ws closed 1013 after ")
            && log.contains("the queue is full (server.queue.capacity 1)"),
        "{log}"
    );
    // The two with room are answered, in turn.
    assert_eq!(busy.frame(), text_frame("sleep"));
    assert_eq!(waiting.frame(), text_frame("queued"));
    running.stop();
}

/// The server's own HTTP answers are unchanged beside a held
/// connection: a plain request on another connection is answered while
/// a WebSocket is open.
#[test]
fn plain_requests_are_answered_beside_a_held_connection() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    let (mut stream, head) = ask(
        running.address,
        "GET / HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n",
    );
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let mut body = String::new();
    stream.read_to_string(&mut body).unwrap();
    assert_eq!(body, "plain");
    client.text("and this");
    assert_eq!(client.frame(), text_frame("and this"));
    running.stop();
}

/// A reload closes the old version's connections with 1012, spread
/// evenly over ten seconds under a clock the test moves: of two, the
/// first at once and the second five seconds later (not both at once,
/// and not ten seconds apart), each one's `Closed` event run on the old
/// version; a connection the new version accepted stays open
/// (decisions: *WebSockets and pub/sub*, 18).
#[test]
fn a_reload_closes_the_old_versions_connections_1012_spread_over_ten_seconds() {
    let clock = ManualClock::new();
    let running = server(
        websockets(),
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(30),
    );
    let mut first = Client::connect(&running);
    let mut second = Client::connect(&running);
    running.wait_for_events(2);
    running
        .current
        .replace(Echo::on(&running, "new: ", 2, false));
    let mut new = Client::connect(&running);
    let closing = running.current.close_version(1);
    assert_eq!(closing.count(), 2);
    assert_eq!(closing.over(), Duration::from_secs(10));
    closing.start();
    assert_eq!(first.close_frame(), (1012, String::new()));
    first.close(1012, "");
    eventually("the first's `Closed` event", || {
        running.events().iter().any(|e| e.starts_with("closed"))
    });
    let (five, tick) = (Duration::from_secs(5), Duration::from_millis(1));
    assert!(clock.wait_for_timer(five));
    clock.advance(five - tick);
    assert!(second.quiet_for(Duration::from_millis(150)));
    clock.advance(tick);
    assert_eq!(second.close_frame(), (1012, String::new()));
    second.close(1012, "");
    new.text("hi");
    assert_eq!(new.frame(), text_frame("new: hi"));
    let closed = || -> Vec<String> {
        running
            .events()
            .into_iter()
            .filter(|e| e.contains("closed"))
            .collect()
    };
    eventually("both `Closed` events", || closed().len() == 2);
    assert_eq!(closed(), ["closed 1012 \"\" #0", "closed 1012 \"\" #0"]);
    // The new version's connection ends before the server stops: left
    // open, the stop would close it and wait out the 30-second shutdown
    // timeout for an answer this client never sends.
    new.close(1000, "");
    assert_eq!(new.close_frame(), (1000, String::new()));
    running.stop();
}

/// The spread is `shutdown_timeout` when that's shorter than ten
/// seconds, so a reload's closes are done before a shutdown would give
/// up on them.
#[test]
fn a_shutdown_timeout_under_ten_seconds_is_the_spread() {
    let running = server(websockets(), Clock::System, Duration::from_secs(4));
    let _client = Client::connect(&running);
    running.wait_for_events(1);
    running
        .current
        .replace(Echo::on(&running, "new: ", 2, false));
    let closing = running.current.close_version(1);
    assert_eq!(
        (closing.count(), closing.over()),
        (1, Duration::from_secs(4))
    );
    running.stop();
}

/// A connection running an event as the reload closes it finishes the
/// event first: what the event sends arrives, then the 1012.
#[test]
fn a_reload_closes_a_connection_after_its_event_in_flight() {
    let running = plain(websockets());
    let mut client = Client::connect(&running);
    running.wait_for_events(1);
    client.text("sleep");
    eventually("the event running", || {
        running
            .events()
            .iter()
            .any(|event| event.starts_with("text \"sleep\""))
    });
    running
        .current
        .replace(Echo::on(&running, "new: ", 2, false));
    running.current.close_version(1).start();
    assert_eq!(client.frame(), text_frame("sleep"));
    assert_eq!(client.close_frame(), (1012, String::new()));
    client.close(1012, "");
    running.stop();
}

/// A log's lines as (reference, message), each duration in
/// milliseconds written `Nms`.
fn lines(log: &str) -> Vec<(String, String)> {
    log.lines()
        .map(|line| {
            let reference = line.get(33..45).unwrap_or_default().to_string();
            let mut message = String::new();
            let mut digits = String::new();
            for c in line.get(46..).unwrap_or_default().chars() {
                if c.is_ascii_digit() {
                    digits.push(c);
                    continue;
                }
                if c == 'm' && !digits.is_empty() {
                    message.push('N');
                } else {
                    message.push_str(&digits);
                }
                digits.clear();
                message.push(c);
            }
            message.push_str(&digits);
            (reference, message)
        })
        .collect()
}

/// With every request logged, a connection gets two lines, both under
/// its handshake's reference: the handshake, as any request's, and its
/// end, with how many messages went each way (2 received, 3 sent, told
/// apart from 3 and 2). Another connection's reference is its own
/// (decisions: *WebSockets and pub/sub*, logging).
#[test]
fn a_connection_logs_its_handshake_and_its_end_under_one_reference() {
    let running = plain(websockets());
    running.current.replace(Echo::on(&running, "", 1, true));
    let mut client = Client::connect(&running);
    client.text("one");
    assert_eq!(client.frame(), text_frame("one"));
    client.text("twice");
    assert_eq!(
        [client.frame(), client.frame()],
        [text_frame("twice"), text_frame("twice")]
    );
    client.close(1000, "");
    assert_eq!(client.close_frame().0, 1000);
    let mut other = Client::connect(&running);
    other.close(4000, "");
    assert_eq!(other.close_frame().0, 4000);
    let log = running.log.clone();
    eventually("two connections' last lines", || {
        log.text().matches(" closed ").count() == 2
    });
    let lines = lines(&log.text());
    let ours: Vec<&(String, String)> = lines
        .iter()
        .filter(|(_, message)| message.starts_with("GET /ws"))
        .collect();
    let messages: Vec<&str> = ours.iter().map(|(_, m)| m.as_str()).collect();
    assert_eq!(
        messages,
        [
            "GET /ws 101 Nms",
            "GET /ws closed 1000 after Nms: 2 received, 3 sent",
            "GET /ws 101 Nms",
            "GET /ws closed 4000 after Nms: 0 received, 0 sent",
        ]
    );
    assert_eq!(ours[0].0, ours[1].0);
    assert_eq!(ours[2].0, ours[3].0);
    assert_ne!(ours[0].0, ours[2].0);
    assert!(ours[0].0.bytes().all(|b| b.is_ascii_hexdigit()), "{ours:?}");
    running.stop();
}
