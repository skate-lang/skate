//! A server's subscriptions: who listens to what, and the queues their
//! messages wait in (decisions: *WebSockets and pub/sub*, 22 to 25).
//!
//! **A subscription** belongs to the version of the program that made
//! it ([`crate::timers::version`]), one per channel per version, until
//! it unsubscribes or the version is let go of ([`drop_version`]). One
//! made while its version loads (its top level, its `onStart`) holds its
//! messages until the version goes live ([`go_live`]), so a handler
//! never runs before `onStart` has returned, and a failed `onStart`
//! leaves nothing behind.
//!
//! **A queue** holds one subscription's messages. They run one at a time,
//! in the order they arrived, each as a task on the server's pool
//! ([`Delivery`], [`take`], [`finished`]); different queues run side by
//! side. What waits is bounded by `subscriptions.buffer`: a message that
//! would pass it drops what's waiting, itself included, and puts the
//! channel's `onMissed` next. A task the pool's queue can't take comes
//! back ([`give_back`]) and is tried again shortly, its messages waiting
//! in the queue meanwhile.
//!
//! **At the server**, a channel is subscribed once however many
//! versions want it, so one both versions of a reload want is never
//! dropped between them; the connection that does it is
//! [`super::subscriber`]'s on Redis and [`super::listener`]'s on
//! Postgres. A subscription is *live* once the server has acknowledged
//! its channel on the current connection. One that wasn't live as `subscribe` returned,
//! or whose connection was lost, has its `onMissed` put in its queue when
//! it becomes live: whatever was published meanwhile is gone.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use skate_log::{Level, Log};
use skate_vm::{FrozenValue, Trap};

use super::subscriber::Link;
use super::{ChannelKey, Handlers, Limits, ServerKey, over_maximum};
use crate::redis;

/// How long a queue whose task the pool couldn't take, or whose version
/// is on its way out, waits before it's handed over again.
const RETRY: Duration = Duration::from_millis(10);

/// A queue's turn on a worker: which subscription, and which time it was
/// made (one made again since doesn't run the old one's messages).
pub struct Delivery {
    pub version: u64,
    key: Arc<ChannelKey>,
    generation: u64,
}

/// What a queue's turn runs: a message, or the news that some may have
/// been lost.
pub enum Event {
    /// `channel` is the channel the message came on, which for a pattern
    /// is the one that matched.
    Message {
        channel: String,
        text: String,
    },
    Missed,
}

/// One turn of a queue, for the worker to run with [`Item::function`].
pub struct Item {
    /// The channel as it was subscribed to: a pattern's own text.
    pub name: String,
    pub event: Event,
    pub context: Arc<FrozenValue>,
    /// `onMessage` for a message, `onMissed` otherwise.
    pub function: Arc<FrozenValue>,
}

impl Item {
    /// The function's name, as a log line about it says it.
    pub fn which(&self) -> &'static str {
        match self.event {
            Event::Message { .. } => "onMessage",
            Event::Missed => "onMissed",
        }
    }
}

/// What the server hands each queue's turn to. One it can't run now (its
/// queue is full) it gives back with [`give_back`].
pub type Dispatch = Box<dyn Fn(Delivery) + Send + Sync>;

pub(crate) struct Server {
    state: Mutex<State>,
    /// Notified whenever something a waiter or a connection's thread may be
    /// waiting on changes.
    pub(crate) changed: Condvar,
    dispatch: Dispatch,
    pub(crate) log: Arc<Log>,
    pub(crate) limits: Limits,
}

/// Whether a subscription has messages to be told it may have missed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gap {
    /// Nothing missed.
    None,
    /// `subscribe` is waiting for Redis to acknowledge it: if it does in
    /// time, nothing was missed.
    Waiting,
    /// Not live: `onMissed` goes in its queue when it becomes live.
    Pending,
}

struct Subscription {
    handlers: Handlers,
    queue: VecDeque<Event>,
    /// Bytes of message text waiting.
    bytes: usize,
    /// A turn of this queue is on its way to a worker, or running.
    out: bool,
    gap: Gap,
    generation: u64,
}

/// A channel some version subscribes to, as Redis sees it.
pub(crate) struct Wanted {
    /// How many versions subscribe to it.
    versions: usize,
    /// Redis has acknowledged it on the current connection.
    live: bool,
    /// The settings a Redis subscriber connection opens with (a Postgres
    /// listener's are the URL in the channel's key).
    pub(crate) settings: Option<Arc<redis::Settings>>,
}

