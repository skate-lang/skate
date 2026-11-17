//! WebSockets (RFC 6455): the opening handshake, and the task that holds
//! an accepted connection on the I/O threads (decisions: *WebSockets and
//! pub/sub*, 1, 13 to 17).
//!
//! The task owns the socket. It reads frames with `tungstenite`'s
//! framing (masking, fragments, UTF-8, close rules and size limits; its
//! own handshake and its SHA-1 aren't built), answers pings, pings a
//! silent client and closes one that stays silent, hands each message to
//! the handler as an [`Event`] and reads nothing more until that event's
//! run has ended, and writes what's sent to the connection. The server
//! closes for itself with 1002 (a frame the protocol forbids), 1007 (text
//! that isn't UTF-8), 1009 (over `websockets.message`), 1011 (a failed
//! event) and 1013 (past `websockets.buffer`, or no room in the queue),
//! and 1001 when it shuts down. `permessage-deflate` is never offered.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use skate_hub::{ConnectionId, Hub, Outbound, Outgoing};
use skate_log::{Entry, Level, Reference};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::oneshot;
use tungstenite::Message;
use tungstenite::error::{CapacityError, Error};
use tungstenite::protocol::frame::CloseFrame;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{Role, WebSocketConfig, WebSocketContext};

use crate::pool::{EventJob, Pool};
use crate::{Event, EventKind, GRACE, Handler, Held, Outcome, Response, Settings};

/// The RFC's GUID, which the accept key is made with.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// How long a close the server sends waits for the client's.
pub const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// How much is read from the socket at a time while a client is
/// sending more than fits in one read.
const READ_BUFFER: usize = 4096;

/// How much is read at a time otherwise, and what tungstenite keeps to
/// frame into: most connections are idle most of the time, and what
/// each keeps waiting is what an idle one costs (measured: 11 KB a
/// connection with 4 KB for both, 4 KB with this).
const IDLE_BUFFER: usize = 512;

/// What an idle connection takes, about, for the startup line's figure:
/// the socket, its task, its buffers and its place in the hub. Measured
/// at 4.1 KB of resident memory a connection, 5,000 of them idle on
/// macOS, rounded up for what the system keeps for each socket.
pub const IDLE: u64 = 6 << 10;

/// The `Sec-WebSocket-Accept` for a client's `Sec-WebSocket-Key`: the
/// SHA-1 of the key and the RFC's GUID, in base64.
pub fn accept_key(key: &str) -> String {
    let digest = aws_lc_rs::digest::digest(
        &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}{GUID}").as_bytes(),
    );
    BASE64.encode(digest.as_ref())
}

/// Why a request isn't an opening handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not a `GET`.
    Method,
    /// No `Upgrade: websocket`.
    Upgrade,
    /// `Connection` doesn't list `upgrade`.
    Connection,
    /// No `Sec-WebSocket-Version: 13`.
    Version,
    /// No `Sec-WebSocket-Key`, or one that isn't 16 bytes in base64.
    Key,
}

impl Refusal {
    /// What the log says was missing.
    fn reason(self) -> &'static str {
        match self {
            Refusal::Method => "a WebSocket handshake is a GET",
            Refusal::Upgrade => "it has no `Upgrade: websocket`",
            Refusal::Connection => "its `Connection` doesn't list `upgrade`",
            Refusal::Version => "it has no `Sec-WebSocket-Version: 13`",
            Refusal::Key => "its `Sec-WebSocket-Key` isn't 16 bytes in base64",
        }
    }
}

