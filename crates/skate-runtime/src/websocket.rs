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
//! that isn't UTF-8), 1008 (a message in more frames than its bytes need,
//! past [`FRAMING`], or more than [`CONTROLS`] pings and pongs in one
//! `websockets.ping`), 1009 (over `websockets.message`), 1011 (a failed
//! event) and 1013 (past `websockets.buffer`, or no room in the queue),
//! 1012 once a reload has replaced the version that accepted it (after
//! its event in flight), and 1001 when it shuts down. `permessage-deflate`
//! is never offered.
//!
//! When the server closes a connection for a reason the app can't see, it
//! logs the reason at once. When the handler logs every request, the
//! connection's end is logged too, with how many messages went each way
//! (decisions: *WebSockets and pub/sub*, logging). A message's text is
//! never logged.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use skate_hub::{ConnectionId, Hub, Outbound, Outgoing};
pub use skate_hub::{Refusal, accept_key, handshake};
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

/// The bytes a client may spend on frames' headers, beyond a message's
/// own, while sending one: a message may come in any number of pieces,
/// but empty ones sent forever would hold a worker's I/O and the
/// connection without ever making a message. 64KB is about 10,000 empty
/// pieces, far more than any client splits a message into.
pub const FRAMING: usize = 64 << 10;

/// The pings and pongs a client may send in one `websockets.ping`: a
/// client keeps a connection alive with a few, and each ping costs the
/// server a pong, so a client sending nothing else can't make it write
/// without end.
pub const CONTROLS: u32 = 64;

/// What an idle connection takes, about, for the startup line's figure:
/// the socket, its task, its buffers and its place in the hub. Measured
/// at 4.1 KB of resident memory a connection, 5,000 of them idle on
/// macOS, rounded up for what the system keeps for each socket.
pub const IDLE: u64 = 6 << 10;

/// The answer to a request a handler meant to hold that isn't a
/// handshake the server can accept.
pub(crate) fn upgrade_required(refusal: Refusal) -> (Response, &'static str) {
    let mut response = Response::text(
        426,
        "Upgrade Required: this is a WebSocket, opened with a GET carrying `Upgrade: websocket`, `Connection: Upgrade`, `Sec-WebSocket-Version: 13`, and a `Sec-WebSocket-Key`\n",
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
    /// Messages handed to the handler, and messages written to the
    /// client, for the connection's last line.
    received: u64,
    sent: u64,
    /// The bytes framed since the last message for the handler, pings
    /// and pongs left out: a message's own bytes and its frames'
    /// headers, held to its limit and [`FRAMING`].
    framed: usize,
    /// When the current `websockets.ping` of counting pings and pongs
    /// began, and how many have come in it.
    controls_since: Duration,
    controls: u32,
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
        received: 0,
        sent: 0,
        framed: 0,
        controls_since: settings.clock.now(),
        controls: 0,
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
        // Nothing reaches the client from here: a send in the handler's
        // `onClose` fails, rather than queueing what's never written.
        self.accepted.outbound.end();
        if let Some(pending) = self.submit(EventKind::Closed { code, reason }).await {
            let _ = tokio::time::timeout_at(pending.patience, pending.reply).await;
        }
        // After `onClose`, so this is the connection's last line in the
        // log.
        if self.accepted.handler.logs_requests() {
            let message = format!(
                "{} closed {code} after {}: {} received, {} sent",
                self.accepted.line,
                age(self.started.elapsed()),
                self.received,
                self.sent
            );
            self.settings
                .log
                .write(&Entry::new(Level::Info, &message).reference(&self.accepted.reference));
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
        if self.phase == Phase::Open && self.pending.is_none() {
            // Between events: a close a reload asked for is due now,
            // before another message is framed for the handler.
            self.accepted.outbound.between_events();
            self.take();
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
            let before = self.wire.read;
            let read = self.ws.read(&mut self.wire);
            let consumed = self.wire.read - before;
            match &read {
                Ok(Message::Text(_) | Message::Binary(_)) => self.framed = 0,
                Ok(Message::Ping(payload) | Message::Pong(payload)) => {
                    // A control frame's own bytes (a client's is masked)
                    // aren't the message's; what was read before it is.
                    let own = payload.len() + if payload.len() < 126 { 6 } else { 8 };
                    self.framed += consumed.saturating_sub(own);
                    if self.count_control() {
                        return None;
                    }
                }
                _ => self.framed += consumed,
            }
            let limit = usize::try_from(self.settings.websockets.message).unwrap_or(usize::MAX);
            if self.phase == Phase::Open && self.framed > limit.saturating_add(FRAMING) {
                let why = format!(
                    "a message came in too many pieces for its size: the pieces' own headers took more than {}",
                    skate_config::show_size(FRAMING as u64)
                );
                self.log(Level::Warning, 1008, &why);
                self.close(1008, "too many pieces", true);
                return None;
            }
            match read {
                Ok(Message::Text(text)) if self.phase == Phase::Open => {
                    self.received += 1;
                    return Some(EventKind::Text(text.as_str().to_string()));
                }
                Ok(Message::Binary(data)) if self.phase == Phase::Open => {
                    self.received += 1;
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

    /// Counts a ping or a pong from the client, in the current
    /// `websockets.ping`; past [`CONTROLS`] the connection fails 1008.
    /// Whether it did.
    fn count_control(&mut self) -> bool {
        let now = self.settings.clock.now();
        if now >= self.controls_since + self.settings.websockets.ping {
            self.controls_since = now;
            self.controls = 0;
        }
        self.controls += 1;
        if self.controls <= CONTROLS || self.phase != Phase::Open {
            return false;
        }
        let why = format!(
            "the client sent more than {CONTROLS} pings and pongs in {}",
            age(self.settings.websockets.ping)
        );
        self.log(Level::Warning, 1008, &why);
        self.close(1008, "too many pings", true);
        true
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

    /// The connection was lost, or the server has given up on it: nothing
    /// more is written.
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
        // Once a burst is written, the connection doesn't keep the memory
        // it took.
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
            self.sent += taken.messages.len() as u64;
        }
        for message in taken.messages {
            let message = match message {
                Outgoing::Text(text) => Message::text(String::from(&*text)),
                Outgoing::Binary(data) => Message::binary(bytes::Bytes::from_owner(data)),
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
        // `onClose` runs for every connection whose `onOpen` did, so its
        // event waits for room as long as a shutdown would let it: at
        // shutdown or a reload, every connection's arrives at once.
        let wait = if closing {
            self.settings
                .server
                .queue
                .wait
                .max(self.settings.server.shutdown_timeout)
        } else {
            self.settings.server.queue.wait
        };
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
                        "no event could be queued within server.queue.wait ({}): the queue is full (server.queue.capacity {})",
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
pub(crate) fn age(age: Duration) -> String {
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
pub(crate) fn megabytes(bytes: u64) -> String {
    if bytes < 1 << 20 {
        format!("{}KB", bytes.div_ceil(1 << 10))
    } else {
        format!("{}MB", bytes.div_ceil(1 << 20))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