#[derive(Default)]
pub(crate) struct State {
    subscriptions: HashMap<(u64, Arc<ChannelKey>), Subscription>,
    pub(crate) wanted: HashMap<Arc<ChannelKey>, Wanted>,
    links: HashMap<ServerKey, Arc<Link>>,
    /// The versions whose queues run: each from when its `onStart`
    /// returned until it's let go of.
    live: HashSet<u64>,
    /// The version new requests start on: another's queues take each
    /// turn after a pause, so a busy channel can't keep an old version
    /// from being let go of.
    current: u64,
    retry: Vec<(u64, Arc<ChannelKey>, u64)>,
    pub(crate) stopped: bool,
}

static SERVER: OnceLock<Server> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(1);

pub(crate) fn server() -> Option<&'static Server> {
    SERVER.get()
}

/// Whether this process is a server's, whose channels reach Redis.
pub(crate) fn active() -> bool {
    SERVER.get().is_some()
}

impl Server {
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hands queues to the server, outside the lock.
    fn hand_over(&self, deliveries: Vec<Delivery>) {
        for delivery in deliveries {
            (self.dispatch)(delivery);
        }
    }
}

/// Hands a queue's turn to the server.
pub(crate) fn dispatch(delivery: Delivery) {
    if let Some(server) = server() {
        (server.dispatch)(delivery);
    }
}

/// Makes this process's channels a server's: subscriptions reach Redis
/// on connections of the process's own, and each message is handed to
/// `dispatch`. `log` is where the connections say what became of them.
/// Called once, as the server starts, before its program loads.
pub fn serve(dispatch: Dispatch, log: Arc<Log>, limits: Limits) -> std::io::Result<()> {
    let server = Server {
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
        dispatch,
        log,
        limits,
    };
    if SERVER.set(server).is_err() {
        return Ok(());
    }
    std::thread::Builder::new()
        .name("skate-channels".into())
        .spawn(retry_lanes)?;
    Ok(())
}

/// The thread that hands over again, after [`RETRY`], each queue the pool
/// couldn't take or whose version is on its way out.
fn retry_lanes() {
    let Some(server) = server() else { return };
    let mut state = server.state();
    loop {
        if state.stopped {
            return;
        }
        if state.retry.is_empty() {
            state = server
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
            continue;
        }
        drop(state);
        std::thread::sleep(RETRY);
        state = server.state();
        let retry = std::mem::take(&mut state.retry);
        let mut ready = Vec::new();
        for (version, key, generation) in retry {
            if let Some(delivery) = state.ready(version, &key, generation) {
                ready.push(delivery);
            }
        }
        drop(state);
        server.hand_over(ready);
        state = server.state();
    }
}

impl State {
    /// The queue `(version, key)` handed over for its next turn, if it has
    /// one and may take it now; marked as out.
    fn ready(&mut self, version: u64, key: &Arc<ChannelKey>, generation: u64) -> Option<Delivery> {
        if self.stopped || !self.live.contains(&version) {
            return None;
        }
        let subscription = self.subscriptions.get_mut(&(version, Arc::clone(key)))?;
        if subscription.out
            || subscription.queue.is_empty()
            || subscription.generation != generation
        {
            return None;
        }
        subscription.out = true;
        Some(Delivery {
            version,
            key: Arc::clone(key),
            generation,
        })
    }

    /// Puts `event` in every queue subscribed to `key`, of every version,
    /// and says which queues to hand over and what overflowed.
    pub(crate) fn arrived(
        &mut self,
        key: &Arc<ChannelKey>,
        event: impl Fn() -> Event,
        limits: Limits,
        overflowed: &mut Vec<(String, usize)>,
    ) -> Vec<Delivery> {
        let queues: Vec<(u64, u64)> = self
            .subscriptions
            .iter()
            .filter(|((_, k), _)| k == key)
            .map(|((version, _), s)| (*version, s.generation))
            .collect();
        let mut ready = Vec::new();
        for (version, generation) in queues {
            let Some(subscription) = self.subscriptions.get_mut(&(version, Arc::clone(key))) else {
                continue;
            };
            if let Some(dropped) = subscription.push(event(), limits.buffer) {
                overflowed.push((key.name.clone(), dropped));
            }
            if let Some(delivery) = self.ready(version, key, generation) {
                ready.push(delivery);
            }
        }
        ready
    }

