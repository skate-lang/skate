//! What reading a request's body costs in memory (decisions:
//! *Hardening the paths client data takes*, 2). A body is read into one
//! buffer, sized from its `Content-Length` or doubling as a body without
//! one arrives, and handed to the handler without a copy: an 8MB body
//! of one-byte chunks once took about 308MB, a handle per chunk and
//! three copies.
//!
//! The process's resident memory is read with `ps` while the body
//! arrives, which the workspace's ban on `unsafe` leaves as the way to
//! see it: a sample can miss a peak between two, so a bound that fails
//! is certain, and one that passes is close.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use skate_config::{Address, QueueSettings, ServerSettings, Workers};
use skate_runtime::{Bound, Current, Handler, Reply, Request, Response, Settings, serve};

/// This process's resident memory, in bytes.
fn resident() -> usize {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps runs");
    let kilobytes: usize = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("ps prints the resident size in kilobytes");
    kilobytes << 10
}

/// Answers with the length of the body it was given.
struct Length;

impl Handler for Length {
    fn handle(&self, request: Request, mut reply: Reply) {
        reply.send(Response::text(200, request.body.len().to_string()));
    }
}

const BODY: usize = 8 << 20;

/// What the process may hold beyond the body's buffers: the client's
/// writes, the server's read buffers, and the allocator's own (on Linux
/// an 8MB body of known length once peaked 16KB past 2MB of slack). A
/// second copy of the body is 8MB, so the bounds still tell one from it.
const SLACK: usize = 4 << 20;

/// Serves [`Length`] with a body limit of 8MB, returning where.
fn start() -> (std::net::SocketAddr, tokio::sync::oneshot::Sender<()>) {
    let settings = Settings {
        server: ServerSettings {
            address: Address::Tcp("127.0.0.1:0".into()),
            workers: Workers::Fixed(1),
            queue: QueueSettings {
                capacity: 4,
                wait: Duration::from_secs(5),
            },
            connections: skate_config::ConnectionSettings {
                maximum: 16,
                stall: Duration::from_secs(30),
            },
            shutdown_timeout: Duration::from_secs(5),
        },
        time: Duration::from_secs(30),
        body: BODY as u64,
        bodies: 256 << 20,
        minimum_upload_per_second: 8 << 10,
        websockets: skate_config::Config::default().profiles[0].websockets,
        event_streams: skate_config::Config::default().profiles[0].event_streams,
        clock: skate_runtime::Clock::System,
        log: Arc::new(skate_log::Log::stderr(skate_log::Level::Error)),
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (ready, bound) = mpsc::channel();
    std::thread::spawn(move || {
        serve(
            settings,
            Current::new(Box::new(Length)),
            move || async move {
                let _ = stopped.await;
            },
            |bound| ready.send(bound.clone()).unwrap(),
        )
        .unwrap();
    });
    match bound.recv_timeout(Duration::from_secs(5)).unwrap() {
        Bound::Tcp(address) => (address, stop),
        Bound::Unix(_) => unreachable!("a TCP server"),
    }
}

/// Sends a request whose head is `head` and whose body `write` writes,
/// and returns the response and the most resident memory the process
/// held more than before it was sent. A first request warms the server
/// up, so its threads' own memory is in the count before.
fn measure(head: &str, write: impl FnOnce(&mut std::net::TcpStream)) -> (String, usize) {
    let (address, stop) = start();
    let ask = |head: &str, write: &mut dyn FnMut(&mut std::net::TcpStream)| {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        write(&mut stream);
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    };
    ask(
        "POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nContent-Length: 1\r\n\r\nx",
        &mut |_| {},
    );
    let before = resident();
    let done = Arc::new(AtomicBool::new(false));
    let watching = Arc::clone(&done);
    let sampler = std::thread::spawn(move || {
        let mut most = 0;
        while !watching.load(Ordering::Relaxed) {
            most = most.max(resident());
            std::thread::sleep(Duration::from_millis(1));
        }
        most.max(resident())
    });
    let mut write = Some(write);
    let response = ask(head, &mut |stream| {
        if let Some(write) = write.take() {
            write(stream);
        }
    });
    done.store(true, Ordering::Relaxed);
    let peak = sampler.join().unwrap().saturating_sub(before);
    let _ = stop.send(());
    (response, peak)
}

/// 8MB of one-byte chunks: the buffer doubles to 8MB, so at most 4MB and
/// 8MB are held at once as it moves. Another copy of the body would be
/// 8MB more.
#[test]
fn a_body_of_one_byte_chunks_is_held_once() {
    let (response, peak) = measure(
        "POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n",
        |stream| {
            let batch = "1\r\nx\r\n".repeat(8192);
            for _ in 0..BODY / 8192 {
                stream.write_all(batch.as_bytes()).unwrap();
            }
            stream.write_all(b"0\r\n\r\n").unwrap();
        },
    );
    assert!(response.ends_with("\r\n\r\n8388608"), "{response}");
    assert!(peak < BODY + BODY / 2 + SLACK, "peaked at {}KB", peak >> 10);
}

/// 8MB with a `Content-Length`: one buffer of exactly that size, never
/// moved.
#[test]
fn a_body_of_known_length_is_held_once() {
    let (response, peak) = measure(
        &format!(
            "POST / HTTP/1.1\r\nHost: t\r\nConnection: close\r\nContent-Length: {BODY}\r\n\r\n"
        ),
        |stream| {
            let batch = vec![b'x'; 64 << 10];
            for _ in 0..BODY / batch.len() {
                stream.write_all(&batch).unwrap();
            }
        },
    );
    assert!(response.ends_with("\r\n\r\n8388608"), "{response}");
    assert!(peak < BODY + SLACK, "peaked at {}KB", peak >> 10);
}
