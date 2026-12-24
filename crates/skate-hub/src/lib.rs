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
//!
//! [`Groups`] are named sets of connections, for sending one message to
//! many with no run per recipient (decision 29): a send appends to each
//! member's queue on the sender's thread, and the I/O threads write it.
//!
//! A connection is a WebSocket or an event stream (server-sent events,
//! decision 30: a WebSocket with nothing coming in). Both are held, sent
//! to, grouped, retired and closed alike; each [`Kind`] has its own
//! maximum, and [`event_stream`] writes a stream's messages in its
//! format.
//!
//! [`headers`] holds the rules for the headers a response carries: the
//! workers refuse one that breaks them when it's set, and the I/O
//! threads check again before writing it. [`host`] reads the host a
//! request names, for the I/O threads' check of it and the workers'.

pub mod event_stream;
pub mod headers;
pub mod host;

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use skate_log::Reference;
use tokio::sync::Notify;

/// Which connection, among those the hub holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(u64);

impl ConnectionId {
    /// The number it is: what an event stream's `retry:` is spread by.
    pub fn number(self) -> u64 {
        self.0
    }
}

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

/// The close code for a connection of a version a reload replaced
/// (service restart): the client reconnects, to the new version.
pub const RESTART: u16 = 1012;

/// How many connections have been closed for falling behind since the
/// process started, for `skate serve status`.
static FELL_BEHIND: AtomicU64 = AtomicU64::new(0);

/// How many connections have been closed with [`OVERFLOW`] for falling
/// more than their queue's limit behind, since the process started.
pub fn fell_behind() -> u64 {
    FELL_BEHIND.load(Ordering::Relaxed)
}

/// What a held connection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    WebSocket,
    /// A `text/event-stream` response kept open: server-sent events.
    EventStream,
}

/// The connections open, up to a maximum of each kind.
pub struct Hub {
    /// `websockets.maximum`, then `eventStreams.maximum`.
    maxima: [usize; 2],
    table: Mutex<Table>,
    /// Notified as each connection leaves the table.
    left: Notify,
}

impl Kind {
    fn at(self) -> usize {
        match self {
            Kind::WebSocket => 0,
            Kind::EventStream => 1,
        }
    }
}

struct Table {
    connections: HashMap<ConnectionId, Connection>,
    /// How many of each kind are open, as [`Kind::at`] numbers them.
    open: [usize; 2],
    /// Every kind's ids come from one count, so an id names one
    /// connection whatever its kind.
    next: u64,
    /// Set at shutdown: no connection is opened from then on.
    stopping: bool,
    /// The versions a reload has replaced: a connection one of them
    /// accepts from now on is closed as soon as it has opened.
    retired: HashSet<u64>,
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
    pub kind: Kind,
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
    /// A hub holding up to `websockets` WebSockets and `event_streams`
    /// event streams at once.
    pub fn new(websockets: usize, event_streams: usize) -> Hub {
        Hub {
            maxima: [websockets, event_streams],
            table: Mutex::new(Table {
                connections: HashMap::new(),
                open: [0, 0],
                next: 1,
                stopping: false,
                retired: HashSet::new(),
            }),
            left: Notify::new(),
        }
    }