    /// Redis has acknowledged `key` on the current connection: what
    /// waited for it is live, and what wasn't is told it missed some.
    pub(crate) fn became_live(&mut self, key: &Arc<ChannelKey>) -> Vec<Delivery> {
        let Some(wanted) = self.wanted.get_mut(key) else {
            return Vec::new();
        };
        wanted.live = true;
        let queues: Vec<(u64, u64)> = self
            .subscriptions
            .iter()
            .filter(|((_, k), _)| k == key)
            .map(|((version, _), s)| (*version, s.generation))
            .collect();
        let mut ready = Vec::new();
        for (version, generation) in queues {
            let Some(subscription) = self.subscriptions.get_mut(&(version, Arc::clone(key))) else {
                continue;
            };
            match subscription.gap {
                Gap::None => {}
                Gap::Waiting => subscription.gap = Gap::None,
                Gap::Pending => {
                    subscription.gap = Gap::None;
                    subscription.push(Event::Missed, usize::MAX);
                    if let Some(delivery) = self.ready(version, key, generation) {
                        ready.push(delivery);
                    }
                }
            }
        }
        ready
    }

    /// The connection to `server` was lost: none of its channels is live
    /// until Redis acknowledges it again, and each subscription to them
    /// will be told it missed some then. Says how many channels.
    pub(crate) fn lost(&mut self, server: &ServerKey) -> usize {
        let mut channels = 0;
        for (key, wanted) in self.wanted.iter_mut() {
            if key.server == *server {
                wanted.live = false;
                channels += 1;
            }
        }
        for ((_, key), subscription) in self.subscriptions.iter_mut() {
            if key.server == *server {
                subscription.gap = Gap::Pending;
            }
        }
        channels
    }

    /// The channels on `server` some version wants now.
    pub(crate) fn wanted_on(&self, server: &ServerKey) -> Vec<Arc<ChannelKey>> {
        self.wanted
            .keys()
            .filter(|key| key.server == *server)
            .cloned()
            .collect()
    }

    /// One version fewer wants `key`: when none does, Redis is told.
    fn release(&mut self, key: &Arc<ChannelKey>) {
        let Some(wanted) = self.wanted.get_mut(key) else {
            return;
        };
        wanted.versions -= 1;
        if wanted.versions == 0 {
            self.wanted.remove(key);
            if let Some(link) = self.links.get(&key.server) {
                link.touch();
            }
        }
    }
}

impl Subscription {
    /// Puts `event` at the end of the queue. A message that would take
    /// what waits past `buffer` drops everything waiting, itself too,
    /// and puts `onMissed` next: says how many messages were dropped.
    /// `onMissed` after `onMissed` would say nothing more, so it's one.
    fn push(&mut self, event: Event, buffer: usize) -> Option<usize> {
        match event {
            Event::Missed => {
                if !matches!(self.queue.back(), Some(Event::Missed)) {
                    self.queue.push_back(Event::Missed);
                }
                None
            }
            Event::Message { channel, text } => {
                if self.bytes.saturating_add(text.len()) > buffer {
                    let dropped = 1 + self
                        .queue
                        .iter()
                        .filter(|e| matches!(e, Event::Message { .. }))
                        .count();
                    self.queue.clear();
                    self.bytes = 0;
                    self.queue.push_back(Event::Missed);
                    return Some(dropped);
                }
                self.bytes += text.len();
                self.queue.push_back(Event::Message { channel, text });
                None
            }
        }
    }
}

