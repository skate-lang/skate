//! The server in-process, with a handler that answers after a pause:
//! concurrency, the queue's 503s, limits, Unix sockets and shutdown.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use skate_config::{Address, QueueSettings, ServerSettings, Workers};
use skate_runtime::{Bound, Current, Handler, Reply, Request, Response, Settings, serve};

/// Answers `METHOD target body` after `pause`.
struct Echo {
    pause: Duration,
}

impl Handler for Echo {
    fn handle(&self, request: Request, mut reply: Reply) {
        std::thread::sleep(self.pause);
        reply.send(Response::text(
            200,
            format!(
                "{} {} {}",
                request.method,
                request.target,
                // A body is bytes now; this echo shows it as text.
                String::from_utf8_lossy(&request.body)
            ),
        ));
    }
}

struct Running {
    bound: Bound,
    current: Arc<Current>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        self.thread.take().unwrap().join().unwrap();
    }
}

fn server(address: Address, workers: Workers, queue: QueueSettings, pause: Duration) -> Running {
    let log = Arc::new(skate_log::Log::stderr(skate_log::Level::Info));
    server_logging(address, workers, queue, pause, log)
}

/// What a log writes, kept to be read.
#[derive(Clone, Default)]
struct Written(Arc<Mutex<Vec<u8>>>);

impl Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Written {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// [`server`], logging to `log`.
fn server_logging(
    address: Address,
    workers: Workers,
    queue: QueueSettings,
    pause: Duration,
    log: Arc<skate_log::Log>,
) -> Running {
    let mut settings = settings(log);
    settings.server.address = address;
    settings.server.workers = workers;
    settings.server.queue = queue;
    start(settings, Box::new(Echo { pause }))
}

/// The settings the tests serve under, logging to `log`: a body of
/// 1KB, 1MB of bodies at once, 8KB a second, two workers.
fn settings(log: Arc<skate_log::Log>) -> Settings {
    Settings {
        server: ServerSettings {
            address: local(),
            workers: Workers::Fixed(2),
            queue: queue(16, Duration::from_secs(5)),
            connections: skate_config::ConnectionSettings {
                maximum: 1024,
                stall: Duration::from_secs(30),
            },
            shutdown_timeout: Duration::from_secs(5),
        },
        time: Duration::from_secs(5),
        body: 1024,
        bodies: 1 << 20,
        minimum_upload_per_second: 8 << 10,
        websockets: skate_config::Config::default().profiles[0].websockets,
        event_streams: skate_config::Config::default().profiles[0].event_streams,
        clock: skate_runtime::Clock::System,
        log,
    }
}

/// Serves `handler` under `settings`.
fn start(settings: Settings, handler: Box<dyn Handler>) -> Running {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (ready, bound) = mpsc::channel();
    let current = Current::new(handler);
    let serving = Arc::clone(&current);
    let thread = std::thread::spawn(move || {
        let current = serving;
        serve(
            settings,
            current,
            move || async move {
                let _ = stopped.await;
            },
            |bound| ready.send(bound.clone()).unwrap(),
        )
        .unwrap();
    });
    Running {
        bound: bound.recv_timeout(Duration::from_secs(5)).unwrap(),
        current,
        stop: Some(stop),
        thread: Some(thread),
    }
}

fn queue(capacity: usize, wait: Duration) -> QueueSettings {
    QueueSettings { capacity, wait }
}

fn local() -> Address {
    Address::Tcp("127.0.0.1:0".into())
}

/// Sends one request, returning the status and the body.
fn send(bound: &Bound, method: &str, target: &str, body: &str) -> (u16, String) {
    let request = format!(
        "{method} {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut response = String::new();
    match bound {
        Bound::Tcp(address) => {
            let mut stream = std::net::TcpStream::connect(address).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            stream.read_to_string(&mut response).unwrap();
        }
        Bound::Unix(path) => {
            let mut stream = std::os::unix::net::UnixStream::connect(path).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            stream.read_to_string(&mut response).unwrap();
        }
    }
    let status = response[9..12].parse().unwrap();
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, body)
}

/// Sends `count` requests at once, returning their statuses.
fn burst(bound: &Bound, count: usize) -> Vec<u16> {
    let threads: Vec<_> = (0..count)
        .map(|i| {
            let bound = bound.clone();
            std::thread::spawn(move || send(&bound, "GET", &format!("/{i}"), "").0)
        })
        .collect();
    threads.into_iter().map(|t| t.join().unwrap()).collect()
}

#[test]
fn runs_requests_concurrently() {
    let running = server(
        local(),
        Workers::Fixed(4),
        queue(16, Duration::from_secs(5)),
        Duration::from_millis(200),
    );
    assert_eq!(
        send(&running.bound, "POST", "/users?page=2", "hello"),
        (200, "POST /users?page=2 hello".to_string())
    );
    let start = Instant::now();
    assert_eq!(burst(&running.bound, 8), vec![200; 8]);
    // Two rounds of four, not eight in a row.
    assert!(
        start.elapsed() < Duration::from_millis(1200),
        "{:?}",
        start.elapsed()
    );
    running.stop();
}

/// Keep-alive: a second request on the same connection is answered on
/// it, after the first, and the connection stays open between them.
#[test]
fn a_connection_carries_one_request_after_another() {
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    let Bound::Tcp(address) = &running.bound else {
        unreachable!()
    };
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut answers = Vec::new();
    for target in ["/first", "/second"] {
        write!(stream, "GET {target} HTTP/1.1\r\nHost: t\r\n\r\n").unwrap();
        answers.push(read_response(&mut stream));
    }
    assert_eq!(answers, ["GET /first ", "GET /second "]);
    running.stop();
}

/// Reads one response with a `content-length` from `stream`, leaving the
/// connection open, and returns its body.
fn read_response(stream: &mut std::net::TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let length: usize = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    String::from_utf8(body).unwrap()
}

#[test]
fn a_full_queue_answers_503_at_once() {
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(1, Duration::from_secs(5)),
        Duration::from_millis(400),
    );
    let statuses = burst(&running.bound, 4);
    assert!(statuses.contains(&200), "{statuses:?}");
    assert!(statuses.contains(&503), "{statuses:?}");
    running.stop();
}

