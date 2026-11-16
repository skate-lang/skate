//! The server in-process, with a handler that answers after a pause:
//! concurrency, the queue's 503s, limits, Unix sockets and shutdown.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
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
    let settings = Settings {
        server: ServerSettings {
            address,
            workers,
            queue,
            shutdown_timeout: Duration::from_secs(5),
        },
        time: Duration::from_secs(5),
        body: 1024,
        log: Arc::new(skate_log::Log::stderr(skate_log::Level::Info)),
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (ready, bound) = mpsc::channel();
    let current = Current::new(Box::new(Echo { pause }));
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