/// A message has come on `key`, with `payload` as the server sent it:
/// put in each queue subscribed to it, or, when it's over
/// `subscriptions.message` or isn't UTF-8 text, logged and put there as
/// a loss. `channel` is the channel it came on, which for a pattern is
/// the one that matched.
pub(crate) fn message_arrived(key: &Arc<ChannelKey>, channel: String, payload: Vec<u8>) {
    let Some(server) = server() else { return };
    let limits = server.limits;
    let text = if payload.len() > limits.message {
        server.log.line(
            Level::Warning,
            &format!(
                "a message on the channel `{}` wasn't delivered: it's {}, over `subscriptions.message` ({}), so its `onMissed` runs",
                key.name,
                skate_config::show_size(payload.len() as u64),
                skate_config::show_size(limits.message as u64)
            ),
        );
        None
    } else {
        match String::from_utf8(payload) {
            Ok(text) => Some(text),
            Err(_) => {
                server.log.line(
                    Level::Warning,
                    &format!(
                        "a message on the channel `{}` wasn't delivered: it isn't UTF-8 text, so its `onMissed` runs",
                        key.name
                    ),
                );
                None
            }
        }
    };
    let mut overflowed = Vec::new();
    let ready = {
        let mut state = server.state();
        match &text {
            Some(text) => state.arrived(
                key,
                || Event::Message {
                    channel: channel.clone(),
                    text: text.clone(),
                },
                limits,
                &mut overflowed,
            ),
            None => state.arrived(key, || Event::Missed, limits, &mut overflowed),
        }
    };
    say_overflowed(server, overflowed);
    server.hand_over(ready);
}

/// Logs the queues that overflowed, one line each.
pub(crate) fn say_overflowed(server: &Server, overflowed: Vec<(String, usize)>) {
    for (name, dropped) in overflowed {
        let messages = if dropped == 1 { "message" } else { "messages" };
        server.log.line(
            Level::Warning,
            &format!(
                "the channel `{name}` fell behind: {dropped} {messages} waiting past `subscriptions.buffer` ({}) were dropped, and its `onMissed` runs next",
                skate_config::show_size(server.limits.buffer as u64)
            ),
        );
    }
}