/// Checks that a request opens a WebSocket (RFC 6455 §4.2.1), returning
/// its key: a `GET` with `Upgrade: websocket`, a `Connection` that lists
/// `upgrade`, `Sec-WebSocket-Version: 13`, and a `Sec-WebSocket-Key` of
/// 16 bytes in base64. Header names are lower case, as they arrive.
pub fn handshake(method: &str, headers: &[(String, String)]) -> Result<String, Refusal> {
    fn values<'a>(
        headers: &'a [(String, String)],
        name: &'a str,
    ) -> impl Iterator<Item = &'a str> + 'a {
        headers
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, value)| value.as_str())
    }
    let header = |name: &'static str| values(headers, name);
    let lists = |name: &'static str, token: &str| {
        header(name)
            .flat_map(|value| value.split(','))
            .any(|item| item.trim().eq_ignore_ascii_case(token))
    };
    if method != "GET" {
        return Err(Refusal::Method);
    }
    if !lists("upgrade", "websocket") {
        return Err(Refusal::Upgrade);
    }
    if !lists("connection", "upgrade") {
        return Err(Refusal::Connection);
    }
    if !header("sec-websocket-version").any(|v| v.trim() == "13") {
        return Err(Refusal::Version);
    }
    let key = header("sec-websocket-key").next().map(str::trim);
    match key {
        Some(key) if BASE64.decode(key).is_ok_and(|bytes| bytes.len() == 16) => Ok(key.to_string()),
        _ => Err(Refusal::Key),
    }
}

/// The answer to a request a handler meant to hold that isn't a
/// handshake the server can accept.
pub(crate) fn upgrade_required(refusal: Refusal) -> (Response, &'static str) {
    let mut response = Response::text(
        426,
        "Upgrade Required: this is a WebSocket, opened with a GET carrying `Upgrade: websocket`, `Connection: Upgrade`, `Sec-WebSocket-Version: 13` and a `Sec-WebSocket-Key`\n",
    );
    response
        .headers
        .push(("upgrade".to_string(), "websocket".to_string()));
    response
        .headers
        .push(("sec-websocket-version".to_string(), "13".to_string()));
    (response, refusal.reason())
}

/// A connection the server has accepted and answered 101.
pub(crate) struct Accepted {
    pub id: ConnectionId,
    pub outbound: Arc<Outbound>,
    pub reference: Reference,
    /// The handshake's request line, for the log: `GET /chat`.
    pub line: String,
    /// The handler that accepted it, which its events run on.
    pub handler: Arc<Box<dyn Handler>>,
    pub held: Held,
}

/// The socket as tungstenite sees it: what has been read from the
/// socket and not yet framed, and what is framed and not yet written. It
/// never waits: with nothing to read it says `WouldBlock`, and writing
/// adds to what the task writes out.
#[derive(Default)]
struct Wire {
    incoming: Vec<u8>,
    read: usize,
    outgoing: Vec<u8>,
    written: usize,
}

impl Read for Wire {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = &self.incoming[self.read..];
        if left.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let n = left.len().min(buffer.len());
        buffer[..n].copy_from_slice(&left[..n]);
        self.read += n;
        Ok(n)
    }
}

impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.outgoing.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Wire {
    fn unread(&self) -> bool {
        self.read < self.incoming.len()
    }

    fn unwritten(&self) -> &[u8] {
        &self.outgoing[self.written..]
    }
}

/// Where a connection is in its life.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Open,
    /// The server has sent a close, at `since`, and waits for the
    /// client's (or, after a failure, for it to go) until `CLOSE_WAIT`
    /// has passed.
    Closing {
        since: Duration,
        failed: bool,
    },
    /// Writing what's left, then done.
    Ending,
}

/// An event handed to a worker, not yet answered.
struct Pending {
    reply: oneshot::Receiver<Outcome>,
    /// When to give up on it: the queue's wait, the time limit and grace.
    patience: tokio::time::Instant,
    abandoned: Arc<AtomicBool>,
}