    /// How many of `kind` may be open at once.
    pub fn maximum(&self, kind: Kind) -> usize {
        self.maxima[kind.at()]
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes a place for a connection of `kind`, whose queue holds up to
    /// `buffer` bytes, unless as many of its kind are open as may be, or
    /// the hub is stopping.
    pub fn open(
        &self,
        kind: Kind,
        reference: Reference,
        version: u64,
        buffer: u64,
    ) -> Result<(ConnectionId, Arc<Outbound>), Refused> {
        let mut table = self.table();
        if table.stopping {
            return Err(Refused::Stopping);
        }
        if table.open[kind.at()] >= self.maxima[kind.at()] {
            return Err(Refused::Full);
        }
        table.open[kind.at()] += 1;
        let id = ConnectionId(table.next);
        table.next += 1;
        let outbound = Arc::new(Outbound::new(buffer));
        if table.retired.contains(&version) {
            // A handshake that was running on the old version as the
            // reload replaced it: closed as soon as it's open, rather
            // than kept on a version that's going.
            outbound.retire(RESTART, "");
        }
        table.connections.insert(
            id,
            Connection {
                outbound: Arc::clone(&outbound),
                reference,
                version,
                kind,
            },
        );
        Ok((id, outbound))
    }

    /// Gives up a connection's place, once it has ended: anything still
    /// sending to it is told it's closed.
    pub fn remove(&self, id: ConnectionId) {
        let removed = {
            let mut table = self.table();
            let removed = table.connections.remove(&id);
            if let Some(connection) = &removed {
                table.open[connection.kind.at()] -= 1;
            }
            removed
        };
        if let Some(connection) = removed {
            connection.outbound.end();
            self.left.notify_waiters();
        }
    }

    pub fn get(&self, id: ConnectionId) -> Option<Connection> {
        self.table().connections.get(&id).cloned()
    }

    /// How many connections are open, of every kind.
    pub fn count(&self) -> usize {
        self.table().connections.len()
    }

    /// How many connections of `kind` are open, by the version that
    /// accepted each.
    pub fn versions(&self, kind: Kind) -> BTreeMap<u64, usize> {
        let mut versions = BTreeMap::new();
        for connection in self.table().connections.values() {
            if connection.kind == kind {
                *versions.entry(connection.version).or_default() += 1;
            }
        }
        versions
    }

    /// Version `version` has been replaced by a reload: returns the
    /// connections it accepted, oldest first, for the caller to
    /// [`retire`](Outbound::retire), and any it accepts from now on (a
    /// handshake that was already running on it) is retired as it opens.
    pub fn retire(&self, version: u64) -> Vec<Arc<Outbound>> {
        let mut table = self.table();
        table.retired.insert(version);
        let mut theirs: Vec<(ConnectionId, Arc<Outbound>)> = table
            .connections
            .iter()
            .filter(|(_, connection)| connection.version == version)
            .map(|(id, connection)| (*id, Arc::clone(&connection.outbound)))
            .collect();
        theirs.sort_by_key(|(id, _)| id.0);
        theirs.into_iter().map(|(_, outbound)| outbound).collect()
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

/// A message waiting to go to the client. Its text or bytes are shared,
/// so one message sent to many connections is queued for each without a
/// copy, and bytes a program holds frozen are sent without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    Text(Arc<str>),
    Binary(Arc<[u8]>),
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
    /// The groups it's in, until it ends: then `None`, and it joins no
    /// more. Locked after a group's shard, never before.
    groups: Mutex<Option<Vec<Membership>>>,
}

/// A group an [`Outbound`] is in.
struct Membership {
    groups: Weak<Groups>,
    name: String,
}

struct Queue {
    messages: VecDeque<Outgoing>,
    /// Bytes queued, and taken but not yet written.
    bytes: u64,
    /// Bytes taken but not yet written.
    writing: u64,
    close: Option<Close>,
    /// A close to make once the connection is between events: see
    /// [`Outbound::retire`].
    retire: Option<Close>,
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
                retire: None,
                closing: false,
                ended: false,
            }),
            changed: Notify::new(),
            limit,
            groups: Mutex::new(Some(Vec::new())),
        }
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn groups(&self) -> MutexGuard<'_, Option<Vec<Membership>>> {
        self.groups.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether a send would be queued: it hasn't ended, and no close has
    /// been asked for.
    pub fn is_open(&self) -> bool {
        let queue = self.queue();
        !(queue.ended || queue.closing || queue.close.is_some())
    }

    /// Whether a send took the queue past its limit, closing it: for a
    /// connection whose writing has stalled, which can't wait to write
    /// what's queued before it ends.
    pub fn overflowed(&self) -> bool {
        self.queue()
            .close
            .as_ref()
            .is_some_and(|close| close.overflowed)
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
            FELL_BEHIND.fetch_add(1, Ordering::Relaxed);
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

    /// Asks for the connection to close with `code` once the event it's
    /// running, if any, has ended, and what was sent before has gone:
    /// for a reload, which closes the old version's connections between
    /// their events (decisions: *WebSockets and pub/sub*, 18). Sending
    /// goes on until then, so the event in flight can still answer. A
    /// close asked for already wins.
    pub fn retire(&self, code: u16, reason: &str) {
        let mut queue = self.queue();
        if queue.ended || queue.closing || queue.close.is_some() || queue.retire.is_some() {
            return;
        }
        queue.retire = Some(Close {
            code,
            reason: reason.to_string(),
            overflowed: false,
        });
        drop(queue);
        self.changed.notify_one();
    }

    /// The connection is between events: a close [`retire`]
    /// (Outbound::retire) asked for is due, and the next
    /// [`take`](Outbound::take) takes it.
    pub fn between_events(&self) {
        let mut queue = self.queue();
        if queue.ended || queue.closing || queue.close.is_some() {
            return;
        }
        queue.close = queue.retire.take();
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

    /// The connection has ended: sending fails from now on, and it
    /// leaves every group it's in.
    pub fn end(&self) {
        let mut queue = self.queue();
        queue.ended = true;
        queue.messages.clear();
        queue.bytes = 0;
        queue.writing = 0;
        drop(queue);
        // Taken before any group is locked: a group locks its shard,
        // then this.
        let memberships = self.groups().take().unwrap_or_default();
        let key = member_key(self);
        for membership in memberships {
            if let Some(groups) = membership.groups.upgrade() {
                groups.leave(key, &membership.name);
            }
        }
    }
}

// ---- groups ----

/// How many locks a [`Groups`] splits its names among, so that sends to
/// different groups don't wait for one another.
const SHARDS: usize = 32;

/// A connection's place in a group: its queue's address, which stays
/// its own while the group holds the queue.
fn member_key(outbound: &Outbound) -> usize {
    std::ptr::from_ref(outbound) as usize
}

/// Named groups of connections (decisions: *WebSockets and pub/sub*,
/// 29), each a set of the connections' queues. A send appends to every
/// member's queue, under the group's lock, so every member sees one
/// order; a member past its queue's limit is closed (1013), as a send to
/// it alone would close it, and the others still get the message.
///
/// A connection leaves its groups when it ends ([`Outbound::end`]); one
/// asked to close stops counting at once, and is let go of the next time
/// its group is sent to or counted. The names are split among
/// [`SHARDS`] locks by their hash, so one lock doesn't serialise every
/// send.
pub struct Groups {
    shards: Vec<Mutex<HashMap<String, Members>>>,
    hasher: RandomState,
}

/// A group's members, by [`member_key`].
type Members = HashMap<usize, Arc<Outbound>>;

impl Groups {
    pub fn new() -> Arc<Groups> {
        Arc::new(Groups {
            shards: (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect(),
            hasher: RandomState::new(),
        })
    }

    fn shard(&self, name: &str) -> MutexGuard<'_, HashMap<String, Members>> {
        let at = self.hasher.hash_one(name) as usize % SHARDS;
        self.shards[at].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Puts `connection` in the group `name`; once is enough, and one
    /// that's closing or has ended isn't added.
    pub fn add(self: &Arc<Self>, connection: &Arc<Outbound>, name: &str) {
        let mut shard = self.shard(name);
        let mut memberships = connection.groups();
        let Some(memberships) = memberships.as_mut() else {
            return;
        };
        if !connection.is_open() {
            return;
        }
        let members = shard.entry(name.to_string()).or_default();
        if members
            .insert(member_key(connection), Arc::clone(connection))
            .is_none()
        {
            memberships.push(Membership {
                groups: Arc::downgrade(self),
                name: name.to_string(),
            });
        }
    }

    /// Takes `connection` out of the group `name`, if it's in it.
    pub fn remove(&self, connection: &Arc<Outbound>, name: &str) {
        let key = member_key(connection);
        let mut shard = self.shard(name);
        let removed = shard.get_mut(name).and_then(|members| members.remove(&key));
        if shard.get(name).is_some_and(HashMap::is_empty) {
            shard.remove(name);
        }
        if removed.is_some()
            && let Some(memberships) = connection.groups().as_mut()
        {
            memberships.retain(|m| !(m.name == name && std::ptr::eq(m.groups.as_ptr(), self)));
        }
    }

    /// A connection that has ended leaves the group `name`.
    fn leave(&self, key: usize, name: &str) {
        let mut shard = self.shard(name);
        if let Some(members) = shard.get_mut(name) {
            members.remove(&key);
            if members.is_empty() {
                shard.remove(name);
            }
        }
    }

    /// Queues `message` for every connection in the group `name`, and
    /// returns how many it was queued for. A member that refuses it (it
    /// was closing, or this send took it past its limit and closed it)
    /// is let go of.
    pub fn send(&self, name: &str, message: &Outgoing) -> usize {
        let mut shard = self.shard(name);
        let Some(members) = shard.get_mut(name) else {
            return 0;
        };
        members.retain(|_, member| member.send(message.clone()).is_ok());
        let sent = members.len();
        if sent == 0 {
            shard.remove(name);
        }
        sent
    }

    /// Asks every connection in the group `name` to close with `code`,
    /// after what was sent to it before; the group is then empty.
    pub fn close(&self, name: &str, code: u16, reason: &str) {
        let members = self.shard(name).remove(name).unwrap_or_default();
        for member in members.into_values() {
            member.close(code, reason);
        }
    }

    /// Asks every connection in any of the groups to close with `code`;
    /// every group is then empty.
    pub fn close_all(&self, code: u16, reason: &str) {
        for shard in &self.shards {
            let taken = std::mem::take(&mut *shard.lock().unwrap_or_else(|e| e.into_inner()));
            for members in taken.into_values() {
                for member in members.into_values() {
                    member.close(code, reason);
                }
            }
        }
    }

    /// How many connections are in the group `name` and open: one asked
    /// to close no longer counts.
    pub fn count(&self, name: &str) -> usize {
        let mut shard = self.shard(name);
        let Some(members) = shard.get_mut(name) else {
            return 0;
        };
        members.retain(|_, member| member.is_open());
        let count = members.len();
        if count == 0 {
            shard.remove(name);
        }
        count
    }

    /// How many groups have a member, and how many members they have
    /// between them (a connection in two groups counts in each), for
    /// `skate serve status`. One shard locked at a time, so the figures
    /// are a moment's, not one instant's.
    pub fn tally(&self) -> Tally {
        let mut tally = Tally::default();
        for shard in &self.shards {
            let shard = shard.lock().unwrap_or_else(|e| e.into_inner());
            tally.groups += shard.len();
            tally.members += shard.values().map(HashMap::len).sum::<usize>();
        }
        tally
    }
}

/// What [`Groups::tally`] counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub groups: usize,
    pub members: usize,
}

impl std::ops::AddAssign for Tally {
    fn add_assign(&mut self, other: Tally) {
        self.groups += other.groups;
        self.members += other.members;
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
        let hub = Hub::new(2, 2);
        let (first, _) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        assert_eq!(
            hub.open(Kind::WebSocket, Reference::new(), 1, 64).err(),
            Some(Refused::Full)
        );
        hub.remove(first);
        assert!(hub.open(Kind::WebSocket, Reference::new(), 1, 64).is_ok());
        assert_eq!(hub.count(), 2);
    }

    /// Each kind has its own maximum (decisions: *WebSockets and
    /// pub/sub*, 14 and 30): a hub full of WebSockets still opens an
    /// event stream, and the other way round; the ids are one count, so
    /// no two connections share one; and each kind is counted apart.
    #[test]
    fn each_kind_has_its_own_maximum_and_one_count_of_ids() {
        let hub = Hub::new(1, 2);
        let (socket, _) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        assert_eq!(
            hub.open(Kind::WebSocket, Reference::new(), 1, 64).err(),
            Some(Refused::Full)
        );
        let (first, _) = hub
            .open(Kind::EventStream, Reference::new(), 1, 64)
            .unwrap();
        let (second, _) = hub
            .open(Kind::EventStream, Reference::new(), 2, 64)
            .unwrap();
        assert_eq!(
            hub.open(Kind::EventStream, Reference::new(), 1, 64).err(),
            Some(Refused::Full)
        );
        assert_eq!(
            HashSet::from([socket, first, second]).len(),
            3,
            "every id is its own"
        );
        assert_eq!(hub.versions(Kind::WebSocket), BTreeMap::from([(1, 1)]));
        assert_eq!(
            hub.versions(Kind::EventStream),
            BTreeMap::from([(1, 1), (2, 1)])
        );
        assert_eq!(hub.count(), 3);
        // A stream's place given up is a stream's to take again, not a
        // socket's.
        hub.remove(first);
        assert_eq!(
            hub.open(Kind::WebSocket, Reference::new(), 1, 64).err(),
            Some(Refused::Full)
        );
        assert!(hub.open(Kind::EventStream, Reference::new(), 1, 64).is_ok());
    }

    /// Retiring a version gives its connections, oldest first, and not
    /// another version's; one it accepts afterwards is retired as it
    /// opens, and one another version accepts isn't (decisions:
    /// *WebSockets and pub/sub*, 18).
    #[test]
    fn retiring_a_version_gives_its_connections_and_retires_its_late_ones() {
        let hub = Hub::new(8, 8);
        let (_, a) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        let (_, other) = hub.open(Kind::WebSocket, Reference::new(), 2, 64).unwrap();
        let (_, stream) = hub
            .open(Kind::EventStream, Reference::new(), 1, 64)
            .unwrap();
        let (_, b) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        let theirs = hub.retire(1);
        assert_eq!(theirs.len(), 3);
        // An event stream is retired with the sockets of its version.
        assert!(Arc::ptr_eq(&theirs[0], &a) && Arc::ptr_eq(&theirs[1], &stream));
        assert!(Arc::ptr_eq(&theirs[2], &b));
        assert_eq!(
            hub.versions(Kind::WebSocket),
            BTreeMap::from([(1, 2), (2, 1)])
        );
        let (_, late) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        let (_, new) = hub.open(Kind::WebSocket, Reference::new(), 2, 64).unwrap();
        for outbound in [&late, &new, &other] {
            outbound.between_events();
        }
        assert_eq!(late.take().close.map(|close| close.code), Some(RESTART));
        assert_eq!(new.take().close, None);
        assert_eq!(other.take().close, None);
    }

    /// A retired connection still sends until it's between events (the
    /// event in flight can answer), and only then takes its close, after
    /// what was sent; a close asked for meanwhile wins.
    #[test]
    fn a_retired_connection_closes_between_events_after_what_it_sent() {
        let outbound = Outbound::new(64);
        outbound.retire(RESTART, "");
        assert!(outbound.is_open());
        outbound.send(text("answer")).unwrap();
        assert_eq!(outbound.take().close, None);
        outbound.send(text("later")).unwrap();
        outbound.between_events();
        assert!(outbound.send(text("too late")).is_err());
        let taken = outbound.take();
        assert_eq!(taken.messages, [text("later")]);
        assert_eq!(taken.close.map(|close| close.code), Some(RESTART));

        let shutdown = Outbound::new(64);
        shutdown.retire(RESTART, "");
        shutdown.close(1001, "");
        shutdown.between_events();
        assert_eq!(shutdown.take().close.map(|close| close.code), Some(1001));
    }

    #[test]
    fn closing_all_asks_each_to_close_and_opens_no_more() {
        let hub = Hub::new(8, 8);
        let (_, a) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        let (_, b) = hub.open(Kind::WebSocket, Reference::new(), 2, 64).unwrap();
        assert_eq!(hub.close_all(1001, ""), 2);
        for outbound in [a, b] {
            assert_eq!(outbound.take().close.map(|close| close.code), Some(1001));
        }
        assert_eq!(
            hub.open(Kind::WebSocket, Reference::new(), 1, 64).err(),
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
        assert!(!outbound.overflowed());
        assert_eq!(outbound.send(text("k")), Err(Closed));
        assert!(outbound.overflowed());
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
        // Closed, not past its limit.
        assert!(!outbound.overflowed());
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
        let hub = Hub::new(1, 1);
        let (id, outbound) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
        hub.remove(id);
        assert_eq!(outbound.send(text("x")), Err(Closed));
        assert!(hub.get(id).is_none());
    }

    #[tokio::test]
    async fn emptied_waits_for_the_last_connection() {
        let hub = Arc::new(Hub::new(2, 2));
        let (id, _) = hub.open(Kind::WebSocket, Reference::new(), 1, 64).unwrap();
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

    // ---- groups (decisions: *WebSockets and pub/sub*, 29) ----

    fn connection() -> Arc<Outbound> {
        Arc::new(Outbound::new(64))
    }

    /// The texts waiting for `outbound`, taken.
    fn texts(outbound: &Outbound) -> Vec<String> {
        let taken = outbound.take();
        outbound.written();
        taken
            .messages
            .into_iter()
            .map(|message| match message {
                Outgoing::Text(text) => text.to_string(),
                Outgoing::Binary(_) => "binary".to_string(),
            })
            .collect()
    }

    /// Two members of `a` get its message and the member of `b`
    /// nothing: same-size sets with different members.
    #[test]
    fn a_send_reaches_the_groups_members_and_no_one_else() {
        let groups = Groups::new();
        let (one, two, three) = (connection(), connection(), connection());
        groups.add(&one, "a");
        groups.add(&two, "a");
        groups.add(&three, "b");
        groups.add(&one, "b");
        groups.remove(&one, "b");
        assert_eq!(groups.send("a", &text("to a")), 2);
        assert_eq!(texts(&one), ["to a"]);
        assert_eq!(texts(&two), ["to a"]);
        assert_eq!(texts(&three), Vec::<String>::new());
    }

    #[test]
    fn adding_twice_is_one_membership_and_removing_takes_it_out() {
        let groups = Groups::new();
        let one = connection();
        groups.add(&one, "a");
        groups.add(&one, "a");
        assert_eq!(groups.count("a"), 1);
        assert_eq!(groups.send("a", &text("once")), 1);
        assert_eq!(texts(&one), ["once"]);
        groups.remove(&one, "a");
        assert_eq!(groups.count("a"), 0);
        assert_eq!(groups.send("a", &text("gone")), 0);
        assert_eq!(texts(&one), Vec::<String>::new());
        // Removing what isn't there does nothing.
        groups.remove(&one, "a");
        groups.remove(&one, "never");
    }

    /// An ended connection leaves every group it was in, and one asked to
    /// close stops counting at once.
    #[test]
    fn a_connection_leaves_its_groups_as_it_closes() {
        let groups = Groups::new();
        let (one, two) = (connection(), connection());
        for name in ["a", "b"] {
            groups.add(&one, name);
            groups.add(&two, name);
        }
        one.end();
        assert_eq!((groups.count("a"), groups.count("b")), (1, 1));
        assert_eq!(groups.send("a", &text("after")), 1);
        assert_eq!(texts(&two), ["after"]);
        two.close(1000, "");
        assert_eq!((groups.count("a"), groups.count("b")), (0, 0));
        // Neither joins again.
        groups.add(&one, "a");
        groups.add(&two, "a");
        assert_eq!(groups.count("a"), 0);
    }

    /// A member past its queue's limit is closed 1013 by the send that
    /// took it there, and the others still get the message.
    #[test]
    fn a_member_past_its_limit_is_closed_and_the_others_get_the_message() {
        let groups = Groups::new();
        let slow = Arc::new(Outbound::new(10));
        let quick = Arc::new(Outbound::new(10));
        groups.add(&slow, "a");
        groups.add(&quick, "a");
        assert_eq!(groups.send("a", &text("123456")), 2);
        assert_eq!(texts(&quick), ["123456"]);
        // Other tests may close some too: this one adds at least one.
        let before = fell_behind();
        assert_eq!(groups.send("a", &text("7890ab")), 1);
        assert!(fell_behind() > before);
        assert_eq!(texts(&quick), ["7890ab"]);
        let taken = slow.take();
        assert_eq!(taken.messages, []);
        assert_eq!(taken.close.map(|close| close.code), Some(OVERFLOW));
        assert_eq!(groups.count("a"), 1);
    }

    /// A tally counts the groups with a member and their memberships: a
    /// connection in two groups counts in each, and a group whose last
    /// member left isn't counted.
    #[test]
    fn a_tally_counts_groups_and_their_members() {
        let groups = Groups::new();
        let (one, two) = (connection(), connection());
        groups.add(&one, "a");
        groups.add(&two, "a");
        groups.add(&one, "b");
        groups.add(&two, "c");
        assert_eq!(
            groups.tally(),
            Tally {
                groups: 3,
                members: 4
            }
        );
        groups.remove(&two, "c");
        assert_eq!(
            groups.tally(),
            Tally {
                groups: 2,
                members: 3
            }
        );
    }

    /// `close` closes the group's members with its code and reason, after
    /// what was sent before, and no one else; `close_all` closes every
    /// member of every group.
    #[test]
    fn closing_a_group_closes_its_members_only() {
        let groups = Groups::new();
        let (one, two, three) = (connection(), connection(), connection());
        groups.add(&one, "a");
        groups.add(&two, "a");
        groups.add(&three, "b");
        groups.send("a", &text("last"));
        groups.close("a", 4000, "gone");
        assert_eq!(groups.count("a"), 0);
        for member in [&one, &two] {
            let taken = member.take();
            assert_eq!(taken.messages, [text("last")]);
            assert_eq!(
                taken.close,
                Some(Close {
                    code: 4000,
                    reason: "gone".into(),
                    overflowed: false
                })
            );
        }
        assert!(three.is_open());
        assert_eq!(groups.count("b"), 1);
        groups.close_all(1013, "");
        assert_eq!(three.take().close.map(|close| close.code), Some(1013));
        assert_eq!(groups.count("b"), 0);
    }

    /// Two `Groups` share no names, and a member can end safely after
    /// its `Groups` has been dropped.
    #[test]
    fn two_groups_values_are_apart() {
        let (mine, theirs) = (Groups::new(), Groups::new());
        let (one, two) = (connection(), connection());
        mine.add(&one, "a");
        theirs.add(&two, "a");
        assert_eq!(mine.send("a", &text("mine")), 1);
        assert_eq!(texts(&one), ["mine"]);
        assert_eq!(texts(&two), Vec::<String>::new());
        drop(theirs);
        two.end();
        one.end();
        assert_eq!(mine.count("a"), 0);
    }

    /// Senders on several threads at once: every member gets every
    /// message, all in one order.
    #[test]
    fn every_member_sees_one_order() {
        let groups = Groups::new();
        let members: Vec<Arc<Outbound>> =
            (0..3).map(|_| Arc::new(Outbound::new(1 << 20))).collect();
        for member in &members {
            groups.add(member, "a");
        }
        let senders: Vec<_> = (0..4)
            .map(|thread| {
                let groups = Arc::clone(&groups);
                std::thread::spawn(move || {
                    for i in 0..200 {
                        groups.send("a", &text(&format!("{thread}:{i}")));
                    }
                })
            })
            .collect();
        for sender in senders {
            sender.join().unwrap();
        }
        let seen: Vec<Vec<String>> = members.iter().map(|m| texts(m)).collect();
        assert_eq!(seen[0].len(), 800);
        assert_eq!(seen[0], seen[1]);
        assert_eq!(seen[0], seen[2]);
    }
}