/// `channel.subscribe(…)` on a server: records the subscription of
/// `version` and, for a channel no version wanted yet, asks the server
/// (Redis, or Postgres with `LISTEN`), waiting until it acknowledges,
/// the connection can't be had, or `wait` (or the run's `deadline`)
/// passes. Not live by then, its `onMissed` runs once it is.
pub(crate) fn subscribe(
    key: &Arc<ChannelKey>,
    settings: Option<Arc<redis::Settings>>,
    wait: Duration,
    version: u64,
    handlers: Handlers,
    maximum: usize,
    deadline: Option<Instant>,
) -> Result<(), Trap> {
    let Some(server) = server() else {
        return Ok(());
    };
    let mut state = server.state();
    if state.stopped {
        return Ok(());
    }
    let at = (version, Arc::clone(key));
    if let Some(subscription) = state.subscriptions.get_mut(&at) {
        subscription.handlers = handlers;
        return Ok(());
    }
    if !state.wanted.contains_key(key) && state.wanted.len() >= maximum {
        return Err(over_maximum(&key.name, maximum));
    }
    let wanted = state.wanted.entry(Arc::clone(key)).or_insert(Wanted {
        versions: 0,
        live: false,
        settings,
    });
    wanted.versions += 1;
    let live = wanted.live;
    let link = match state.links.get(&key.server) {
        Some(link) => Arc::clone(link),
        None => {
            let link = Link::start(key.server.clone()).map_err(|error| {
                crate::panic(format!(
                    "couldn't start a thread for the subscriber connection to {}: {error}",
                    key.server.shown()
                ))
            })?;
            state.links.insert(key.server.clone(), Arc::clone(&link));
            link
        }
    };
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    state.subscriptions.insert(
        at.clone(),
        Subscription {
            handlers,
            queue: VecDeque::new(),
            bytes: 0,
            out: false,
            gap: if live { Gap::None } else { Gap::Waiting },
            generation,
        },
    );
    link.touch();
    server.changed.notify_all();
    if live {
        return Ok(());
    }
    let now = Instant::now();
    let mut until = now.checked_add(wait).unwrap_or(now);
    if let Some(deadline) = deadline {
        until = until.min(deadline);
    }
    loop {
        let waiting = state
            .subscriptions
            .get(&at)
            .is_some_and(|s| s.gap == Gap::Waiting && s.generation == generation);
        let left = until.saturating_duration_since(Instant::now());
        if !waiting || link.unreachable() || left.is_zero() {
            break;
        }
        state = server
            .changed
            .wait_timeout(state, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    if let Some(subscription) = state.subscriptions.get_mut(&at)
        && subscription.gap == Gap::Waiting
    {
        subscription.gap = Gap::Pending;
    }
    Ok(())
}

/// `channel.unsubscribe()` on a server: `version`'s subscription and
/// whatever waits in its queue go; Redis is told once no version wants
/// the channel.
pub(crate) fn unsubscribe(key: &Arc<ChannelKey>, version: u64) {
    let Some(server) = server() else { return };
    let mut state = server.state();
    if state
        .subscriptions
        .remove(&(version, Arc::clone(key)))
        .is_some()
    {
        state.release(key);
    }
}

/// `channel.subscribed` on a server.
pub(crate) fn subscribed(key: &Arc<ChannelKey>, version: u64) -> bool {
    server().is_some_and(|server| {
        server
            .state()
            .subscriptions
            .contains_key(&(version, Arc::clone(key)))
    })
}

/// The version new requests start on from now: `version`.
pub fn serving(version: u64) {
    if let Some(server) = server() {
        server.state().current = version;
    }
}

/// How many subscriptions each version holds, for `skate serve status`.
pub fn subscriptions() -> std::collections::BTreeMap<u64, usize> {
    let mut counts = std::collections::BTreeMap::new();
    if let Some(server) = server() {
        for (version, _) in server.state().subscriptions.keys() {
            *counts.entry(*version).or_default() += 1;
        }
    }
    counts
}

/// Version `version`'s `onStart` returned `ok`: its queues run from now
/// on, the messages they held first.
pub fn go_live(version: u64) {
    let Some(server) = server() else { return };
    let mut state = server.state();
    state.live.insert(version);
    let queues: Vec<(Arc<ChannelKey>, u64)> = state
        .subscriptions
        .iter()
        .filter(|((v, _), _)| *v == version)
        .map(|((_, key), s)| (Arc::clone(key), s.generation))
        .collect();
    let ready: Vec<Delivery> = queues
        .into_iter()
        .filter_map(|(key, generation)| state.ready(version, &key, generation))
        .collect();
    drop(state);
    server.hand_over(ready);
}

/// Lets go of every subscription version `version` made: it was released
/// after a reload, or failed to load. Says which channels, by name, in
/// order.
pub fn drop_version(version: u64) -> Vec<String> {
    let Some(server) = server() else {
        return Vec::new();
    };
    let mut state = server.state();
    state.live.remove(&version);
    let keys: Vec<Arc<ChannelKey>> = state
        .subscriptions
        .keys()
        .filter(|(v, _)| *v == version)
        .map(|(_, key)| Arc::clone(key))
        .collect();
    let mut names = Vec::new();
    for key in keys {
        state.subscriptions.remove(&(version, Arc::clone(&key)));
        state.release(&key);
        names.push(key.name.clone());
    }
    names.sort();
    names
}

/// What shutting down let go of: each version's subscriptions, by name,
/// and how many messages were waiting their turn.
#[derive(Debug, Default)]
pub struct Stopped {
    pub subscriptions: Vec<(u64, Vec<String>)>,
    pub discarded: usize,
}

/// The server is shutting down: the subscriber connections close, and
/// nothing more runs; a turn already running finishes. Says what was let
/// go of.
pub fn stop() -> Stopped {
    let Some(server) = server() else {
        return Stopped::default();
    };
    let mut state = server.state();
    state.stopped = true;
    let mut by_version: HashMap<u64, Vec<String>> = HashMap::new();
    let mut discarded = 0;
    for ((version, key), subscription) in state.subscriptions.drain() {
        discarded += subscription
            .queue
            .iter()
            .filter(|e| matches!(e, Event::Message { .. }))
            .count();
        by_version
            .entry(version)
            .or_default()
            .push(key.name.clone());
    }
    state.wanted.clear();
    for link in state.links.values() {
        link.touch();
    }
    drop(state);
    server.changed.notify_all();
    let mut subscriptions: Vec<(u64, Vec<String>)> = by_version
        .into_iter()
        .map(|(version, mut names)| {
            names.sort();
            (version, names)
        })
        .collect();
    subscriptions.sort();
    Stopped {
        subscriptions,
        discarded,
    }
}

/// As a queue's turn starts on a worker: what it runs, or `None` if the
/// subscription has gone (or been made again) since it was handed over.
/// Either way, call [`finished`] once it's done with.
pub fn take(delivery: &Delivery) -> Option<Item> {
    let server = server()?;
    let mut state = server.state();
    if state.stopped {
        return None;
    }
    let subscription = state
        .subscriptions
        .get_mut(&(delivery.version, Arc::clone(&delivery.key)))
        .filter(|s| s.generation == delivery.generation)?;
    let event = subscription.queue.pop_front()?;
    if let Event::Message { text, .. } = &event {
        subscription.bytes -= text.len();
    }
    let handlers = &subscription.handlers;
    let function = match event {
        Event::Message { .. } => Arc::clone(&handlers.on_message),
        Event::Missed => Arc::clone(&handlers.on_missed),
    };
    Some(Item {
        name: delivery.key.name.clone(),
        event,
        context: Arc::clone(&handlers.context),
        function,
    })
}

/// A queue's turn has ended (or never began): its next turn, if it has
/// one, is handed over, at once on the version requests start on, after
/// a pause on another.
pub fn finished(delivery: &Delivery) {
    let Some(server) = server() else { return };
    let mut state = server.state();
    let at = (delivery.version, Arc::clone(&delivery.key));
    match state.subscriptions.get_mut(&at) {
        Some(subscription) if subscription.generation == delivery.generation => {
            subscription.out = false;
        }
        _ => return,
    }
    if delivery.version != state.current {
        state.retry.push((
            delivery.version,
            Arc::clone(&delivery.key),
            delivery.generation,
        ));
        drop(state);
        server.changed.notify_all();
        return;
    }
    let ready = state.ready(delivery.version, &delivery.key, delivery.generation);
    drop(state);
    server.hand_over(ready.into_iter().collect());
}

/// A turn the server couldn't run (its queue was full, or its version
/// was being let go of): handed over again shortly, its messages waiting
/// in the queue meanwhile.
pub fn give_back(delivery: Delivery) {
    let Some(server) = server() else { return };
    let mut state = server.state();
    let at = (delivery.version, Arc::clone(&delivery.key));
    match state.subscriptions.get_mut(&at) {
        Some(subscription) if subscription.generation == delivery.generation => {
            subscription.out = false;
        }
        _ => return,
    }
    state
        .retry
        .push((delivery.version, delivery.key, delivery.generation));
    drop(state);
    server.changed.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_subscription() -> Subscription {
        let frozen = Arc::new(FrozenValue::freeze(&skate_vm::Value::Null).unwrap());
        Subscription {
            handlers: Handlers {
                context: Arc::clone(&frozen),
                on_message: Arc::clone(&frozen),
                on_missed: frozen,
            },
            queue: VecDeque::new(),
            bytes: 0,
            out: false,
            gap: Gap::None,
            generation: 1,
        }
    }

    fn message(text: &str) -> Event {
        Event::Message {
            channel: "orders".into(),
            text: text.into(),
        }
    }

    fn shown(subscription: &Subscription) -> Vec<String> {
        subscription
            .queue
            .iter()
            .map(|e| match e {
                Event::Message { text, .. } => text.clone(),
                Event::Missed => "missed".into(),
            })
            .collect()
    }

    /// A buffer of 10 bytes holds messages of 4, 4 and 2 (exactly 10, so
    /// nothing is lost); one byte more drops all four and puts one
    /// `onMissed` next, and what arrives after it waits behind it.
    #[test]
    fn a_lane_holds_up_to_its_buffer_and_drops_everything_past_it() {
        let mut subscription = create_subscription();
        assert_eq!(subscription.push(message("aaaa"), 10), None);
        assert_eq!(subscription.push(message("bbbb"), 10), None);
        assert_eq!(subscription.push(message("cc"), 10), None);
        assert_eq!(shown(&subscription), ["aaaa", "bbbb", "cc"]);
        assert_eq!(subscription.push(message("d"), 10), Some(4));
        assert_eq!(shown(&subscription), ["missed"]);
        assert_eq!(subscription.bytes, 0);
        assert_eq!(subscription.push(message("e"), 10), None);
        assert_eq!(shown(&subscription), ["missed", "e"]);
    }

    /// Two losses in a row are one `onMissed`; a message between them
    /// keeps them two.
    #[test]
    fn missed_after_missed_is_one() {
        let mut subscription = create_subscription();
        subscription.push(Event::Missed, 10);
        subscription.push(Event::Missed, 10);
        assert_eq!(shown(&subscription), ["missed"]);
        subscription.push(message("a"), 10);
        subscription.push(Event::Missed, 10);
        assert_eq!(shown(&subscription), ["missed", "a", "missed"]);
    }
}