struct Connection {
    accepted: Accepted,
    pool: Arc<Pool>,
    settings: Arc<Settings>,
    ws: WebSocketContext,
    wire: Wire,
    phase: Phase,
    /// What the last event left, for the next.
    held: Held,
    pending: Option<Pending>,
    /// The `Closed` event's code and reason, once known.
    ended: Option<(u16, String)>,
    /// When the client was last heard from, by the connection's clock.
    heard: Duration,
    pinged: bool,
    /// Messages were taken from the queue and are being written.
    taking: bool,
    /// The client has closed its side of the socket.
    eof: bool,
    /// The last read filled what it was given: the client is sending
    /// more than a small read holds.
    busy: bool,
    /// The server has closed its side, after a failure's close.
    shut: bool,
    started: Instant,
}

/// Holds an accepted connection until it ends, then gives up its place
/// in `hub`.
pub(crate) async fn hold<S>(
    io: S,
    accepted: Accepted,
    pool: Arc<Pool>,
    settings: Arc<Settings>,
    hub: Arc<Hub>,
) where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let id = accepted.id;
    let limit = usize::try_from(settings.websockets.message).unwrap_or(usize::MAX);
    let config = WebSocketConfig::default()
        .read_buffer_size(IDLE_BUFFER)
        .write_buffer_size(0)
        .max_message_size(Some(limit))
        .max_frame_size(Some(limit));
    let held = Arc::clone(&accepted.held);
    let mut connection = Connection {
        accepted,
        pool,
        ws: WebSocketContext::new(Role::Server, Some(config)),
        wire: Wire::default(),
        phase: Phase::Open,
        held,
        pending: None,
        ended: None,
        heard: settings.clock.now(),
        pinged: false,
        taking: false,
        eof: false,
        busy: false,
        shut: false,
        started: Instant::now(),
        settings,
    };
    let (reader, writer) = tokio::io::split(io);
    connection.run(reader, writer).await;
    hub.remove(id);
}

/// The outcome of the event in flight, if there is one; never, if not.
async fn outcome(pending: &mut Option<Pending>) -> Outcome {
    match pending {
        Some(pending) => (&mut pending.reply).await.unwrap_or(Outcome::Failed),
        None => std::future::pending().await,
    }
}

