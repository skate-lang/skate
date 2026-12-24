//! Event streams (server-sent events): a `text/event-stream` response the
//! server keeps open, held on the I/O threads with no worker waiting on
//! it, as a WebSocket is (decisions: *WebSockets and pub/sub*, 30). It's
//! a WebSocket with nothing coming in: its handler hears that it opened
//! and that it closed, each an [`Event`] run like a request, and what's
//! sent to it in between is written in the stream's format
//! ([`skate_hub::event_stream`]).
//!
//! The task owns the writing side of the response's body: first a
//! `retry:`, different for each stream, then each message, and a comment
//! line whenever nothing has been written for `eventStreams.ping`. It
//! ends the body, and so the stream, when the handler or a group closes
//! it, when a reload retires its version (after its event in flight), or
//! at shutdown; the browser's `EventSource` then reconnects by itself,
//! after the `retry:`. The task learns that the client has gone when
//! hyper drops the body, which it does on a write to a closed socket. So
//! the comment line also finds a client that left without closing.
//!
//! hyper owns the socket, and writes the body only as the client reads
//! it, so a client that stops reading is given up on by dropping its
//! connection: one more than `eventStreams.buffer` behind at once, one
//! that hasn't read what's waiting for `eventStreams.ping`, and one that
//! hasn't read a stream's last messages within five seconds of its end.
//!
//! As for a WebSocket, when the server ends a stream for a reason the app
//! can't see, it logs the reason at once. When the handler logs every
//! request, the stream's end is logged too, with how many messages it was
//! sent.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use hyper::body::{Body, Frame};
use skate_hub::event_stream::{KEEP_ALIVE, event, preamble};
use skate_hub::{ConnectionId, Hub, Outbound, Outgoing};
use skate_log::{Entry, Level, Reference};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::pool::{EventJob, Pool};
use crate::websocket::{CLOSE_WAIT, age};
use crate::{Event, EventKind, GRACE, Handler, Held, Outcome, Settings};

/// The headers every event stream is answered with, whatever the
/// response said: the format, nothing cached, and nothing buffered by a
/// proxy in front (nginx reads `x-accel-buffering`).
pub(crate) const HEADERS: [(&str, &str); 3] = [
    ("content-type", "text/event-stream"),
    ("cache-control", "no-store"),
    ("x-accel-buffering", "no"),
];

/// A stream the server has accepted and answered 200.
pub(crate) struct Accepted {
    pub id: ConnectionId,
    pub outbound: Arc<Outbound>,
    pub reference: Reference,
    /// The request line, for the log: `GET /progress`.
    pub line: String,
    /// The handler that accepted it, which its events run on.
    pub handler: Arc<Box<dyn Handler>>,
    pub held: Held,
}

/// The body hyper writes: what the stream's task hands it, a piece at a
/// time. hyper asks for the next piece only once it has written the last,
/// so a client that doesn't read leaves what's sent to it waiting in its
/// queue, where `eventStreams.buffer` holds it.
pub(crate) struct Feed(mpsc::Receiver<Bytes>);

impl Body for Feed {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0
            .poll_recv(cx)
            .map(|piece| piece.map(|bytes| Ok(Frame::data(bytes))))
    }
}

/// Starts holding `accepted`: its task runs until the stream ends, then
/// gives up its place in `hub`. Returns the body to answer with.
pub(crate) fn hold(
    accepted: Accepted,
    pool: Arc<Pool>,
    settings: Arc<Settings>,
    hub: Arc<Hub>,
    abort: Arc<Notify>,
) -> Feed {
    let (sender, receiver) = mpsc::channel(1);
    tokio::spawn(async move {
        let id = accepted.id;
        let held = Arc::clone(&accepted.held);
        let mut stream = Stream {
            accepted,
            pool,
            held,
            pending: None,
            waiting: Some(Bytes::from(preamble(id.number()))),
            taking: false,
            finishing: None,
            written: settings.clock.now(),
            abort,
            started: Instant::now(),
            sent: 0,
            settings,
        };
        stream.run(sender).await;
        hub.remove(id);
    });
    Feed(receiver)
}

/// An event handed to a worker, not yet answered.
struct Pending {
    reply: oneshot::Receiver<Outcome>,
    /// When to give up on it: the queue's wait, the time limit and grace.
    patience: tokio::time::Instant,
    abandoned: Arc<AtomicBool>,
}