#[test]
fn a_request_that_waited_too_long_answers_503() {
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(8, Duration::from_millis(100)),
        Duration::from_millis(300),
    );
    let mut statuses = burst(&running.bound, 2);
    statuses.sort();
    assert_eq!(statuses, [200, 503]);
    running.stop();
}

#[test]
fn workers_are_added_while_requests_wait() {
    let running = server(
        local(),
        Workers::Range {
            minimum: 1,
            maximum: 4,
        },
        queue(16, Duration::from_secs(5)),
        Duration::from_millis(300),
    );
    let start = Instant::now();
    assert_eq!(burst(&running.bound, 4), vec![200; 4]);
    assert!(
        start.elapsed() < Duration::from_millis(900),
        "{:?}",
        start.elapsed()
    );
    running.stop();
}

#[test]
fn bodies_over_the_limit_are_refused() {
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    assert_eq!(send(&running.bound, "POST", "/", &"x".repeat(2000)).0, 413);
    running.stop();
}

/// A body is bytes, so one that isn't UTF-8 reaches the handler. The
/// server used to answer 400 for it, which was the rule the `bytes`
/// type was meant to retire.
#[test]
fn a_body_that_isnt_text_reaches_the_handler() {
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    let Bound::Tcp(address) = &running.bound else {
        unreachable!()
    };
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .write_all(
            b"POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nContent-Length: 2\r\n\r\n\xff\xfe",
        )
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    running.stop();
}

fn socket_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("skate-runtime-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn listens_on_a_unix_socket_and_removes_it() {
    let path = socket_path("serve.sock");
    // A socket file left by a server that stopped.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(path.exists());
    let running = server(
        Address::Unix(path.clone()),
        Workers::Fixed(2),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    assert_eq!(running.bound, Bound::Unix(path.clone()));
    assert_eq!(
        send(&running.bound, "GET", "/socket", ""),
        (200, "GET /socket ".to_string())
    );
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o660);
    running.stop();
    assert!(!path.exists());
}

/// Whether a connection to `bound` is accepted now. On macOS, a TCP
/// connection to a port that's bound but not yet listening isn't
/// refused: it hangs for about eight seconds, so it gets one second,
/// far more than a listening port on this machine needs to accept.
fn accepts(bound: &Bound) -> bool {
    match bound {
        Bound::Tcp(address) => {
            std::net::TcpStream::connect_timeout(address, Duration::from_secs(1)).is_ok()
        }
        Bound::Unix(path) => std::os::unix::net::UnixStream::connect(path).is_ok(),
    }
}