impl Connection {
    async fn run<R, W>(&mut self, mut reader: R, mut writer: W)
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut next = Some(EventKind::Opened);
        loop {
            if let Some(kind) = next.take() {
                self.pending = self.submit(kind).await;
            }
            next = self.step();
            if next.is_some() {
                continue;
            }
            if self.phase == Phase::Ending && self.wire.unwritten().is_empty() {
                break;
            }
            if matches!(self.phase, Phase::Closing { failed: true, .. })
                && self.wire.unwritten().is_empty()
                && !self.shut
            {
                // A failure's close is out, and nothing the client sends
                // after it can be framed: this side is closed, so a
                // client that follows the protocol closes its own at
                // once, and what it sends meanwhile is dropped.
                let _ = writer.shutdown().await;
                self.shut = true;
            }
            let clock = self.settings.clock.clone();
            let due = self.due();
            let outbound = Arc::clone(&self.accepted.outbound);
            let reading = self.reading();
            let writing = !self.wire.unwritten().is_empty();
            let taking = self.phase == Phase::Open;
            let patience = self.pending.as_ref().map(|pending| pending.patience);
            let room = self.wire.incoming.capacity() - self.wire.incoming.len();
            let Wire {
                incoming,
                outgoing,
                written,
                ..
            } = &mut self.wire;
            tokio::select! {
                read = reader.read_buf(incoming), if reading => match read {
                    Ok(0) => self.eof = true,
                    Ok(n) => {
                        self.heard = self.settings.clock.now();
                        self.pinged = false;
                        self.busy = n >= room;
                    }
                    Err(_) => self.gone(),
                },
                wrote = writer.write(&outgoing[*written..]), if writing => match wrote {
                    Ok(0) | Err(_) => self.gone(),
                    Ok(n) => self.wrote(n),
                },
                () = outbound.changed(), if taking => {}
                outcome = outcome(&mut self.pending) => {
                    self.pending = None;
                    self.answered(outcome);
                }
                () = tokio::time::sleep_until(patience.unwrap_or_else(tokio::time::Instant::now)), if patience.is_some() => {
                    self.stuck();
                }
                () = clock.sleep_until(due) => self.timer(),
            }
        }
        let _ = writer.shutdown().await;
        drop(writer);
        drop(reader);
        // An event still running finishes before `Closed` runs: one
        // connection's events run one at a time, in order.
        if let Some(pending) = self.pending.take()
            && let Ok(Ok(Outcome::Continue(held))) =
                tokio::time::timeout_at(pending.patience, pending.reply).await
        {
            self.held = held;
        }
        let (code, reason) = self.ended.take().unwrap_or((1006, String::new()));
        if let Some(pending) = self.submit(EventKind::Closed { code, reason }).await {
            let _ = tokio::time::timeout_at(pending.patience, pending.reply).await;
        }
    }

    /// Whether to read more from the socket: only once what was read has
    /// been framed, and not while an event runs (a client sending fast
    /// waits on its TCP window rather than filling the server's memory).
    fn reading(&self) -> bool {
        !self.eof && !self.wire.unread() && self.pending.is_none() && self.phase != Phase::Ending
    }

    /// The work there is without waiting: framing what's been read,
    /// taking what's been sent, ending a connection whose client went.
    /// Returns a message for the handler, if one has arrived.
    fn step(&mut self) -> Option<EventKind> {
        if !self.wire.unread() {
            let want = if self.busy { READ_BUFFER } else { IDLE_BUFFER };
            self.wire.incoming.clear();
            self.wire.incoming.shrink_to(want);
            self.wire.incoming.reserve_exact(want);
            self.wire.read = 0;
        }
        let event = match self.phase {
            Phase::Open if self.pending.is_none() => self.frames(),
            Phase::Closing { failed: false, .. } => self.frames(),
            Phase::Closing { failed: true, .. } => {
                // Nothing after a failure can be framed reliably: it's
                // read and dropped until the client goes.
                self.wire.read = self.wire.incoming.len();
                None
            }
            _ => None,
        };
        if event.is_some() {
            return event;
        }
        if self.phase == Phase::Open {
            self.take();
        }
        if self.eof && !self.wire.unread() && self.phase != Phase::Ending {
            // The client went, without a close or after the server's:
            // what it sent last has been framed.
            self.gone();
        }
        None
    }

    /// Frames what has been read, until a message for the handler or
    /// nothing more.
    fn frames(&mut self) -> Option<EventKind> {
        loop {
            match self.ws.read(&mut self.wire) {
                Ok(Message::Text(text)) if self.phase == Phase::Open => {
                    return Some(EventKind::Text(text.as_str().to_string()));
                }
                Ok(Message::Binary(data)) if self.phase == Phase::Open => {
                    return Some(EventKind::Binary(data.to_vec()));
                }
                // A message after the server's close isn't the handler's,
                // and a ping's pong is written by the next read.
                Ok(
                    Message::Text(_)
                    | Message::Binary(_)
                    | Message::Ping(_)
                    | Message::Pong(_)
                    | Message::Frame(_),
                ) => {}
                Ok(Message::Close(frame)) => {
                    if self.ended.is_none() {
                        self.ended = Some(match frame {
                            Some(frame) => {
                                (u16::from(frame.code), frame.reason.as_str().to_string())
                            }
                            None => (1005, String::new()),
                        });
                    }
                    // The client's close is echoed (or, after the
                    // server's, answers it), and the connection is done.
                    let _ = self.ws.flush(&mut self.wire);
                    self.phase = Phase::Ending;
                    return None;
                }
                Err(Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {
                    let _ = self.ws.flush(&mut self.wire);
                    return None;
                }
                Err(Error::ConnectionClosed | Error::AlreadyClosed) => {
                    self.phase = Phase::Ending;
                    return None;
                }
                Err(error) => {
                    self.failed(&error);
                    return None;
                }
            }
        }
    }

    /// The client broke the protocol, or a limit: the connection fails,
    /// with the close code that says which.
    fn failed(&mut self, error: &Error) {
        let (code, reason, why) = match error {
            Error::Capacity(CapacityError::MessageTooLong { .. }) => (
                1009,
                "message too big",
                format!(
                    "a message was over websockets.message ({})",
                    skate_config::show_size(self.settings.websockets.message)
                ),
            ),
            Error::Utf8(_) => (
                1007,
                "text that isn't UTF-8",
                "a text message wasn't UTF-8".to_string(),
            ),
            other => (
                1002,
                "protocol error",
                format!("the client broke the WebSocket protocol: {other}"),
            ),
        };
        if let Phase::Closing { since, .. } = self.phase {
            // Broken while the server waited for its close's answer.
            self.phase = Phase::Closing {
                since,
                failed: true,
            };
            return;
        }
        self.log(Level::Warning, code, &why);
        self.close(code, reason, true);
    }

    /// Sends a close, and waits for the client's; after a failure, only
    /// for the client to go.
    fn close(&mut self, code: u16, reason: &str, failed: bool) {
        if self.phase != Phase::Open {
            return;
        }
        if self.ended.is_none() {
            self.ended = Some((code, reason.to_string()));
        }
        let frame = CloseFrame {
            code: CloseCode::from(code),
            reason: reason.into(),
        };
        let _ = self.ws.close(&mut self.wire, Some(frame));
        self.phase = Phase::Closing {
            since: self.settings.clock.now(),
            failed,
        };
    }

    /// The connection has gone from under the server, or is given up
    /// on: nothing more is written.
    fn gone(&mut self) {
        if self.ended.is_none() {
            self.ended = Some((1006, String::new()));
        }
        self.phase = Phase::Ending;
        self.wire.outgoing.clear();
        self.wire.written = 0;
        self.eof = true;
    }

    fn wrote(&mut self, n: usize) {
        self.wire.written += n;
        if self.wire.written < self.wire.outgoing.len() {
            return;
        }
        self.wire.outgoing.clear();
        self.wire.written = 0;
        // A burst doesn't stay with the connection once it's gone out.
        self.wire.outgoing.shrink_to(IDLE_BUFFER);
        if self.taking {
            self.taking = false;
            self.accepted.outbound.written();
        }
    }

    /// Takes what was sent to the connection, and a close asked for after
    /// it, to write.
    fn take(&mut self) {
        let taken = self.accepted.outbound.take();
        if !taken.messages.is_empty() {
            self.taking = true;
        }
        for message in taken.messages {
            let message = match message {
                Outgoing::Text(text) => Message::text(text),
                Outgoing::Binary(data) => Message::binary(data),
            };
            let _ = self.ws.write(&mut self.wire, message);
        }
        let _ = self.ws.flush(&mut self.wire);
        if let Some(close) = taken.close {
            if close.overflowed {
                let why = format!(
                    "the client fell more than websockets.buffer ({}) behind",
                    skate_config::show_size(self.settings.websockets.buffer)
                );
                self.log(Level::Warning, close.code, &why);
            }
            self.close(close.code, &close.reason, false);
        }
    }

    /// When the clock next matters: a ping due, a silent client given
    /// up on, or a close waited for long enough.
    fn due(&self) -> Duration {
        let ping = self.settings.websockets.ping;
        match self.phase {
            Phase::Closing { since, .. } => since + CLOSE_WAIT,
            _ if self.pinged => self.heard + ping * 2,
            _ => self.heard + ping,
        }
    }

    fn timer(&mut self) {
        let now = self.settings.clock.now();
        if now < self.due() {
            return;
        }
        match self.phase {
            // The client didn't answer the close in time.
            Phase::Closing { .. } => self.gone(),
            Phase::Open if !self.pinged => {
                let _ = self
                    .ws
                    .write(&mut self.wire, Message::Ping(Default::default()));
                let _ = self.ws.flush(&mut self.wire);
                self.pinged = true;
            }
            // Silent for twice `ping`: taken to be gone, unless it's the
            // server keeping it waiting.
            Phase::Open if self.pending.is_none() => self.gone(),
            Phase::Open => self.heard = now,
            Phase::Ending => {}
        }
    }

    /// Hands an event to the pool, retrying for the queue's wait while
    /// it's full, and reading nothing meanwhile, so a client waits on its
    /// TCP window. With no room by then, the connection is closed 1013.
    async fn submit(&mut self, kind: EventKind) -> Option<Pending> {
        let closing = matches!(kind, EventKind::Closed { .. });
        let (sender, reply) = oneshot::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let event = Event {
            connection: self.accepted.id,
            reference: self.accepted.reference.clone(),
            outbound: Arc::clone(&self.accepted.outbound),
            kind,
            held: Arc::clone(&self.held),
        };
        let mut job = EventJob {
            event,
            handler: Arc::clone(&self.accepted.handler),
            reply: sender,
            abandoned: Arc::clone(&abandoned),
        };
        let wait = self.settings.server.queue.wait;
        let started = Instant::now();
        loop {
            match self.pool.submit_event(job) {
                Ok(()) => break,
                Err(_) if self.pool.stopped() => return None,
                Err(back) if started.elapsed() < wait => {
                    job = *back;
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(_) => {
                    let why = format!(
                        "no event could be queued for {}, server.queue.wait: the queue is full (server.queue.capacity {})",
                        skate_config::show_duration(wait),
                        self.settings.server.queue.capacity
                    );
                    if !closing {
                        self.log(Level::Error, 1013, &why);
                        self.close(1013, "", false);
                    }
                    return None;
                }
            }
        }
        let patience = wait + self.settings.time + GRACE;
        Some(Pending {
            reply,
            patience: tokio::time::Instant::now() + patience,
            abandoned,
        })
    }

    /// An event's run has ended.
    fn answered(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Continue(held) => self.held = held,
            Outcome::Failed => {
                self.log(Level::Error, 1011, "an event's run failed");
                self.close(1011, "", false);
            }
        }
    }

    /// An event ran past its time limit and grace, in a native that
    /// doesn't return: its worker is replaced, and the connection closed.
    fn stuck(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.abandoned.store(true, Ordering::SeqCst);
            self.pool.replace_stuck();
        }
        self.log(
            Level::Error,
            1011,
            "an event ran past its time limit and didn't stop; replacing its worker",
        );
        self.close(1011, "", false);
    }

    /// The line for a close the server chose, always written, as the app
    /// can't see it: `GET /chat closed 1009 after 4s: a message was over
    /// websockets.message (64KB)`.
    fn log(&self, level: Level, code: u16, why: &str) {
        let message = format!(
            "{} closed {code} after {}: {why}",
            self.accepted.line,
            age(self.started.elapsed())
        );
        self.settings
            .log
            .write(&Entry::new(level, &message).reference(&self.accepted.reference));
    }
}

