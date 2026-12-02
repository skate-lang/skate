//! A WebSocket client written frame by frame, for the tests that speak
//! to a real server: `websocket.rs`, and the counts in `daemon.rs`. It
//! sends what a browser would, masked, and reads what the server sends
//! as it arrives, so a case can tell which frame came first and when.
//! Beside it, [`Stream`] reads an event stream's body as it arrives, for
//! `event_stream.rs`.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Where a test's server listens: a Unix socket in the test's own
/// temporary directory, which no other test can take, as a free TCP
/// port picked ahead of the server can be.
pub fn socket_in(dir: &Path) -> PathBuf {
    dir.join("app.sock")
}

/// `skate.toml`'s `address` for the server listening on `socket`.
pub fn address(socket: &Path) -> String {
    format!("unix:{}", socket.display())
}

/// Lets a read on `stream` wait up to `wait`. macOS refuses the option
/// on a Unix socket whose peer has closed (`EINVAL`), where TCP takes
/// it; what the peer sent before it closed is still read, then its end,
/// so that refusal is no loss.
pub fn wait_up_to(stream: &UnixStream, wait: Duration) {
    if let Err(error) = stream.set_read_timeout(Some(wait)) {
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{error}");
    }
}

/// RFC 6455 §1.3's sample key, and the accept key it gives.
pub const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
pub const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

pub const CONTINUATION: u8 = 0x0;
pub const TEXT: u8 = 0x1;
pub const BINARY: u8 = 0x2;
pub const CLOSE: u8 = 0x8;
pub const PING: u8 = 0x9;
pub const PONG: u8 = 0xa;

pub const MASK: [u8; 4] = [0x37, 0xfa, 0x21, 0x3d];

pub fn handshake(path: &str, extra: &str) -> String {
    format!(
        "GET {path} HTTP/1.1\r\nHost: app.example.com\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n{extra}\r\n"
    )
}

/// Sends `request` to the server on `socket` and reads the response's
/// head.
pub fn ask(socket: &Path, request: &str) -> (UnixStream, String) {
    let mut stream = UnixStream::connect(socket).unwrap();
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
pub struct Frame {
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// A client written frame by frame.
pub struct Client {
    pub stream: UnixStream,
    /// The 101's head.
    pub head: String,
}

impl Client {
    pub fn send(&mut self, opcode: u8, payload: &[u8]) {
        self.send_frame(opcode, payload, true);
    }

    /// One frame of a message: `last` is the frame's FIN bit, so a
    /// message in pieces is its opcode with `last` false, then
    /// [`CONTINUATION`]s, the final one `last`.
    pub fn send_frame(&mut self, opcode: u8, payload: &[u8], last: bool) {
        self.try_send_frame(opcode, payload, last).unwrap();
    }

    pub fn try_send_frame(
        &mut self,
        opcode: u8,
        payload: &[u8],
        last: bool,
    ) -> std::io::Result<()> {
        let mut out = vec![if last { 0x80 } else { 0 } | opcode];
        match payload.len() {
            n if n < 126 => out.push(0x80 | n as u8),
            n if n <= usize::from(u16::MAX) => {
                out.push(0x80 | 126);
                out.extend((n as u16).to_be_bytes());
            }
            n => {
                out.push(0x80 | 127);
                out.extend((n as u64).to_be_bytes());
            }
        }
        out.extend(MASK);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ MASK[i % 4]));
        self.stream.write_all(&out)
    }

    pub fn text(&mut self, text: &str) {
        self.send(TEXT, text.as_bytes());
    }

    /// Sends a close, or answers the server's. A server that sent its
    /// close and hung up is gone by the time the answer is written,
    /// which a Unix socket says at once, where TCP says nothing; that's
    /// the end the close was for, so it's no failure.
    pub fn close(&mut self, code: u16, reason: &str) {
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend(reason.as_bytes());
        if let Err(error) = self.try_send_frame(CLOSE, &payload, true) {
            assert!(
                matches!(
                    error.kind(),
                    // macOS also says the socket isn't connected when
                    // the server hung up first.
                    ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::NotConnected
                ),
                "{error}"
            );
        }
    }

    /// The next frame, waiting up to `wait`.
    pub fn frame_within(&mut self, wait: Duration) -> Option<Frame> {
        wait_up_to(&self.stream, wait);
        let mut head = [0u8; 2];
        match self.stream.read(&mut head[..1]) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return None;
            }
            Err(error) => panic!("{error}"),
        }
        wait_up_to(&self.stream, Duration::from_secs(5));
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
        let mut payload = vec![0; length];
        self.stream.read_exact(&mut payload).unwrap();
        Some(Frame {
            opcode: head[0] & 0x0f,
            payload,
        })
    }

    pub fn frame(&mut self) -> Frame {
        self.frame_within(Duration::from_secs(5))
            .expect("a frame within five seconds")
    }

    /// The next message's text.
    pub fn read(&mut self) -> String {
        let frame = self.frame();
        assert_eq!(frame.opcode, TEXT, "{frame:?}");
        String::from_utf8(frame.payload).unwrap()
    }

    /// The next message's bytes, sent as binary.
    pub fn read_bytes(&mut self) -> Vec<u8> {
        let frame = self.frame();
        assert_eq!(frame.opcode, BINARY, "{frame:?}");
        frame.payload
    }

    /// The close the server sent next, with no message before it.
    pub fn closed(&mut self) -> (u16, String) {
        let frame = self.frame();
        assert_eq!(frame.opcode, CLOSE, "{frame:?}");
        let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
        (
            code,
            String::from_utf8(frame.payload[2..].to_vec()).unwrap(),
        )
    }

    /// The 101's header, by its lower-case name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (n, v) = line.split_once(": ")?;
            n.eq_ignore_ascii_case(name).then_some(v)
        })
    }
}

