//! The connections the server holds open, which both sides of it need:
//! the I/O threads, where each connection's task reads its frames and
//! writes what is sent to it, and the workers, where an event's run
//! sends to it. Neither owns the table, so it lives here.
//!
//! A connection is an entry in the [`Hub`]: its [`Outbound`] queue, the
//! reference its log entries carry, and the version of the program that
//! accepted it. Sending appends to the queue and returns at once, never
//! waiting for the client; a client that falls further behind than the
//! queue's limit is closed (1013) rather than have messages dropped
//! (decisions: *WebSockets and pub/sub*, 13).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use skate_log::Reference;
use tokio::sync::Notify;

/// Which connection, among those the hub holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(u64);

/// As a program reads it (`socket.id`): a number, unique among the
/// process's connections while it runs.
impl std::fmt::Display for ConnectionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The close code for a client that fell too far behind (try again
/// later).
pub const OVERFLOW: u16 = 1013;

/// The connections open, up to a maximum.
pub struct Hub {
    maximum: usize,
    table: Mutex<Table>,
    /// Rung as each connection leaves the table.
    left: Notify,
}

struct Table {
    connections: HashMap<ConnectionId, Connection>,
    next: u64,
    /// Set at shutdown: no connection is opened from then on.
    stopping: bool,
}

/// An open connection, as the hub knows it.
#[derive(Clone)]
pub struct Connection {
    pub outbound: Arc<Outbound>,
    /// Written on every log entry the connection makes.
    pub reference: Reference,
    /// The version of the program that accepted it, whose code its events
    /// run on.
    pub version: u64,
}

/// Why a connection wasn't opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// As many are open as the hub's maximum.
    Full,
    /// The server is shutting down.
    Stopping,
}

impl Hub {
    pub fn new(maximum: usize) -> Hub {
        Hub {
            maximum,
            table: Mutex::new(Table {
                connections: HashMap::new(),
                next: 1,
                stopping: false,
            }),
            left: Notify::new(),
        }
    }

    /// How many may be open at once.
    pub fn maximum(&self) -> usize {
        self.maximum
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes a place for a connection, whose queue holds up to `buffer`
    /// bytes, unless the hub is full or stopping.
    pub fn open(
        &self,
        reference: Reference,
        version: u64,
        buffer: u64,
    ) -> Result<(ConnectionId, Arc<Outbound>), Refused> {
        let mut table = self.table();
        if table.stopping {
            return Err(Refused::Stopping);
        }
        if table.connections.len() >= self.maximum {
            return Err(Refused::Full);
        }
        let id = ConnectionId(table.next);
        table.next += 1;
        let outbound = Arc::new(Outbound::new(buffer));
        table.connections.insert(
            id,
            Connection {
                outbound: Arc::clone(&outbound),
                reference,
                version,
            },
        );
        Ok((id, outbound))
    }

    /// Gives up a connection's place, once it has ended: anything still
    /// sending to it is told it's closed.
    pub fn remove(&self, id: ConnectionId) {
        let removed = self.table().connections.remove(&id);
        if let Some(connection) = removed {
            connection.outbound.end();
            self.left.notify_waiters();
        }
    }

    pub fn get(&self, id: ConnectionId) -> Option<Connection> {
        self.table().connections.get(&id).cloned()
    }

    pub fn count(&self) -> usize {
        self.table().connections.len()
    }

    /// Opens no more connections, and asks each open one to close with
    /// `code` once what was sent to it has gone. Returns how many there
    /// were.
    pub fn close_all(&self, code: u16, reason: &str) -> usize {
        let mut table = self.table();
        table.stopping = true;
        for connection in table.connections.values() {
            connection.outbound.close(code, reason);
        }
        table.connections.len()
    }

    /// Completes once no connection is open.
    pub async fn emptied(&self) {
        loop {
            let left = self.left.notified();
            tokio::pin!(left);
            // Registered before counting, so a connection leaving between
            // the two isn't missed.
            left.as_mut().enable();
            if self.count() == 0 {
                return;
            }
            left.await;
        }
    }
}

// ---- the opening handshake (RFC 6455 §4.2) ----
//
// Checked by the runtime before it holds a connection, and by `upgrade`
// in `@skate.http` before it accepts one, so both say the same.

/// The RFC's GUID, which the accept key is made with.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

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
    pub fn reason(self) -> &'static str {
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

/// A message waiting to go to the client. Its text is shared, so one
/// message sent to many connections is queued for each without a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    Text(Arc<str>),
    Binary(Vec<u8>),
}