/// How long a connection was open, roughly: `850ms`, `4s`, `12m31s`,
/// `3h5m`.
fn age(age: Duration) -> String {
    let seconds = age.as_secs();
    match seconds {
        0 => format!("{}ms", age.as_millis()),
        1..60 => format!("{seconds}s"),
        60..3600 => format!("{}m{}s", seconds / 60, seconds % 60),
        _ => format!("{}h{}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// The startup line: how many connections, and the most and the least
/// they take: `websockets: up to 1024, at most 278MB (6MB when idle)`.
pub fn summary(websockets: &skate_config::WebSocketSettings) -> String {
    let maximum = websockets.maximum as u64;
    let worst = maximum.saturating_mul(IDLE + websockets.state + websockets.buffer);
    format!(
        "websockets: up to {}, at most {} ({} when idle)",
        websockets.maximum,
        megabytes(worst),
        megabytes(maximum.saturating_mul(IDLE))
    )
}

/// Bytes in whole megabytes, rounded up, or kilobytes under one.
fn megabytes(bytes: u64) -> String {
    if bytes < 1 << 20 {
        format!("{}KB", bytes.div_ceil(1 << 10))
    } else {
        format!("{}MB", bytes.div_ceil(1 << 20))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6455 §1.3's sample handshake.
    #[test]
    fn the_accept_key_is_the_rfcs_for_its_sample_key() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect()
    }

    const GOOD: &[(&str, &str)] = &[
        ("upgrade", "websocket"),
        ("connection", "keep-alive, Upgrade"),
        ("sec-websocket-version", "13"),
        ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
    ];

    /// A handshake as a browser sends it passes, whatever the case of
    /// its tokens and wherever `upgrade` is in `Connection`; each thing
    /// it needs, missing or wrong, is named.
    #[test]
    fn a_handshake_needs_each_of_its_headers() {
        assert_eq!(
            handshake("GET", &headers(GOOD)),
            Ok("dGhlIHNhbXBsZSBub25jZQ==".into())
        );
        let shouting = headers(&[
            ("upgrade", "WebSocket"),
            ("connection", "UPGRADE"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ]);
        assert!(handshake("GET", &shouting).is_ok());
        assert_eq!(handshake("POST", &headers(GOOD)), Err(Refusal::Method));
        let without = |name: &str| {
            headers(
                &GOOD
                    .iter()
                    .copied()
                    .filter(|(n, _)| *n != name)
                    .collect::<Vec<_>>(),
            )
        };
        let with = |name: &str, value: &str| {
            let mut all = without(name);
            all.push((name.to_string(), value.to_string()));
            all
        };
        assert_eq!(handshake("GET", &without("upgrade")), Err(Refusal::Upgrade));
        assert_eq!(
            handshake("GET", &with("upgrade", "h2c")),
            Err(Refusal::Upgrade)
        );
        assert_eq!(
            handshake("GET", &with("connection", "keep-alive")),
            Err(Refusal::Connection)
        );
        assert_eq!(
            handshake("GET", &with("sec-websocket-version", "12")),
            Err(Refusal::Version)
        );
        assert_eq!(
            handshake("GET", &without("sec-websocket-key")),
            Err(Refusal::Key)
        );
        // 15 bytes and 17 bytes, in base64.
        for key in ["AAAAAAAAAAAAAAAAAAAA", "AAAAAAAAAAAAAAAAAAAAAAA="] {
            assert_eq!(
                handshake("GET", &with("sec-websocket-key", key)),
                Err(Refusal::Key),
                "{key}"
            );
        }
        assert_eq!(
            handshake(
                "GET",
                &with("sec-websocket-key", "not base64 at all!!!!!!!")
            ),
            Err(Refusal::Key)
        );
    }

    /// decisions: *WebSockets and pub/sub*, 14: `maximum × (≈6 KB +
    /// state + buffer)`, and `maximum × 6 KB` idle.
    #[test]
    fn the_summary_gives_the_worst_case_and_the_idle_figure() {
        let mut websockets = skate_config::Config::default().profiles[0].websockets;
        assert_eq!(
            summary(&websockets),
            "websockets: up to 1024, at most 278MB (6MB when idle)"
        );
        websockets.maximum = 10;
        assert_eq!(
            summary(&websockets),
            "websockets: up to 10, at most 3MB (60KB when idle)"
        );
    }

    #[test]
    fn an_age_is_shown_in_its_largest_units() {
        let shown: Vec<String> = [0.85, 4.2, 751.0, 11_100.0]
            .map(|s| age(Duration::from_secs_f64(s)))
            .to_vec();
        assert_eq!(shown, ["850ms", "4s", "12m31s", "3h5m"]);
    }
}