impl Client {
    /// Opens a WebSocket on `path` on the server on `socket`, with
    /// `extra` headers, expecting a 101.
    pub fn connect(socket: &Path, path: &str, extra: &str) -> Client {
        let (stream, head) = ask(socket, &handshake(path, extra));
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        Client { stream, head }
    }
}

/// An event stream's request, as a browser's `EventSource` sends it.
pub fn opening(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: app.example.com\r\nAccept: text/event-stream\r\n\r\n")
}

/// An event stream read as it arrives: its chunked body, decoded, and
/// taken a block at a time, each block exactly as it was written.
pub struct Stream {
    pub stream: UnixStream,
    /// The 200's head.
    pub head: String,
    /// Read from the socket, not yet a whole chunk.
    raw: Vec<u8>,
    /// The body so far, not yet taken.
    body: String,
    /// The body's last chunk has come, or the socket closed.
    pub ended: bool,
}

impl Stream {
    /// Opens an event stream on `path` on the server on `socket`,
    /// expecting a 200.
    pub fn open(socket: &Path, path: &str) -> Stream {
        let (stream, head) = ask(socket, &opening(path));
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        Stream {
            stream,
            head,
            raw: Vec::new(),
            body: String::new(),
            ended: false,
        }
    }

    /// Reads what arrives within `wait`, and decodes whole chunks.
    /// Returns whether anything arrived.
    pub fn fill(&mut self, wait: Duration) -> bool {
        if self.ended {
            return false;
        }
        wait_up_to(&self.stream, wait);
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

    /// The next block, up to and with the blank line that ends it:
    /// `data: a\n\n`, waiting up to ten seconds.
    pub fn block(&mut self) -> String {
        let started = Instant::now();
        loop {
            if let Some(at) = self.body.find("\n\n") {
                return self.body.drain(..at + 2).collect();
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "no whole block within ten seconds: {:?}",
                self.body
            );
            self.fill(Duration::from_millis(100));
        }
    }

    /// The next block that's an event, past the `retry:` and any comment
    /// line: `data: a\n\n`.
    pub fn event(&mut self) -> String {
        loop {
            let block = self.block();
            if block.starts_with("data:") {
                return block;
            }
        }
    }

    /// Whether nothing arrives for `wait`.
    pub fn quiet_for(&mut self, wait: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < wait {
            if self.fill(Duration::from_millis(20)) {
                return false;
            }
        }
        self.body.is_empty()
    }

    /// Reads until the body ends, within twenty seconds, and gives what
    /// came before the end, and when it ended.
    pub fn end(&mut self) -> (String, Instant) {
        let started = Instant::now();
        while !self.ended {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the stream didn't end: {:?}",
                self.body
            );
            self.fill(Duration::from_millis(50));
        }
        (std::mem::take(&mut self.body), Instant::now())
    }
}