/// A bound socket refuses connections until `serve_on` has made the
/// shutdown future, which installs a server's signal handlers, and
/// accepts them from then on: nothing that waits for a connection to be
/// accepted can signal the server while a signal's default action would
/// still kill it.
#[test]
fn the_socket_listens_only_once_the_shutdown_future_is_made() {
    for address in [local(), Address::Unix(socket_path("ordered.sock"))] {
        let listening = skate_runtime::bind(&address).unwrap();
        let bound = listening.bound().clone();
        assert!(!accepts(&bound), "{bound}: accepted before serving");
        let settings = Settings {
            server: ServerSettings {
                address,
                workers: Workers::Fixed(1),
                queue: queue(4, Duration::from_secs(5)),
                connections: skate_config::ConnectionSettings {
                    maximum: 1024,
                    stall: Duration::from_secs(30),
                },
                shutdown_timeout: Duration::from_secs(5),
            },
            time: Duration::from_secs(5),
            body: 1024,
            bodies: 1 << 20,
            minimum_upload_per_second: 8 << 10,
            websockets: skate_config::Config::default().profiles[0].websockets,
            event_streams: skate_config::Config::default().profiles[0].event_streams,
            clock: skate_runtime::Clock::System,
            log: Arc::new(skate_log::Log::stderr(skate_log::Level::Info)),
        };
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let (made, accepted_then) = mpsc::channel();
        let (ready, served) = mpsc::channel();
        let current = Current::new(Box::new(Echo {
            pause: Duration::ZERO,
        }));
        let at = bound.clone();
        let thread = std::thread::spawn(move || {
            skate_runtime::serve_on(
                listening,
                settings,
                current,
                move || {
                    made.send(accepts(&at)).unwrap();
                    async move {
                        let _ = stopped.await;
                    }
                },
                |bound| ready.send(bound.clone()).unwrap(),
            )
            .unwrap();
        });
        assert!(
            !accepted_then.recv().unwrap(),
            "{bound}: accepted before the handlers"
        );
        assert_eq!(served.recv().unwrap(), bound);
        assert!(accepts(&bound), "{bound}: refused once serving");
        let _ = stop.send(());
        thread.join().unwrap();
    }
}

#[test]
fn shutdown_lets_running_requests_finish() {
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::from_millis(300),
    );
    let bound = running.bound.clone();
    let request = std::thread::spawn(move || send(&bound, "GET", "/slow", ""));
    std::thread::sleep(Duration::from_millis(100));
    running.stop();
    assert_eq!(request.join().unwrap().0, 200);
}

