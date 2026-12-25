//! Event streams held by the runtime (decisions: *WebSockets and
//! pub/sub*, 30), read byte by byte: a test-only handler answers `/stream`
//! with one, and a raw client written here reads the chunked body as it
//! arrives, so each case sees exactly what goes on the wire and when.
//! The Skate surface is `corpus/features/event_stream`; a real server's
//! groups, reload and status are `skate-serve`'s `event_stream.rs`.
//!
//! The handler keeps every stream it has opened, in order, so a plain
//! request can send to one: `/send?to=0&text=hi`, `/flood?to=0` (16KB
//! messages until one is refused, or `count` of them), `/close?to=0`.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use skate_config::{Address, EventStreamSettings, QueueSettings, ServerSettings, Workers};
use skate_runtime::{
    Bound, Clock, Current, Event, EventKind, EventReply, Handler, Hold, Kind, ManualClock,
    Outbound, Outcome, Outgoing, Reply, Request, Response, Settings, serve,
};

/// Answers `/stream` with an event stream, whose `Opened` event sends
/// what the request's `say` asks (`lines`: `a\nb` and `a\n`); writes
/// down each event, after its own name; and sends to the streams it
/// opened when asked.
struct Streams {
    name: &'static str,
    events: Arc<Mutex<Vec<String>>>,
    opened: Arc<Mutex<Vec<Arc<Outbound>>>>,
    version: u64,
    logs: bool,
}

impl Streams {
    fn on(running: &Running, name: &'static str, version: u64, logs: bool) -> Box<Streams> {
        Box::new(Streams {
            name,
            events: Arc::clone(&running.events),
            opened: Arc::clone(&running.opened),
            version,
            logs,
        })
    }

    /// The stream `to` in the query names.
    fn to(&self, target: &str) -> Option<Arc<Outbound>> {
        let at: usize = query(target, "to")?.parse().ok()?;
        self.opened.lock().unwrap().get(at).cloned()
    }
}

/// `name`'s value in `target`'s query, undecoded but for `%0A`.
fn query(target: &str, name: &str) -> Option<String> {
    let (_, query) = target.split_once('?')?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.replace("%0A", "\n"))
    })
}