struct Stream {
    accepted: Accepted,
    pool: Arc<Pool>,
    settings: Arc<Settings>,
    /// What the last event left, for the next.
    held: Held,
    pending: Option<Pending>,
    /// Written, and waiting for the body to take it.
    waiting: Option<Bytes>,
    /// What's waiting came from the queue, whose bytes count until the
    /// body takes them.
    taking: bool,
    /// When a close was taken: once what's waiting is written, the
    /// stream ends, and a client that hasn't read it by [`CLOSE_WAIT`]
    /// after is given up on.
    finishing: Option<Duration>,
    /// Drops the stream's connection, closing the socket, for a client
    /// given up on: hyper owns the socket.
    abort: Arc<Notify>,
    /// When the body last took something, or what's waiting began to
    /// wait, by the stream's clock: `eventStreams.ping` after it, an
    /// idle stream gets a comment line, and a client that hasn't read
    /// what's waiting is given up on.
    written: Duration,
    started: Instant,
    /// Messages written, for the stream's last line.
    sent: u64,
}

/// The outcome of the event in flight, if there is one; never, if not.
async fn outcome(pending: &mut Option<Pending>) -> Outcome {
    match pending {
        Some(pending) => (&mut pending.reply).await.unwrap_or(Outcome::Failed),
        None => std::future::pending().await,
    }
}

impl Stream {
    async fn run(&mut self, sender: mpsc::Sender<Bytes>) {
        self.pending = self.submit(EventKind::Opened).await;
        loop {
            if self.pending.is_none() {
                // Between events: a close a reload asked for is due now.
                self.accepted.outbound.between_events();
            }
            // What was sent is taken once what was taken before has gone
            // to the body; a send past the buffer is seen at once.
            if self.finishing.is_none()
                && (self.waiting.is_none() || self.accepted.outbound.overflowed())
                && self.take()
            {
                // Past its buffer: the client isn't reading, so neither
                // what's waiting nor the body's end can be written to it.
                self.abort.notify_one();
                break;
            }
            if self.finishing.is_some() && self.waiting.is_none() {
                break;
            }
            let clock = self.settings.clock.clone();
            let due = match self.finishing {
                Some(since) => since + CLOSE_WAIT,
                None => self.written + self.settings.event_streams.ping,
            };
            let outbound = Arc::clone(&self.accepted.outbound);
            let open = self.finishing.is_none();
            let patience = self.pending.as_ref().map(|pending| pending.patience);
            tokio::select! {
                permit = sender.reserve(), if self.waiting.is_some() => match permit {
                    Ok(permit) => {
                        permit.send(self.waiting.take().unwrap_or_default());
                        if self.taking {
                            self.taking = false;
                            self.accepted.outbound.written();
                        }
                        self.written = self.settings.clock.now();
                    }
                    // The body was dropped: the client has gone.
                    Err(_) => break,
                },
                () = sender.closed() => break,
                () = outbound.changed(), if open => {}
                outcome = outcome(&mut self.pending) => {
                    self.pending = None;
                    self.answered(outcome);
                }
                () = tokio::time::sleep_until(patience.unwrap_or_else(tokio::time::Instant::now)), if patience.is_some() => {
                    self.stuck();
                }
                () = clock.sleep_until(due) => {
                    if self.settings.clock.now() < due {
                        continue;
                    }
                    if self.waiting.is_some() {
                        // Nothing read for `ping`, or the stream's last
                        // messages not read within `CLOSE_WAIT` of its
                        // end: the client is taken to be gone.
                        self.abort.notify_one();
                        break;
                    }
                    self.waiting = Some(Bytes::from_static(KEEP_ALIVE.as_bytes()));
                    self.written = self.settings.clock.now();
                }
            }
        }
        // Ends the body: hyper writes the chunked body's end, and the
        // browser reconnects after the `retry:`.
        drop(sender);
        // An event still running finishes before `onClose` runs: one
        // stream's events run one at a time, in order.
        if let Some(pending) = self.pending.take()
            && let Ok(Ok(Outcome::Continue(held))) =
                tokio::time::timeout_at(pending.patience, pending.reply).await
        {
            self.held = held;
        }
        // Nothing reaches the client from here: a send in `onClose`
        // fails, rather than queueing what's never written.
        self.accepted.outbound.end();
        let closed = EventKind::Closed {
            code: 1000,
            reason: String::new(),
        };
        if let Some(pending) = self.submit(closed).await {
            let _ = tokio::time::timeout_at(pending.patience, pending.reply).await;
        }
        if self.accepted.handler.logs_requests() {
            let message = format!(
                "{} closed after {}: {} sent",
                self.accepted.line,
                age(self.started.elapsed()),
                self.sent
            );
            self.settings
                .log
                .write(&Entry::new(Level::Info, &message).reference(&self.accepted.reference));
        }
    }