#[test]
fn a_replaced_handler_takes_new_requests() {
    struct Fixed(&'static str);
    impl Handler for Fixed {
        fn handle(&self, _: Request, mut reply: Reply) {
            reply.send(Response::text(200, self.0));
        }
    }
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    assert_eq!(send(&running.bound, "GET", "/", "").1, "GET / ");
    running.current.replace(Box::new(Fixed("replaced")));
    assert_eq!(send(&running.bound, "GET", "/", "").1, "replaced");
    running.stop();
}

/// Waits up to five seconds for `done`.
fn eventually(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timed out waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A reload's pinning (decisions: *Serving: startup & reload*): a
/// request that started on the old handler finishes on it while a new
/// one is answered by the new handler, and the old handler is dropped
/// only once that request has ended, not when it's replaced.
#[test]
fn a_request_finishes_on_the_handler_it_started_on_which_goes_after_it() {
    struct Version {
        answer: &'static str,
        pause: Duration,
        dropped: Arc<AtomicBool>,
    }
    impl Handler for Version {
        fn handle(&self, _: Request, mut reply: Reply) {
            std::thread::sleep(self.pause);
            reply.send(Response::text(200, self.answer));
        }
    }
    impl Drop for Version {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }
    let running = server(
        local(),
        Workers::Fixed(2),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    let old_dropped = Arc::new(AtomicBool::new(false));
    running.current.replace(Box::new(Version {
        answer: "old",
        pause: Duration::from_millis(800),
        dropped: Arc::clone(&old_dropped),
    }));
    let bound = running.bound.clone();
    let slow = std::thread::spawn(move || send(&bound, "GET", "/slow", ""));
    // The slow request has reached its worker, on the old handler.
    std::thread::sleep(Duration::from_millis(300));
    running.current.replace(Box::new(Version {
        answer: "new",
        pause: Duration::ZERO,
        dropped: Arc::new(AtomicBool::new(false)),
    }));
    assert_eq!(send(&running.bound, "GET", "/", ""), (200, "new".into()));
    assert!(!old_dropped.load(Ordering::SeqCst));
    assert_eq!(slow.join().unwrap(), (200, "old".into()));
    eventually("the old handler dropped", || {
        old_dropped.load(Ordering::SeqCst)
    });
    running.stop();
}

/// Once a handler replaces another, every worker settles on it while
/// idle, with no request to wake it: what a worker keeps for the old
/// handler (its copies of the old program's constants) goes then, not
/// at its next request, which may never come. Each worker settles once.
#[test]
fn every_idle_worker_settles_on_a_handler_that_replaced_another() {
    struct Settles(Arc<Mutex<Vec<std::thread::ThreadId>>>);
    impl Handler for Settles {
        fn handle(&self, _: Request, mut reply: Reply) {
            reply.send(Response::text(200, "settled"));
        }
        fn settle(&self) {
            self.0.lock().unwrap().push(std::thread::current().id());
        }
    }
    let running = server(
        local(),
        Workers::Fixed(3),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    let settled = Arc::new(Mutex::new(Vec::new()));
    running
        .current
        .replace(Box::new(Settles(Arc::clone(&settled))));
    eventually("three workers settled", || {
        settled.lock().unwrap().len() == 3
    });
    // Each once: a second look finds no more, on three threads.
    std::thread::sleep(Duration::from_millis(100));
    let settled = settled.lock().unwrap().clone();
    let threads: HashSet<_> = settled.iter().collect();
    assert_eq!((settled.len(), threads.len()), (3, 3));
    running.stop();
}

#[test]
fn a_reply_reaches_the_client_while_the_handler_keeps_running() {
    struct Early;
    impl Handler for Early {
        fn handle(&self, _: Request, mut reply: Reply) {
            reply.send(Response::text(200, "early"));
            std::thread::sleep(Duration::from_millis(800));
        }
    }
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    running.current.replace(Box::new(Early));
    let start = Instant::now();
    assert_eq!(send(&running.bound, "GET", "/", "").1, "early");
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "{:?}",
        start.elapsed()
    );
    running.stop();
}

#[test]
fn a_handler_that_never_replies_gives_500() {
    struct Silent;
    impl Handler for Silent {
        fn handle(&self, _: Request, _: Reply) {}
    }
    let running = server(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
    );
    running.current.replace(Box::new(Silent));
    assert_eq!(send(&running.bound, "GET", "/", "").0, 500);
    running.stop();
}

/// The runtime's own check on what a handler answers, behind the
/// standard library's: a header the server writes itself is left off,
/// so a `content-length` shorter than the body can't make the rest of
/// it the next response on the connection; a header it can't write
/// is a 500 and a line in the log naming it, not a 500 nobody hears
/// of.
#[test]
fn a_handler_s_headers_are_checked_before_they_are_written() {
    struct Headed;
    impl Handler for Headed {
        fn handle(&self, request: Request, mut reply: Reply) {
            let mut response = Response::text(200, "HTTP/1.1 200 OK smuggled body here");
            match request.target.as_str() {
                "/length" => response
                    .headers
                    .push(("content-length".to_string(), "5".to_string())),
                "/line" => response
                    .headers
                    .push(("x-copied".to_string(), "a\nb".to_string())),
                _ => response = Response::text(200, "next"),
            }
            reply.send(response);
        }
    }
    let written = Written::default();
    let log = skate_log::Log::to(Box::new(written.clone()), skate_log::Level::Info);
    let running = server_logging(
        local(),
        Workers::Fixed(1),
        queue(4, Duration::from_secs(5)),
        Duration::ZERO,
        Arc::new(log),
    );
    running.current.replace(Box::new(Headed));
    let Bound::Tcp(address) = &running.bound else {
        unreachable!("a TCP server")
    };
    let pipelined = |first: &str| {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        let requests = format!(
            "GET {first} HTTP/1.1\r\nHost: t\r\n\r\nGET /next HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(requests.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    };
    let length = pipelined("/length");
    // The whole body, framed by the length the server wrote, then the
    // second response: nothing between them.
    let (first, second) = length
        .split_once("HTTP/1.1 200 OK smuggled body here")
        .unwrap_or_else(|| panic!("{length}"));
    assert!(
        first.to_lowercase().contains("content-length: 34\r\n"),
        "{length}"
    );
    assert!(second.starts_with("HTTP/1.1 200 OK\r\n"), "{length}");
    assert!(second.ends_with("\r\n\r\nnext"), "{length}");

    let line = pipelined("/line");
    assert!(line.starts_with("HTTP/1.1 500 "), "{line}");
    let after = line.split_once("Internal Server Error\n").unwrap().1;
    assert!(after.starts_with("HTTP/1.1 200 OK\r\n"), "{line}");
    assert!(after.ends_with("\r\n\r\nnext"), "{line}");
    running.stop();

    let log = written.text();
    let refused: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("GET /line"))
        .collect();
    assert_eq!(refused.len(), 1, "{log}");
    assert!(refused[0].contains(" error "), "{log}");
    // After the time, the level and the reference, and with the
    // duration, which varies, taken out. The log doubles a backslash.
    let message = refused[0].get(46..).unwrap_or_default();
    let (head, rest) = message.split_once("ms: ").unwrap();
    assert!(head.starts_with("GET /line 500 "), "{log}");
    assert_eq!(
        rest,
        "the handler's response wasn't sent, since the value of `x-copied` holds a line feed (`\\\\n`), which a header can't: take it out, or encode the text with `Url.encodeComponent`"
    );
}

/// The TCP address a test server listens on.
fn address(running: &Running) -> std::net::SocketAddr {
    match &running.bound {
        Bound::Tcp(address) => *address,
        Bound::Unix(_) => unreachable!("a TCP server"),
    }
}

/// Writes `bytes` on a new connection and reads until the server closes
/// it, or five seconds pass.
fn exchange(running: &Running, bytes: &[u8]) -> String {
    let mut stream = std::net::TcpStream::connect(address(running)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream.write_all(bytes).unwrap();
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response);
    String::from_utf8_lossy(&response).into_owned()
}

/// A server logging to a buffer, under `settings` changed by `change`.
fn logged(change: impl FnOnce(&mut Settings), handler: Box<dyn Handler>) -> (Running, Written) {
    let written = Written::default();
    let log = skate_log::Log::to(Box::new(written.clone()), skate_log::Level::Info);
    let mut settings = settings(Arc::new(log));
    change(&mut settings);
    (start(settings, handler), written)
}

/// The log's lines that hold `text`.
fn lines_with(written: &Written, text: &str) -> Vec<String> {
    written
        .text()
        .lines()
        .filter(|line| line.contains(text))
        .map(str::to_string)
        .collect()
}

/// `server.connections.maximum` (decisions: *Hardening the paths client
/// data takes*, 1): with one connection open at the maximum of one, the
/// next is accepted by the system but not answered; once the first
/// closes, it is.
// describes: "tools/skate-toml/server#connections.maximum"
#[test]
fn the_next_connection_waits_while_the_maximum_are_open() {
    let (running, _) = logged(
        |settings| settings.server.connections.maximum = 1,
        Box::new(Echo {
            pause: Duration::ZERO,
        }),
    );
    let mut first = std::net::TcpStream::connect(address(&running)).unwrap();
    first
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(first, "GET /first HTTP/1.1\r\nHost: t\r\n\r\n").unwrap();
    assert_eq!(read_response(&mut first), "GET /first ");

    let mut next = std::net::TcpStream::connect(address(&running)).unwrap();
    next.write_all(b"GET /next HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n")
        .unwrap();
    next.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let mut byte = [0];
    let waited = next.read(&mut byte);
    assert!(
        matches!(&waited, Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)),
        "{waited:?}"
    );

    drop(first);
    next.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut response = String::new();
    next.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    assert!(response.ends_with("GET /next "), "{response}");
    running.stop();
}

/// Answers every request with a megabyte.
struct Large;

impl Handler for Large {
    fn handle(&self, _: Request, mut reply: Reply) {
        reply.send(Response::text(200, "x".repeat(1 << 20)));
    }
}

/// `server.connections.stall`: a client that pipelines requests and
/// never reads the responses is closed once the server has waited the
/// stall to write, with a line in the log; one that reads them slowly,
/// over longer than the stall but never pausing for it, gets them all.
// describes: "tools/skate-toml/server#connections.stall"
#[test]
fn a_client_that_stops_reading_is_closed_after_the_stall() {
    let (running, written) = logged(
        |settings| settings.server.connections.stall = Duration::from_secs(1),
        Box::new(Large),
    );
    let requests = "GET / HTTP/1.1\r\nHost: t\r\n\r\n".repeat(64);
    let mut stalled = std::net::TcpStream::connect(address(&running)).unwrap();
    stalled.write_all(requests.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    stalled
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut received = Vec::new();
    let ended = stalled.read_to_end(&mut received);
    // Closed, by an end or a reset, well short of 64 megabytes.
    assert!(
        ended.is_ok()
            || matches!(&ended, Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset),
        "{ended:?}"
    );
    assert!(received.len() < 32 << 20, "{}", received.len());
    eventually("the stall's line", || {
        !lines_with(&written, "server.connections.stall (1s)").is_empty()
    });
    let line = &lines_with(&written, "server.connections.stall (1s)")[0];
    assert!(line.contains(" warning "), "{line}");
    assert!(
        line.ends_with(
            "closed a connection: for server.connections.stall (1s), its client didn't read what the server sent"
        ),
        "{line}"
    );

    let mut reading = std::net::TcpStream::connect(address(&running)).unwrap();
    let four = "GET / HTTP/1.1\r\nHost: t\r\n\r\n".repeat(3)
        + "GET / HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n";
    reading.write_all(four.as_bytes()).unwrap();
    reading
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let started = Instant::now();
    let mut total = 0;
    let mut buffer = vec![0; 64 << 10];
    loop {
        std::thread::sleep(Duration::from_millis(50));
        match reading.read(&mut buffer).unwrap() {
            0 => break,
            n => total += n,
        }
    }
    assert!(started.elapsed() > Duration::from_secs(1));
    assert!(total > 4 << 20, "{total}");
    running.stop();
}

/// The request head's fixed limits (decisions: *Hardening the paths
/// client data takes*, 10), each at the limit and one past it: 100
/// headers are read and 101 are 431; a head of exactly 64KB is read and
/// one byte more is 431; a target of 8KB is read and one byte more is
/// 414. A query's parameters aren't counted: 1,001 of them, more than
/// a form reads unless told to, reach the app. Each refusal is logged
/// naming its limit.
// describes: "tools/request-lifecycle#head-limits"
#[test]
fn a_head_past_its_limits_is_refused_and_logged() {
    let (running, written) = logged(
        |_| {},
        Box::new(Echo {
            pause: Duration::ZERO,
        }),
    );
    let with_headers = |count: usize| {
        // `Host` and `Connection` are two of them.
        let extra: String = (0..count - 2).map(|i| format!("X-H{i}: {i}\r\n")).collect();
        format!("GET / HTTP/1.1\r\nHost: t\r\nConnection: close\r\n{extra}\r\n")
    };
    assert!(exchange(&running, with_headers(100).as_bytes()).starts_with("HTTP/1.1 200"));
    assert!(exchange(&running, with_headers(101).as_bytes()).starts_with("HTTP/1.1 431"));

    let head_of = |size: usize| {
        let start = "GET / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nX-Pad: ";
        let end = "\r\n\r\n";
        format!("{start}{}{end}", "a".repeat(size - start.len() - end.len()))
    };
    assert_eq!(head_of(64 << 10).len(), 65536);
    assert!(exchange(&running, head_of(64 << 10).as_bytes()).starts_with("HTTP/1.1 200"));
    assert!(exchange(&running, head_of((64 << 10) + 1).as_bytes()).starts_with("HTTP/1.1 431"));

    let target_of = |size: usize| {
        format!(
            "GET /{} HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n",
            "a".repeat(size - 1)
        )
    };
    assert!(exchange(&running, target_of(8 << 10).as_bytes()).starts_with("HTTP/1.1 200"));
    let refused = exchange(&running, target_of((8 << 10) + 1).as_bytes());
    assert!(refused.starts_with("HTTP/1.1 414"), "{refused}");
    assert!(refused.ends_with("\r\n\r\nURI Too Long\n"), "{refused}");

    let query_of = |count: usize| {
        let pairs: Vec<String> = (0..count).map(|i| format!("p{i}=1")).collect();
        format!(
            "GET /?{} HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n",
            pairs.join("&")
        )
    };
    let reached = exchange(&running, query_of(1001).as_bytes());
    assert!(reached.starts_with("HTTP/1.1 200"), "{reached}");
    // The handler echoes the target it was given, every parameter in it.
    assert!(reached.contains("\r\n\r\nGET /?p0=1&p1=1&"), "{reached}");
    assert!(reached.ends_with("&p999=1&p1000=1 "), "{reached}");
    running.stop();

    assert_eq!(
        lines_with(
            &written,
            "a request had more than 100 headers, so the server answered 431"
        )
        .len(),
        1,
        "{}",
        written.text()
    );
    assert_eq!(
        lines_with(
            &written,
            "a request's head (its request line and headers) was over 64KB, so the server answered 431"
        )
        .len(),
        1,
        "{}",
        written.text()
    );
    let long = lines_with(&written, " 414 ");
    assert_eq!(long.len(), 1, "{}", written.text());
    // The line's path is cut short.
    assert!(
        long[0].contains(&format!("GET /{}… 414 ", "a".repeat(199))),
        "{}",
        long[0]
    );
    assert!(
        long[0].ends_with("ms: its target is over 8KB"),
        "{}",
        long[0]
    );
    assert!(
        lines_with(&written, " 400 ").is_empty(),
        "{}",
        written.text()
    );
}

/// A malformed request is 400 before the handler sees it, logged with
/// the rule it broke (decisions: *Hardening the paths client data
/// takes*, 4): its nearest good form is answered by the handler.
// describes: "tools/request-lifecycle#malformed-requests"
#[test]
fn a_malformed_request_is_refused_before_the_handler_and_logged() {
    let (running, written) = logged(
        |_| {},
        Box::new(Echo {
            pause: Duration::ZERO,
        }),
    );
    let ask = |head: &[u8]| exchange(&running, &[head, b"\r\nConnection: close\r\n\r\n"].concat());
    for (head, reason) in [
        (
            &b"GET /a%FFb HTTP/1.1\r\nHost: t"[..],
            "its path decodes to bytes that aren't UTF-8",
        ),
        (
            b"GET /a?q=%zz HTTP/1.1\r\nHost: t",
            "its query has a `%` that isn't followed by two hexadecimal digits",
        ),
        (b"GET / HTTP/1.1\r\nX-Other: t", "it has no `Host` header"),
        (
            b"GET / HTTP/1.1\r\nHost: a.example\r\nHost: b.example",
            "it has more than one `Host` header",
        ),
        (
            b"GET / HTTP/1.1\r\nHost: t:-5",
            "its `Host` header, \"t:-5\", isn't a host and port: its port isn't a number from 1 to 65535",
        ),
        (
            b"GET http://t/a HTTP/1.1\r\nHost: t",
            "its target names a host, but the server accepts only a path there: the host goes in the `Host` header",
        ),
        (
            b"GET * HTTP/1.1\r\nHost: t",
            "its target is `*`, which only `OPTIONS` may use, not `GET`",
        ),
        (
            b"GET / HTTP/1.1\r\nHost: t\r\nX-Name: caf\xe9",
            "the value of its `x-name` header isn't UTF-8",
        ),
    ] {
        let response = ask(head);
        assert!(response.starts_with("HTTP/1.1 400"), "{reason}: {response}");
        assert!(
            response.ends_with("\r\n\r\nBad Request\n"),
            "{reason}: {response}"
        );
        let lines = lines_with(&written, reason);
        assert_eq!(lines.len(), 1, "{reason}: {}", written.text());
        assert!(lines[0].contains(" 400 "), "{}", lines[0]);
    }
    for head in [
        &b"GET /caf%C3%A9 HTTP/1.1\r\nHost: t"[..],
        b"GET / HTTP/1.1\r\nHost: [::1]:8080",
        b"OPTIONS * HTTP/1.1\r\nHost: t",
        b"GET / HTTP/1.1\r\nHost: t\r\nX-Name: caf\xc3\xa9",
    ] {
        let response = ask(head);
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    }
    running.stop();
}

/// A `Content-Length` over `limits.body` is 413 before any of the body
/// is read: a client that asked to be told to go on (`Expect:
/// 100-continue`) is told no without being told to send it. One at the
/// limit is told to go on and answered.
// describes: "tools/skate-toml/limits#body"
#[test]
fn a_body_declared_over_the_limit_is_refused_before_it_is_read() {
    let (running, written) = logged(
        |_| {},
        Box::new(Echo {
            pause: Duration::ZERO,
        }),
    );
    let ask = |length: usize| {
        let mut stream = std::net::TcpStream::connect(address(&running)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nExpect: 100-continue\r\nContent-Length: {length}\r\n\r\n"
        )
        .unwrap();
        let mut first = vec![0; 12];
        stream.read_exact(&mut first).unwrap();
        let first = String::from_utf8(first).unwrap();
        if first == "HTTP/1.1 100" {
            stream.write_all("b".repeat(length).as_bytes()).unwrap();
        }
        let mut rest = String::new();
        let _ = stream.read_to_string(&mut rest);
        first + &rest
    };
    let refused = ask(1025);
    assert!(refused.starts_with("HTTP/1.1 413"), "{refused}");
    assert!(!refused.contains("100 Continue"), "{refused}");
    let accepted = ask(1024);
    assert!(accepted.starts_with("HTTP/1.1 100 Continue"), "{accepted}");
    assert!(accepted.contains("HTTP/1.1 200 OK"), "{accepted}");
    assert!(accepted.ends_with(&"b".repeat(1024)), "{accepted}");
    // A body without a length is refused as it passes the limit.
    let chunked = exchange(
        &running,
        format!(
            "POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n401\r\n{}\r\n0\r\n\r\n",
            "c".repeat(1025)
        )
        .as_bytes(),
    );
    assert!(chunked.starts_with("HTTP/1.1 413"), "{chunked}");
    running.stop();
    assert_eq!(lines_with(&written, "413 ").len(), 2, "{}", written.text());
    assert!(lines_with(&written, "413 ")[0].ends_with("ms: the body is over limits.body (1KB)"));
}

/// `limits.bodies`: the space every body takes at once. Two bodies
/// filling it exactly are read; a third, of one byte, is 503 with
/// `Retry-After` and logged; once the first is answered, its space is
/// free again.
// describes: "tools/skate-toml/limits#bodies"
#[test]
fn a_body_that_doesn_t_fit_in_the_bodies_left_is_answered_503() {
    let (running, written) = logged(
        |settings| settings.bodies = 2048,
        Box::new(Echo {
            pause: Duration::ZERO,
        }),
    );
    let open = |length: usize, sent: &str| {
        let mut stream = std::net::TcpStream::connect(address(&running)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n{sent}"
        )
        .unwrap();
        stream
    };
    let finish = |mut stream: std::net::TcpStream, rest: &str| {
        let _ = stream.write_all(rest.as_bytes());
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        response
    };
    // Each holds its space while the rest of its body hasn't come.
    let first = open(1024, "a");
    std::thread::sleep(Duration::from_millis(200));
    let second = open(1024, "b");
    std::thread::sleep(Duration::from_millis(200));
    let third = finish(open(1, ""), "");
    assert!(third.starts_with("HTTP/1.1 503"), "{third}");
    assert!(
        third.to_lowercase().contains("retry-after: 1\r\n"),
        "{third}"
    );
    assert!(finish(first, &"a".repeat(1023)).starts_with("HTTP/1.1 200"));
    let fourth = finish(open(1, ""), "d");
    assert!(fourth.starts_with("HTTP/1.1 200"), "{fourth}");
    assert!(finish(second, &"b".repeat(1023)).starts_with("HTTP/1.1 200"));
    running.stop();
    let full = lines_with(&written, " 503 ");
    assert_eq!(full.len(), 1, "{}", written.text());
    assert!(full[0].contains(" error "), "{}", full[0]);
    assert!(
        full[0].ends_with(
            "ms: the bodies already arriving or waiting fill limits.bodies (2KB), so there's no room for this one's 1B"
        ),
        "{}",
        full[0]
    );
}

/// `limits.minimumUploadPerSecond`, on a clock the test moves: a body
/// is never refused inside the 30-second grace, and past it only once
/// it has averaged under the minimum, so 40KB at 1KB a second may take
/// 40 seconds, not 30. Too slow, it's 408 and logged.
// describes: "tools/skate-toml/limits#minimumUploadPerSecond"
#[test]
fn a_body_arriving_slower_than_the_minimum_is_answered_408() {
    let clock = skate_runtime::ManualClock::new();
    let moved = Arc::clone(&clock);
    let (running, written) = logged(
        move |settings| {
            settings.body = 1 << 20;
            settings.minimum_upload_per_second = 1 << 10;
            settings.clock = skate_runtime::Clock::Manual(moved);
        },
        Box::new(Echo {
            pause: Duration::ZERO,
        }),
    );
    let mut stream = std::net::TcpStream::connect(address(&running)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "POST / HTTP/1.1\r\nHost: t\r\nContent-Length: 100000\r\n\r\n{}",
        "u".repeat(40 << 10)
    )
    .unwrap();
    // 40KB at 1KB a second is on time until 40 seconds in.
    assert!(clock.wait_for_timer(Duration::from_secs(40)));
    clock.advance(Duration::from_secs(30));
    assert!(clock.wait_for_timer(Duration::from_secs(40)));
    std::thread::sleep(Duration::from_millis(100));
    stream.set_nonblocking(true).unwrap();
    let mut byte = [0];
    assert!(stream.read(&mut byte).is_err(), "answered inside its time");
    stream.set_nonblocking(false).unwrap();
    clock.advance(Duration::from_secs(10));
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    assert!(response.starts_with("HTTP/1.1 408"), "{response}");
    assert!(
        response.to_lowercase().contains("connection: close\r\n"),
        "{response}"
    );

    // A small body is given the whole grace.
    let mut small = std::net::TcpStream::connect(address(&running)).unwrap();
    small
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    small
        .write_all(b"POST / HTTP/1.1\r\nHost: t\r\nContent-Length: 10\r\n\r\nsmall")
        .unwrap();
    assert!(clock.wait_for_timer(Duration::from_secs(70)));
    clock.advance(Duration::from_secs(30));
    let mut response = String::new();
    let _ = small.read_to_string(&mut response);
    assert!(response.starts_with("HTTP/1.1 408"), "{response}");
    running.stop();

    let slow = lines_with(&written, " 408 ");
    assert_eq!(slow.len(), 2, "{}", written.text());
    assert!(
        slow[0].ends_with("ms: the body arrived slower than limits.minimumUploadPerSecond (1KB) on average: 40KB in 40s"),
        "{}",
        slow[0]
    );
    assert!(
        slow[1].ends_with("ms: the body arrived slower than limits.minimumUploadPerSecond (1KB) on average: 5B in 30s"),
        "{}",
        slow[1]
    );
}

/// The time a body takes to arrive isn't the request's: with a time
/// limit of one second, a body that takes two to arrive is answered.
// describes: "tools/skate-toml/limits#minimumUploadPerSecond"
#[test]
fn a_body_s_arrival_doesn_t_count_against_the_time_limit() {
    let (running, _) = logged(
        |settings| settings.time = Duration::from_secs(1),
        Box::new(Echo {
            pause: Duration::ZERO,
        }),
    );
    let mut stream = std::net::TcpStream::connect(address(&running)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(
            b"POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nContent-Length: 4\r\n\r\nsl",
        )
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    stream.write_all(b"ow").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("POST / slow"), "{response}");
    running.stop();
}