impl Outgoing {
    fn size(&self) -> u64 {
        match self {
            Outgoing::Text(text) => text.len() as u64,
            Outgoing::Binary(data) => data.len() as u64,
        }
    }
}

/// A close the connection was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    pub code: u16,
    pub reason: String,
    /// The queue went past its limit: what was waiting was dropped, as
    /// the client wasn't reading it.
    pub overflowed: bool,
}

/// Sending failed: the connection is closing or has closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

/// What a connection's task takes from its queue to write.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Taken {
    pub messages: Vec<Outgoing>,
    /// To send after the messages.
    pub close: Option<Close>,
}

/// A connection's outgoing messages, counted in bytes from when they're
/// sent until they're written to the socket, and a close it was asked
/// for.
pub struct Outbound {
    queue: Mutex<Queue>,
    changed: Notify,
    limit: u64,
}

struct Queue {
    messages: VecDeque<Outgoing>,
    /// Bytes queued, and taken but not yet written.
    bytes: u64,
    /// Bytes taken but not yet written.
    writing: u64,
    close: Option<Close>,
    /// The close was taken, and nothing more will be.
    closing: bool,
    ended: bool,
}

impl Outbound {
    /// A queue that holds up to `limit` bytes.
    pub fn new(limit: u64) -> Outbound {
        Outbound {
            queue: Mutex::new(Queue {
                messages: VecDeque::new(),
                bytes: 0,
                writing: 0,
                close: None,
                closing: false,
                ended: false,
            }),
            changed: Notify::new(),
            limit,
        }
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues `message`, returning at once. One that would take the
    /// queue past its limit closes the connection with [`OVERFLOW`]
    /// instead, dropping what was waiting.
    pub fn send(&self, message: Outgoing) -> Result<(), Closed> {
        let mut queue = self.queue();
        if queue.ended || queue.closing || queue.close.is_some() {
            return Err(Closed);
        }
        let size = message.size();
        if queue.bytes.saturating_add(size) > self.limit {
            queue.messages.clear();
            queue.bytes = queue.writing;
            queue.close = Some(Close {
                code: OVERFLOW,
                reason: String::new(),
                overflowed: true,
            });
            drop(queue);
            self.changed.notify_one();
            return Err(Closed);
        }
        queue.bytes += size;
        queue.messages.push_back(message);
        drop(queue);
        self.changed.notify_one();
        Ok(())
    }

    /// Asks for the connection to close with `code` once what was sent
    /// before has gone. Only the first close counts.
    pub fn close(&self, code: u16, reason: &str) {
        let mut queue = self.queue();
        if queue.ended || queue.closing || queue.close.is_some() {
            return;
        }
        queue.close = Some(Close {
            code,
            reason: reason.to_string(),
            overflowed: false,
        });
        drop(queue);
        self.changed.notify_one();
    }

    /// Takes everything queued to write, and the close after it if one
    /// was asked for. Its bytes still count until [`written`]
    /// (Outbound::written) says they've gone.
    pub fn take(&self) -> Taken {
        let mut queue = self.queue();
        let messages: Vec<Outgoing> = queue.messages.drain(..).collect();
        queue.writing += messages.iter().map(Outgoing::size).sum::<u64>();
        let close = queue.close.take();
        if close.is_some() {
            queue.closing = true;
        }
        Taken { messages, close }
    }

    /// What was taken has been written to the socket.
    pub fn written(&self) {
        let mut queue = self.queue();
        queue.bytes -= queue.writing;
        queue.writing = 0;
    }

    /// Bytes queued or being written.
    pub fn waiting(&self) -> u64 {
        self.queue().bytes
    }

    /// Completes when something is sent, or a close asked for, since the
    /// last [`take`](Outbound::take) (or at once, if something was
    /// meanwhile).
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    /// The connection has ended: sending fails from now on.
    pub fn end(&self) {
        let mut queue = self.queue();
        queue.ended = true;
        queue.messages.clear();
        queue.bytes = 0;
        queue.writing = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Outgoing {
        Outgoing::Text(s.into())
    }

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

    #[test]
    fn a_full_hub_refuses_one_more_and_takes_one_after_a_place_is_given_up() {
        let hub = Hub::new(2);
        let (first, _) = hub.open(Reference::new(), 1, 64).unwrap();
        hub.open(Reference::new(), 1, 64).unwrap();
        assert_eq!(hub.open(Reference::new(), 1, 64).err(), Some(Refused::Full));
        hub.remove(first);
        assert!(hub.open(Reference::new(), 1, 64).is_ok());
        assert_eq!(hub.count(), 2);
    }

    #[test]
    fn closing_all_asks_each_to_close_and_opens_no_more() {
        let hub = Hub::new(8);
        let (_, a) = hub.open(Reference::new(), 1, 64).unwrap();
        let (_, b) = hub.open(Reference::new(), 2, 64).unwrap();
        assert_eq!(hub.close_all(1001, ""), 2);
        for outbound in [a, b] {
            assert_eq!(outbound.take().close.map(|close| close.code), Some(1001));
        }
        assert_eq!(
            hub.open(Reference::new(), 1, 64).err(),
            Some(Refused::Stopping)
        );
    }

    /// decisions: *WebSockets and pub/sub*, 13. Exactly the limit fits;
    /// one byte more closes with 1013 and drops what was waiting.
    #[test]
    fn a_send_past_the_limit_closes_with_1013_and_drops_what_waited() {
        let outbound = Outbound::new(10);
        assert_eq!(outbound.send(text("abcd")), Ok(()));
        assert_eq!(outbound.send(text("efghij")), Ok(()));
        assert_eq!(outbound.waiting(), 10);
        assert_eq!(outbound.send(text("k")), Err(Closed));
        let taken = outbound.take();
        assert_eq!(taken.messages, []);
        assert_eq!(
            taken.close,
            Some(Close {
                code: OVERFLOW,
                reason: String::new(),
                overflowed: true
            })
        );
        assert_eq!(outbound.send(text("l")), Err(Closed));
    }

    /// Bytes taken count until they're written: a client that isn't
    /// reading is still behind by them.
    #[test]
    fn taken_bytes_count_until_written() {
        let outbound = Outbound::new(10);
        outbound.send(text("abcdefgh")).unwrap();
        assert_eq!(outbound.take().messages, [text("abcdefgh")]);
        assert_eq!(outbound.send(text("ijk")), Err(Closed));

        let outbound = Outbound::new(10);
        outbound.send(text("abcdefgh")).unwrap();
        outbound.take();
        outbound.written();
        assert_eq!(outbound.waiting(), 0);
        assert_eq!(outbound.send(text("ijk")), Ok(()));
    }

    /// A close goes after what was sent before it, and only the first
    /// counts.
    #[test]
    fn a_close_follows_the_messages_before_it() {
        let outbound = Outbound::new(64);
        outbound.send(text("bye")).unwrap();
        outbound.close(1000, "done");
        outbound.close(1001, "");
        assert_eq!(outbound.send(text("late")), Err(Closed));
        let taken = outbound.take();
        assert_eq!(taken.messages, [text("bye")]);
        assert_eq!(
            taken.close,
            Some(Close {
                code: 1000,
                reason: "done".into(),
                overflowed: false
            })
        );
    }

    #[test]
    fn an_ended_connection_refuses_sends() {
        let hub = Hub::new(1);
        let (id, outbound) = hub.open(Reference::new(), 1, 64).unwrap();
        hub.remove(id);
        assert_eq!(outbound.send(text("x")), Err(Closed));
        assert!(hub.get(id).is_none());
    }

    #[tokio::test]
    async fn emptied_waits_for_the_last_connection() {
        let hub = Arc::new(Hub::new(2));
        let (id, _) = hub.open(Reference::new(), 1, 64).unwrap();
        let waiting = Arc::clone(&hub);
        let emptied = tokio::spawn(async move { waiting.emptied().await });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(!emptied.is_finished());
        hub.remove(id);
        tokio::time::timeout(std::time::Duration::from_secs(5), emptied)
            .await
            .unwrap()
            .unwrap();
    }
}