    /// Takes what was sent to the stream, written in its format, and a
    /// close asked for after it. Returns whether that close is for
    /// falling past the buffer.
    fn take(&mut self) -> bool {
        let taken = self.accepted.outbound.take();
        if !taken.messages.is_empty() {
            let mut text = String::new();
            for message in &taken.messages {
                if let Outgoing::Text(message) = message {
                    event(message, &mut text);
                }
            }
            self.sent += taken.messages.len() as u64;
            self.waiting = Some(Bytes::from(text));
            self.taking = true;
            self.written = self.settings.clock.now();
        }
        if let Some(close) = taken.close {
            if close.overflowed {
                let why = format!(
                    "the client fell more than eventStreams.buffer ({}) behind",
                    skate_config::show_size(self.settings.event_streams.buffer)
                );
                self.log(Level::Warning, &why);
            }
            self.finishing = Some(self.settings.clock.now());
            return close.overflowed;
        }
        false
    }

    /// Hands an event to the pool, retrying for the queue's wait while
    /// it's full. With no room by then, the stream is ended.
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
        // `onClose` runs for every stream whose `onOpen` did, so its
        // event waits for room as long as a shutdown would let it.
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
                    if !closing {
                        let why = format!(
                            "no event could be queued within server.queue.wait ({}): the queue is full (server.queue.capacity {})",
                            skate_config::show_duration(wait),
                            self.settings.server.queue.capacity
                        );
                        self.log(Level::Error, &why);
                        self.accepted.outbound.close(1013, "");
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
                self.log(Level::Error, "an event's run failed");
                self.accepted.outbound.close(1011, "");
            }
        }
    }

    /// An event ran past its time limit and grace, in a native that
    /// doesn't return: its worker is replaced, and the stream ended.
    fn stuck(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.abandoned.store(true, Ordering::SeqCst);
            self.pool.replace_stuck();
        }
        self.log(
            Level::Error,
            "an event ran past its time limit and didn't stop; replacing its worker",
        );
        self.accepted.outbound.close(1011, "");
    }

    /// The line for an end the server chose, always written, as the app
    /// can't see it: `GET /progress closed after 4s: the client fell more
    /// than eventStreams.buffer (256KB) behind`.
    fn log(&self, level: Level, why: &str) {
        let message = format!(
            "{} closed after {}: {why}",
            self.accepted.line,
            age(self.started.elapsed())
        );
        self.settings
            .log
            .write(&Entry::new(level, &message).reference(&self.accepted.reference));
    }
}

/// The startup line for event streams, as for WebSockets: how many, and
/// the most and the least they take, a stream's state held to
/// `websockets.state`: `event streams: up to 1024, at most 278MB (6MB
/// when idle)`.
pub fn summary(
    event_streams: &skate_config::EventStreamSettings,
    websockets: &skate_config::WebSocketSettings,
) -> String {
    let maximum = event_streams.maximum as u64;
    let idle = crate::websocket::IDLE;
    let worst = maximum.saturating_mul(idle + websockets.state + event_streams.buffer);
    format!(
        "event streams: up to {}, at most {} ({} when idle)",
        event_streams.maximum,
        crate::websocket::megabytes(worst),
        crate::websocket::megabytes(maximum.saturating_mul(idle))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// decisions: *WebSockets and pub/sub*, 14 and 30: `maximum × (≈6 KB
    /// + websockets.state + buffer)`, and `maximum × 6 KB` idle.
    #[test]
    fn the_summary_gives_the_worst_case_and_the_idle_figure() {
        let profile = &skate_config::Config::default().profiles[0];
        let mut event_streams = profile.event_streams;
        assert_eq!(
            summary(&event_streams, &profile.websockets),
            "event streams: up to 1024, at most 278MB (6MB when idle)"
        );
        event_streams.maximum = 10;
        event_streams.buffer = 64 << 10;
        assert_eq!(
            summary(&event_streams, &profile.websockets),
            "event streams: up to 10, at most 860KB (60KB when idle)"
        );
    }
}