impl Handler for Streams {
    fn handle(&self, request: Request, mut reply: Reply) {
        let path = request.target.split('?').next().unwrap_or_default();
        let answered = |status: u16| Response::text(status, "done");
        match path {
            "/stream" => reply.send(Response {
                status: 200,
                headers: vec![("x-own".to_string(), "kept café".to_string())],
                body: Default::default(),
                hold: Some(Hold {
                    held: Arc::new(query(&request.target, "say").unwrap_or_default()),
                    kind: Kind::EventStream,
                }),
            }),
            "/send" => {
                let sent = self.to(&request.target).is_some_and(|stream| {
                    let text = query(&request.target, "text").unwrap_or_default();
                    stream.send(Outgoing::Text(text.into())).is_ok()
                });
                reply.send(answered(if sent { 200 } else { 410 }));
            }
            "/flood" => {
                let stream = self.to(&request.target);
                let count: usize = query(&request.target, "count")
                    .and_then(|count| count.parse().ok())
                    .unwrap_or(usize::MAX);
                let started = Instant::now();
                for _ in 0..count {
                    let Some(stream) = &stream else { break };
                    let piece = Outgoing::Text("x".repeat(16 << 10).into());
                    if stream.send(piece).is_err() || started.elapsed() > Duration::from_secs(10) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                reply.send(answered(200));
            }
            "/close" => {
                if let Some(stream) = self.to(&request.target) {
                    stream.close(1000, "");
                }
                reply.send(answered(200));
            }
            _ => reply.send(answered(404)),
        }
    }

    fn event(&self, event: Event, mut reply: EventReply) {
        let say = event.held.downcast_ref::<String>().expect("what to say");
        let line = match &event.kind {
            EventKind::Opened => "opened".to_string(),
            EventKind::Closed { .. } => "closed".to_string(),
            other => format!("{other:?}"),
        };
        self.events
            .lock()
            .unwrap()
            .push(format!("{}{line} {say}", self.name));
        if event.kind == EventKind::Opened {
            self.opened
                .lock()
                .unwrap()
                .push(Arc::clone(&event.outbound));
            if say == "lines" {
                for text in ["a\nb", "a\n"] {
                    let _ = event.outbound.send(Outgoing::Text(text.into()));
                }
            }
        }
        reply.send(Outcome::Continue(Arc::clone(&event.held)));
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
    opened: Arc<Mutex<Vec<Arc<Outbound>>>>,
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

    /// A plain request's status.
    fn ask(&self, target: &str) -> u16 {
        let (_, head) = ask(
            self.address,
            &format!(
                "POST {target} HTTP/1.1\r\nHost: test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        );
        head[9..12].parse().unwrap()
    }
}

fn event_streams() -> EventStreamSettings {
    skate_config::Config::default().profiles[0].event_streams
}

fn server(event_streams: EventStreamSettings, clock: Clock, shutdown_timeout: Duration) -> Running {
    let log = Kept::default();
    let settings = Settings {
        server: ServerSettings {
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
        },
        time: Duration::from_secs(15),
        body: 1024,
        bodies: 1 << 20,
        minimum_upload_per_second: 8 << 10,
        websockets: skate_config::Config::default().profiles[0].websockets,
        event_streams,
        clock,
        log: Arc::new(skate_log::Log::to(
            Box::new(log.clone()),
            skate_log::Level::Info,
        )),
    };
    let events = Arc::new(Mutex::new(Vec::new()));
    let opened = Arc::new(Mutex::new(Vec::new()));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (ready, bound) = mpsc::channel();
    let current = Current::new(Box::new(Streams {
        name: "",
        events: Arc::clone(&events),
        opened: Arc::clone(&opened),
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
        opened,
        log,
        stop: Some(stop),
        thread: Some(thread),
    }
}

/// A server on the system's clock, which a case's streams still open
/// when it stops don't keep for long.
fn plain(event_streams: EventStreamSettings) -> Running {
    server(event_streams, Clock::System, Duration::from_secs(1))
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "timed out waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Sends `request` and reads the response's head.
fn ask(address: SocketAddr, request: &str) -> (TcpStream, String) {
    let stream = TcpStream::connect(address).unwrap();
    head(stream, request)
}

fn head(mut stream: TcpStream, request: &str) -> (TcpStream, String) {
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

fn opening(target: &str) -> String {
    format!("GET {target} HTTP/1.1\r\nHost: test\r\nAccept: text/event-stream\r\n\r\n")
}

/// A response head's header, by its lower-case name.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (n, v) = line.split_once(": ")?;
        n.eq_ignore_ascii_case(name).then_some(v)
    })
}

/// A client reading an event stream's chunked body as it arrives.
struct Client {
    stream: TcpStream,
    head: String,
    /// Read from the socket, not yet a whole chunk.
    raw: Vec<u8>,
    /// The body so far, not yet taken.
    body: String,
    /// The body's last chunk has come, or the socket closed.
    ended: bool,
}

impl Client {
    fn connect(running: &Running, target: &str) -> Client {
        Client::on(TcpStream::connect(running.address).unwrap(), target)
    }

    fn on(stream: TcpStream, target: &str) -> Client {
        let (stream, head) = head(stream, &opening(target));
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        Client {
            stream,
            head,
            raw: Vec::new(),
            body: String::new(),
            ended: false,
        }
    }

    /// Reads what arrives within `wait`, and decodes whole chunks.
    /// Returns whether anything arrived.
    fn fill(&mut self, wait: Duration) -> bool {
        if self.ended {
            return false;
        }
        self.stream.set_read_timeout(Some(wait)).unwrap();
        let mut buffer = [0u8; 8192];
        let read = match self.stream.read(&mut buffer) {
            Ok(0) => {
                self.ended = true;
                return false;
            }
            Ok(n) => n,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return false;
            }
            Err(_) => {
                self.ended = true;
                return false;
            }
        };
        self.raw.extend_from_slice(&buffer[..read]);
        while let Some(at) = self.raw.windows(2).position(|w| w == b"\r\n") {
            let size = usize::from_str_radix(std::str::from_utf8(&self.raw[..at]).unwrap(), 16)
                .expect("a chunk size");
            if size == 0 {
                self.ended = true;
                self.raw.clear();
                break;
            }
            if self.raw.len() < at + 2 + size + 2 {
                break;
            }
            let chunk = self.raw[at + 2..at + 2 + size].to_vec();
            self.raw.drain(..at + 2 + size + 2);
            self.body.push_str(&String::from_utf8(chunk).unwrap());
        }
        true
    }

    /// The next block of the body, up to and with the blank line that
    /// ends it: `data: a\n\n`.
    fn block(&mut self) -> String {
        let started = Instant::now();
        loop {
            if let Some(at) = self.body.find("\n\n") {
                return self.body.drain(..at + 2).collect();
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "no whole block within five seconds: {:?}",
                self.body
            );
            self.fill(Duration::from_millis(100));
        }
    }

    /// Whether nothing arrives for `wait`.
    fn quiet_for(&mut self, wait: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < wait {
            if self.fill(Duration::from_millis(20)) {
                return false;
            }
        }
        self.body.is_empty()
    }

    /// Reads until the body ends, within ten seconds, and gives what
    /// came before the end.
    fn end(&mut self) -> String {
        let started = Instant::now();
        while !self.ended {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the stream didn't end: {:?}",
                self.body
            );
            self.fill(Duration::from_millis(100));
        }
        std::mem::take(&mut self.body)
    }

    /// The `retry:` the stream began with, in milliseconds.
    fn retry(&mut self) -> u64 {
        let block = self.block();
        block
            .strip_prefix("retry: ")
            .and_then(|rest| rest.strip_suffix("\n\n"))
            .and_then(|wait| wait.parse().ok())
            .unwrap_or_else(|| panic!("not a retry: {block:?}"))
    }
}

/// The head says what the body is, keeping the handler's own headers,
/// and the body is the stream's format exactly: a `retry:` of one to
/// five seconds, then each message as a `data:` line per line of its
/// text and a blank line. `a\nb` is one event of two lines, not two
/// events; `a\n` keeps its empty last line (decisions: *WebSockets and
/// pub/sub*, 30).
#[test]
fn a_stream_is_answered_with_its_headers_then_its_events() {
    let running = plain(event_streams());
    let mut client = Client::connect(&running, "/stream?say=lines");
    for (name, value) in [
        ("content-type", "text/event-stream"),
        ("cache-control", "no-store"),
        ("x-accel-buffering", "no"),
        ("transfer-encoding", "chunked"),
        // Text beyond ASCII too, as in any response's header.
        ("x-own", "kept café"),
    ] {
        assert_eq!(header(&client.head, name), Some(value), "{}", client.head);
    }
    assert_eq!(header(&client.head, "content-length"), None);
    let retry = client.retry();
    assert!((1000..=5000).contains(&retry), "{retry}");
    assert_eq!(client.block(), "data: a\ndata: b\n\n");
    assert_eq!(client.block(), "data: a\ndata: \n\n");
    assert_eq!(running.ask("/send?to=0&text=later"), 200);
    assert_eq!(client.block(), "data: later\n\n");
    assert_eq!(running.wait_for_events(1), ["opened lines"]);
    running.stop();
}

/// Two streams opened one after the other are told different waits, so
/// their browsers don't reconnect in the same instant.
#[test]
fn each_stream_is_told_a_retry_of_its_own() {
    let running = plain(event_streams());
    let waits: Vec<u64> = (0..2)
        .map(|_| Client::connect(&running, "/stream").retry())
        .collect();
    assert_ne!(waits[0], waits[1], "{waits:?}");
    running.stop();
}

/// With nothing written for `eventStreams.ping`, a comment line is; not
/// a moment before, and a message written meanwhile starts the wait
/// again. On the test clock.
#[test]
fn a_comment_line_is_written_after_ping_with_nothing_sent() {
    let clock = ManualClock::new();
    let running = server(
        event_streams(),
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(5),
    );
    let ping = Duration::from_secs(30);
    let tick = Duration::from_millis(1);
    let mut client = Client::connect(&running, "/stream");
    client.retry();
    assert!(clock.wait_for_timer(ping));
    clock.advance(ping - tick);
    assert!(client.quiet_for(Duration::from_millis(150)));
    clock.advance(tick);
    assert_eq!(client.block(), ":\n\n");
    // At 40s a message; the next comment is due at 70s, not 60s.
    assert!(clock.wait_for_timer(ping * 2));
    clock.advance(Duration::from_secs(10));
    assert_eq!(running.ask("/send?to=0&text=hi"), 200);
    assert_eq!(client.block(), "data: hi\n\n");
    assert!(clock.wait_for_timer(ping * 2 + Duration::from_secs(10)));
    clock.advance(Duration::from_secs(20));
    assert!(client.quiet_for(Duration::from_millis(150)));
    clock.advance(Duration::from_secs(10));
    assert_eq!(client.block(), ":\n\n");
    running.stop();
}

/// `eventStreams.maximum` streams open; one more is answered 503 and
/// logged naming the setting, and a place given up is taken again.
#[test]
fn one_stream_past_the_maximum_is_answered_503() {
    let running = plain(EventStreamSettings {
        maximum: 2,
        ..event_streams()
    });
    let mut first = Client::connect(&running, "/stream");
    // Opened before the second asks, so it's the first, `to=0`; and both
    // before a third does.
    running.wait_for_events(1);
    let _second = Client::connect(&running, "/stream");
    running.wait_for_events(2);
    let (_, head) = ask(running.address, &opening("/stream"));
    assert!(head.starts_with("HTTP/1.1 503"), "{head}");
    let log = running.log.text();
    assert!(
        log.contains("GET /stream 503 ")
            && log.contains("eventStreams.maximum (2) streams are open"),
        "{log}"
    );
    first.retry();
    assert_eq!(running.ask("/close?to=0"), 200);
    first.end();
    eventually("the place given up", || {
        ask(running.address, &opening("/stream"))
            .1
            .starts_with("HTTP/1.1 200")
    });
    running.stop();
}

/// A stream the handler closes gets what was sent before the close,
/// then its body ends, and its `Closed` event runs.
#[test]
fn a_closed_stream_ends_after_what_was_sent() {
    let running = plain(event_streams());
    let mut client = Client::connect(&running, "/stream?say=bye");
    running.wait_for_events(1);
    let stream = Arc::clone(&running.opened.lock().unwrap()[0]);
    stream.send(Outgoing::Text("last".into())).unwrap();
    stream.close(1000, "");
    let rest = client.end();
    assert!(rest.ends_with("data: last\n\n"), "{rest:?}");
    assert_eq!(running.wait_for_events(2), ["opened bye", "closed bye"]);
    running.stop();
}

/// A client that has gone is found by the next write, the comment line
/// at the latest, and its `Closed` event runs.
#[test]
fn a_client_that_goes_is_found_and_closed() {
    let clock = ManualClock::new();
    let running = server(
        event_streams(),
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(5),
    );
    let mut client = Client::connect(&running, "/stream?say=gone");
    client.retry();
    drop(client);
    let ping = Duration::from_secs(30);
    let at = Mutex::new(ping);
    eventually("the `Closed` event", || {
        let mut at = at.lock().unwrap();
        if clock.wait_for_timer(*at) {
            clock.advance(ping);
            *at += ping;
        }
        running.events().len() == 2
    });
    assert_eq!(running.events(), ["opened gone", "closed gone"]);
    running.stop();
}

/// A client that never reads has its stream ended once it's more than
/// `eventStreams.buffer` behind, logged naming the setting, while a
/// second stream on the same server is unaffected.
#[test]
fn a_stream_that_isnt_read_is_ended_at_its_buffer_and_another_is_unaffected() {
    let running = plain(EventStreamSettings {
        buffer: 64 << 10,
        ..event_streams()
    });
    // A small receive window, so the server's writes back up soon.
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    socket.connect(&running.address.into()).unwrap();
    let mut slow = Client::on(socket.into(), "/stream?say=slow");
    // Opened before the other asks, so it's the first, `to=0`.
    running.wait_for_events(1);
    let mut other = Client::connect(&running, "/stream?say=other");
    running.wait_for_events(2);
    assert_eq!(running.ask("/flood?to=0"), 200);
    eventually("the end", || {
        running.log.text().contains("eventStreams.buffer")
    });
    let log = running.log.text();
    assert!(
        log.contains("GET /stream closed after ")
            && log.contains("the client fell more than eventStreams.buffer (64KB) behind"),
        "{log}"
    );
    other.retry();
    assert_eq!(running.ask("/send?to=1&text=unaffected"), 200);
    assert_eq!(other.block(), "data: unaffected\n\n");
    // What was written before the end is still there to read, then the
    // end.
    slow.end();
    eventually("the slow stream's `Closed` event", || {
        running.events().contains(&"closed slow".to_string())
    });
    running.stop();
}

/// A client that stops reading with less than `eventStreams.buffer`
/// waiting is given up on once it has read nothing for
/// `eventStreams.ping`: its connection is dropped, and its `Closed` event
/// runs. On the test clock, with 8MB sent and never read.
#[test]
fn a_client_that_reads_nothing_for_ping_is_given_up_on() {
    let clock = ManualClock::new();
    let running = server(
        EventStreamSettings {
            buffer: 64 << 20,
            ..event_streams()
        },
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(5),
    );
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    socket.connect(&running.address.into()).unwrap();
    let mut stalled = Client::on(socket.into(), "/stream?say=stalled");
    running.wait_for_events(1);
    assert_eq!(running.ask("/flood?to=0&count=512"), 200);
    let ping = Duration::from_secs(30);
    // Not before: what's waiting has been waiting no time on this clock.
    assert!(running.events().len() == 1);
    for at in [ping, ping * 2] {
        if running.events().len() == 2 {
            break;
        }
        assert!(clock.wait_for_timer(at), "no timer at {at:?}");
        clock.advance(ping);
        std::thread::sleep(Duration::from_millis(100));
    }
    eventually("the `Closed` event", || running.events().len() == 2);
    assert_eq!(running.events(), ["opened stalled", "closed stalled"]);
    stalled.end();
    running.stop();
}

/// Shutdown ends every stream, each `Closed` event running, well inside
/// `shutdownTimeout`.
#[test]
fn shutdown_ends_every_stream() {
    let running = server(event_streams(), Clock::System, Duration::from_secs(10));
    let mut clients = [
        Client::connect(&running, "/stream?say=one"),
        Client::connect(&running, "/stream?say=two"),
    ];
    running.wait_for_events(2);
    let events = Arc::clone(&running.events);
    let stopping = std::thread::spawn(move || running.stop());
    for client in &mut clients {
        client.end();
    }
    let took = stopping.join().unwrap();
    assert!(took < Duration::from_secs(5), "{took:?}");
    let mut closed: Vec<String> = events
        .lock()
        .unwrap()
        .iter()
        .filter(|event| event.starts_with("closed"))
        .cloned()
        .collect();
    closed.sort();
    assert_eq!(closed, ["closed one", "closed two"]);
}

/// A reload ends the old version's streams, spread over ten seconds as
/// its WebSockets are, each having been told its `retry:` as it opened,
/// so its browser reconnects to the new version; the new version's
/// stream stays open (decisions: *WebSockets and pub/sub*, 18 and 30).
#[test]
fn a_reload_ends_the_old_versions_streams_spread_over_ten_seconds() {
    let clock = ManualClock::new();
    let running = server(
        event_streams(),
        Clock::Manual(Arc::clone(&clock)),
        Duration::from_secs(30),
    );
    let mut first = Client::connect(&running, "/stream?say=first");
    // Opened first, so it's the first to be closed.
    running.wait_for_events(1);
    let mut second = Client::connect(&running, "/stream?say=second");
    for client in [&mut first, &mut second] {
        let retry = client.retry();
        assert!((1000..=5000).contains(&retry), "{retry}");
    }
    running.wait_for_events(2);
    running
        .current
        .replace(Streams::on(&running, "new: ", 2, false));
    let mut new = Client::connect(&running, "/stream?say=new");
    new.retry();
    let closing = running.current.close_version(1);
    assert_eq!(closing.count(), 2);
    closing.start();
    assert_eq!(first.end(), "");
    let (five, tick) = (Duration::from_secs(5), Duration::from_millis(1));
    assert!(clock.wait_for_timer(five));
    clock.advance(five - tick);
    assert!(second.quiet_for(Duration::from_millis(150)));
    clock.advance(tick);
    assert_eq!(second.end(), "");
    eventually("both `Closed` events", || {
        running
            .events()
            .iter()
            .filter(|e| e.starts_with("closed"))
            .count()
            == 2
    });
    assert!(new.quiet_for(Duration::from_millis(100)) && !new.ended);
    let events = running.events();
    assert!(
        events.contains(&"new: opened new".to_string()),
        "{events:?}"
    );
    running.stop();
}

/// With every request logged, a stream gets two lines under its
/// request's reference: as it opens, and as it ends, with how many
/// messages it was sent (two).
#[test]
fn a_stream_logs_its_opening_and_its_end() {
    let running = plain(event_streams());
    running.current.replace(Streams::on(&running, "", 1, true));
    let mut client = Client::connect(&running, "/stream?say=lines");
    client.retry();
    client.block();
    client.block();
    assert_eq!(running.ask("/close?to=0"), 200);
    client.end();
    eventually("the last line", || running.log.text().contains(" sent"));
    let log = running.log.text();
    let ours: Vec<&str> = log
        .lines()
        .filter_map(|line| line.get(46..))
        .filter(|message| message.starts_with("GET /stream"))
        .collect();
    assert_eq!(ours.len(), 2, "{log}");
    assert!(ours[0].starts_with("GET /stream 200 "), "{ours:?}");
    assert!(
        ours[1].starts_with("GET /stream closed after ") && ours[1].ends_with(": 2 sent"),
        "{ours:?}"
    );
    let reference = |line: &str| {
        log.lines()
            .find(|l| l.ends_with(line))
            .and_then(|l| l.get(33..45))
            .unwrap()
            .to_string()
    };
    assert_eq!(reference(ours[0]), reference(ours[1]));
    running.stop();
}
