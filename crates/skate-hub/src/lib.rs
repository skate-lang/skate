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

use skate_log::Reference;
use tokio::sync::Notify;

/// Which connection, among those the hub holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(u64);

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

/// A message waiting to go to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    Text(String),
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
        Outgoing::Text(s.to_string())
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
