//! `@skate.channel`: Redis pub/sub channels whose messages each run a
//! function (decisions: *WebSockets and pub/sub*, 19 to 26, 33 and 35;
//! *Application value*, 9 to 11). Nothing in a run waits for a message:
//! the runtime holds the connection, and each message starts a run of
//! its own, as a request does.
//!
//! A `Channel` is a description, as a `Redis` is: `Channel.configure`
//! reads it and does no I/O. Its identity is the server, the name and
//! whether the name is a pattern ([`ChannelKey`]), so two `Channel`s
//! configured alike are one channel: subscribing with the second
//! replaces the first's subscription, and either says it's `subscribed`.
//!
//! Subscriptions are kept in one of two places, as timers are:
//!
//! - **A server's** ([`serve`]): one connection per Redis server per
//!   process, always read, each message waiting its turn in its
//!   channel's queue and run on a worker, on the version that subscribed.
//! - **A test's**, per thread, once it calls `interceptChannels()`: a
//!   `publish` runs the subscribers there, each as a run of its own
//!   inside the test's. On a Redis at once, and nothing goes to the
//!   server; on Postgres the `pg_notify` still goes through the test's
//!   connection, which listens, so the database decides when it's heard
//!   (at commit, inside a transaction). Without it, `subscribe` and
//!   `publish` panic: a test never reaches a real server by accident.

mod listener;
pub mod serve;
mod subscriber;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use skate_log::Level;
use skate_vm::{Args, FrozenValue, Resource, Trap, TrapKind, Value, Vm};

use crate::redis::{self, Url};
use crate::timers::{Keeping, keep};
use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.channel.Channel.configure", configure),
    ("@skate.channel.Channel.subscribe", subscribe),
    ("@skate.channel.Channel.unsubscribe", unsubscribe),
    ("@skate.channel.Channel.subscribed", subscribed),
    ("@skate.channel.Channel.publish", publish),
    ("@skate.channel.PublishError.message", publish_error_message),
    ("@skate.test.interceptChannels", intercept_channels),
    ("@skate.test.loseMessages", lose_messages),
];

/// The limits of `[profiles.<name>.subscriptions]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How many channels may be subscribed at once in the process.
    pub maximum: usize,
    /// Bytes: the largest message delivered.
    pub message: usize,
    /// Bytes: what may wait for its turn on one channel.
    pub buffer: usize,
}

impl Limits {
    /// The built-in profiles' defaults.
    const DEFAULT: Limits = Limits {
        maximum: 10_000,
        message: 64 << 10,
        buffer: 1 << 20,
    };

    /// The profile's settings.
    pub fn of(settings: &skate_config::SubscriptionSettings) -> Limits {
        let bytes = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
        Limits {
            maximum: settings.maximum,
            message: bytes(settings.message),
            buffer: bytes(settings.buffer),
        }
    }
}

static PROCESS_LIMITS: Mutex<Limits> = Mutex::new(Limits::DEFAULT);

thread_local! {
    static THREAD_LIMITS: Cell<Option<Limits>> = const { Cell::new(None) };
    static TEST: RefCell<Test> = RefCell::new(Test::default());
}

/// Sets `[profiles.<name>.subscriptions]`: for the process, or
/// (`thread`) for this thread only, as a harness running several
/// projects at once does.
pub fn set_limits(limits: Limits, thread: bool) {
    if thread {
        THREAD_LIMITS.with(|l| l.set(Some(limits)));
    } else {
        *PROCESS_LIMITS.lock().unwrap_or_else(|e| e.into_inner()) = limits;
    }
}

fn limits() -> Limits {
    THREAD_LIMITS
        .with(Cell::get)
        .unwrap_or_else(|| *PROCESS_LIMITS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The server a channel is on, as far as the connection that listens is
/// concerned: where it is, who connects, and what verifies it. A Redis
/// server's subscriber connection, or a Postgres database's listener,
/// one per database URL.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ServerKey {
    Redis {
        url: Url,
        root_certificate: Option<String>,
    },
    Postgres {
        url: String,
    },
}

impl ServerKey {
    /// The server as a log line shows it: no password.
    pub(crate) fn shown(&self) -> String {
        match self {
            ServerKey::Redis { url, .. } => url.shown(),
            ServerKey::Postgres { url } => skate_vm::redact_url(url),
        }
    }
}

/// A channel's identity: its server, its name, and whether the name is
/// a pattern (a literal `a*` and a pattern `a*` are two channels).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ChannelKey {
    pub server: ServerKey,
    pub name: String,
    pub pattern: bool,
}

/// What a `Channel` handle describes: its identity, and the `Redis` or
/// `Database` it was made from, whose connection a `publish` goes on.
struct Description {
    key: Arc<ChannelKey>,
    server: Server,
}

/// The handle a channel was configured with: its id (the run's
/// connection is kept by it) and its settings.
enum Server {
    Redis {
        id: u64,
        settings: Arc<redis::Settings>,
    },
    Postgres {
        id: u64,
        url: String,
    },
}

fn descriptions() -> &'static Mutex<HashMap<u64, Arc<Description>>> {
    static DESCRIPTIONS: OnceLock<Mutex<HashMap<u64, Arc<Description>>>> = OnceLock::new();
    DESCRIPTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Forgets the descriptions of the `Channel` handles `ids`, whose run
/// has ended (see [`crate::end_run`]). A subscription made with one
/// keeps what it needs itself.
pub(crate) fn forget(ids: &[u64]) {
    let mut all = descriptions().lock().unwrap_or_else(|e| e.into_inner());
    for id in ids {
        all.remove(id);
    }
}

/// Forgets these `Channel` handles' descriptions (see [`crate::retire`]).
pub(crate) fn retire(resources: &[Resource]) {
    let ids: Vec<u64> = resources
        .iter()
        .filter(|r| r.kind == "Channel")
        .map(|r| r.id)
        .collect();
    forget(&ids);
}

/// How many `Channel` handles' descriptions the process keeps: for a
/// test that configuring one in every request doesn't make it grow.
#[doc(hidden)]
pub fn kept() -> usize {
    descriptions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len()
}

/// Postgres's longest identifier, which a channel name is there.
const POSTGRES_NAME_BYTES: usize = 63;

/// The most a Postgres notification's name and text may hold together:
/// the payload must be under 8,000 bytes in the default build, and this
/// leaves the name's room inside that, with some to spare.
const POSTGRES_NOTIFY_BYTES: usize = 7_900;

/// `Channel.configure(server, name, pattern)`: the description checked,
/// no I/O.
fn configure(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Resource(server) = vm.arg(args, 0).clone() else {
        return Err(wrong(
            "a channel's server that isn't a `Redis` or a `Database`",
        ));
    };
    let name = vm.arg(args, 1).as_str().to_string();
    let pattern = vm.arg(args, 2).as_bool();
    let refused = |vm: &Vm<'_>, reason: String| {
        let error = vm.std_record("ConfigurationError", &[("reason", Value::str(reason))]);
        Ok(Value::failure(error, Vec::new()))
    };
    if name.is_empty() {
        return refused(
            vm,
            "a channel's name is empty: name the channel, such as `'orders'`".to_string(),
        );
    }
    let (key, handle) = match server.kind.as_str() {
        "Redis" => {
            let Some(settings) = redis::settings_of(server.id) else {
                return Err(wrong("a `Redis` with no settings"));
            };
            let key = ServerKey::Redis {
                url: settings.url.clone(),
                root_certificate: settings.root_certificate.clone(),
            };
            (
                key,
                Server::Redis {
                    id: server.id,
                    settings,
                },
            )
        }
        "Database" => {
            if let Some(reason) = database_refusal(&server.settings, &name, pattern) {
                return refused(vm, reason);
            }
            let url = server.settings.clone();
            (
                ServerKey::Postgres { url: url.clone() },
                Server::Postgres { id: server.id, url },
            )
        }
        _ => {
            return Err(wrong(
                "a channel's server that isn't a `Redis` or a `Database`",
            ));
        }
    };
    let key = Arc::new(ChannelKey {
        server: key,
        name,
        pattern,
    });
    let shown = format!(
        "{} {}{}",
        key.server.shown(),
        key.name,
        if pattern { " (pattern)" } else { "" }
    );
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    descriptions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            id,
            Arc::new(Description {
                key,
                server: handle,
            }),
        );
    crate::configured("Channel", id);
    Ok(Value::Resource(Rc::new(Resource {
        id,
        kind: "Channel".to_string(),
        settings: shown,
        ty: None,
    })))
}

/// Why a channel on a `Database` can't be made, if it can't: SQLite has
/// no channels, Postgres has no patterns, and a Postgres channel's name
/// is an identifier (63 bytes at most, no NUL). Each says what to do
/// instead.
fn database_refusal(url: &str, name: &str, pattern: bool) -> Option<String> {
    if !crate::postgres::is_postgres(url) {
        return Some("a SQLite database has no channels, since nothing else can listen to it: put the channel on a `Redis`, `Channel.configure(cache, …)`, or on a Postgres `Database`".to_string());
    }
    if pattern {
        return Some("only a `Redis` can take a pattern: Postgres listens to channels by their exact names, so name each channel, or put them on a `Redis`".to_string());
    }
    if name.len() > POSTGRES_NAME_BYTES {
        return Some(format!(
            "`{name}` is {} bytes, and Postgres names a channel in at most {POSTGRES_NAME_BYTES}: use a shorter name",
            name.len()
        ));
    }
    if name.contains('\0') {
        return Some(
            "a Postgres channel's name can't hold a NUL character (`\\0`): leave it out"
                .to_string(),
        );
    }
    None
}

/// The description of the `Channel` at argument 0.
fn description(vm: &Vm<'_>, args: Args) -> Result<Arc<Description>, Trap> {
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a `Channel` function given something else"));
    };
    if resource.kind != "Channel" {
        return Err(wrong("a `Channel` function given something else"));
    }
    descriptions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&resource.id)
        .cloned()
        .ok_or_else(|| wrong("a `Channel` with no description"))
}

/// What a subscription calls, kept as `subscribe` was given them.
#[derive(Clone)]
pub(crate) struct Handlers {
    pub context: Arc<FrozenValue>,
    pub on_message: Arc<FrozenValue>,
    pub on_missed: Arc<FrozenValue>,
}

/// One more channel than `subscriptions.maximum` lets the process hold.
pub(crate) fn over_maximum(name: &str, maximum: usize) -> Trap {
    let profile = crate::process::profile();
    panic(format!(
        "this process can't subscribe to `{name}`: it already holds as many channels as `subscriptions.maximum` allows ({maximum}). Unsubscribe from channels you no longer need, or subscribe to one channel and put what varies in the message, or raise it under `[profiles.{profile}.subscriptions]` in `skate.toml`"
    ))
}

/// Says where a `Channel` can be used: under a server, or in a test that
/// intercepts channels.
fn no_server(what: &str) -> Trap {
    panic(format!(
        "`{what}` needs a server to reach, and outside `skate serve` there's none: in a test, call `interceptChannels()` from `@skate.test` first, and a `publish` then runs this test's subscribers at once, with nothing sent to the server"
    ))
}

/// `channel.subscribe(context, onMessage, onMissed)`.
fn subscribe(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let description = description(vm, args)?;
    let kept = Keeping::subscription(&description.key.name);
    let handlers = Handlers {
        context: keep(vm, vm.arg(args, 1), &kept, "context")?,
        on_message: keep(vm, vm.arg(args, 2), &kept, "onMessage")?,
        on_missed: keep(vm, vm.arg(args, 3), &kept, "onMissed")?,
    };
    let limits = limits();
    if intercepting() {
        return TEST.with(|test| {
            let mut test = test.borrow_mut();
            let key = &description.key;
            match test.subscriptions.iter_mut().find(|(k, _)| k == key) {
                Some((_, held)) => *held = handlers,
                None => {
                    if test.subscriptions.len() >= limits.maximum {
                        return Err(over_maximum(&key.name, limits.maximum));
                    }
                    test.subscriptions.push((Arc::clone(key), handlers));
                }
            }
            Ok(Value::Null)
        });
    }
    if !serve::active() {
        return Err(no_server("subscribe"));
    }
    // How long `subscribe` waits for the server to have it: a Redis's
    // `timeout`, or as long as connecting to the database may take.
    let (settings, wait) = match &description.server {
        Server::Redis { settings, .. } => (Some(Arc::clone(settings)), settings.timeout),
        Server::Postgres { url, .. } => (None, crate::postgres::connect_within(url)),
    };
    serve::subscribe(
        &description.key,
        settings,
        wait,
        crate::timers::version(),
        handlers,
        limits.maximum,
        vm.deadline(),
    )?;
    Ok(Value::Null)
}

/// `channel.unsubscribe()`.
fn unsubscribe(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let description = description(vm, args)?;
    if intercepting() {
        TEST.with(|test| {
            test.borrow_mut()
                .subscriptions
                .retain(|(key, _)| *key != description.key);
        });
    } else if serve::active() {
        serve::unsubscribe(&description.key, crate::timers::version());
    }
    Ok(Value::Null)
}

/// `channel.subscribed`.
fn subscribed(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let description = description(vm, args)?;
    let subscribed = if intercepting() {
        TEST.with(|test| {
            test.borrow()
                .subscriptions
                .iter()
                .any(|(key, _)| *key == description.key)
        })
    } else {
        serve::active() && serve::subscribed(&description.key, crate::timers::version())
    };
    Ok(Value::Bool(subscribed))
}

/// `channel.publish(text)`.
fn publish(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let description = description(vm, args)?;
    let text = vm.arg(args, 1).as_str().to_string();
    let key = &description.key;
    if key.pattern {
        return Ok(publish_error(
            vm,
            &key.name,
            format!(
                "`{}` is a pattern, which can be subscribed to but not published to: publish to one of the channels it matches, configured without `pattern`",
                key.name
            ),
        ));
    }
    // Refused before anything is sent, under `interceptChannels` too, so a
    // test finds what a server would refuse.
    let bytes = key.name.len() + text.len();
    if matches!(description.server, Server::Postgres { .. }) && bytes > POSTGRES_NOTIFY_BYTES {
        return Ok(publish_error(
            vm,
            &key.name,
            format!(
                "the channel's name and the text are {bytes} bytes together, and a Postgres notification holds at most 7,900: publish an id, and let each process read the rest from the database"
            ),
        ));
    }
    if intercepting() {
        // On Postgres the message still goes through the database, so
        // that a transaction decides when it's heard, as it would under
        // a server.
        if let Server::Postgres { id, url } = &description.server {
            let heard = crate::postgres::notify_and_hear(*id, url, vm.deadline(), &key.name, &text);
            return match heard {
                Ok(heard) => {
                    deliver_heard(vm, url, heard)?;
                    Ok(Value::Null)
                }
                Err(failed) => Ok(publish_error(
                    vm,
                    &key.name,
                    postgres_failed(vm, url, failed)?,
                )),
            };
        }
        deliver_here(vm, key, &text)?;
        return Ok(Value::Null);
    }
    if !serve::active() {
        return Err(no_server("publish"));
    }
    let failed = match &description.server {
        Server::Redis { id, settings } => redis::publish(vm, *id, settings, &key.name, &text)?,
        Server::Postgres { id, url } => {
            match crate::postgres::notify(*id, url, vm.deadline(), &key.name, &text) {
                Ok(()) => None,
                Err(failed) => Some(postgres_failed(vm, url, failed)?),
            }
        }
    };
    match failed {
        None => Ok(Value::Null),
        Some(reason) => Ok(publish_error(vm, &key.name, reason)),
    }
}

/// Why a publish to Postgres failed, or the run's timeout.
fn postgres_failed(
    vm: &Vm<'_>,
    url: &str,
    failed: crate::postgres::Failed,
) -> Result<String, Trap> {
    use crate::postgres::Failed;
    match failed {
        Failed::Timeout => Err(crate::postgres::timeout(vm)),
        Failed::Stopped(trap) => Err(trap),
        Failed::Connect(reason) => Ok(format!(
            "couldn't connect to {}: {reason}",
            skate_vm::redact_url(url)
        )),
        Failed::Query { reason, .. } => Ok(format!("Postgres refused it: {reason}")),
    }
}

fn publish_error(vm: &Vm<'_>, channel: &str, reason: String) -> Value {
    let error = vm.std_record(
        "PublishError",
        &[
            ("channel", Value::str(channel)),
            ("reason", Value::str(reason)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// `PublishError.message`: what failed, and why.
fn publish_error_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0).clone();
    let channel = vm.field(&error, "channel").as_str().to_string();
    let reason = vm.field(&error, "reason").as_str().to_string();
    Ok(Value::str(format!(
        "publishing to the channel `{channel}` failed: {reason}"
    )))
}

// ---- a test's channels ----

/// A test's subscriptions, on its own thread, in the order they were
/// made: the order a publish that several match runs them in.
#[derive(Default)]
struct Test {
    intercepting: bool,
    subscriptions: Vec<(Arc<ChannelKey>, Handlers)>,
}

fn intercepting() -> bool {
    TEST.with(|test| test.borrow().intercepting)
}

/// The channels this thread's runs subscribed to outside a server, by
/// name, in the order they were made, now let go of.
pub(crate) fn drop_here() -> Vec<String> {
    TEST.with(|test| {
        std::mem::take(&mut test.borrow_mut().subscriptions)
            .into_iter()
            .map(|(key, _)| key.name.clone())
            .collect()
    })
}

/// A test has ended: the next intercepts nothing and has no
/// subscriptions.
pub(crate) fn release_test() {
    TEST.with(|test| *test.borrow_mut() = Test::default());
}

/// `interceptChannels()`.
fn intercept_channels(_vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    if serve::active() {
        return Err(panic(
            "`interceptChannels` works only under `skate test`, where it keeps a test's channels off the network",
        ));
    }
    TEST.with(|test| test.borrow_mut().intercepting = true);
    Ok(Value::Null)
}

/// `loseMessages(channel)`: the subscription's `onMissed`, at once.
fn lose_messages(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let description = description(vm, args)?;
    let key = &description.key;
    let found = TEST.with(|test| {
        test.borrow()
            .subscriptions
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, handlers)| handlers.clone())
    });
    let Some(handlers) = found else {
        return Err(panic(format!(
            "`loseMessages` was given the channel `{}`, which this test hasn't subscribed to: call `interceptChannels()`, then subscribe to it (as the app's `onStart` does) before losing its messages",
            key.name
        )));
    };
    run_here(vm, &key.name, &handlers, None)
}

/// A publish under `interceptChannels`: every subscription of this test
/// that hears `key` runs, in the order they were made, each at once as a
/// run of its own. A message over `subscriptions.message` is lost, as a
/// server's would be, and runs `onMissed` instead.
fn deliver_here(vm: &mut Vm<'_>, key: &ChannelKey, text: &str) -> Result<(), Trap> {
    let hearing: Vec<(String, Handlers)> = TEST.with(|test| {
        test.borrow()
            .subscriptions
            .iter()
            .filter(|(k, _)| hears(k, key))
            .map(|(k, handlers)| (k.name.clone(), handlers.clone()))
            .collect()
    });
    let lost = text.len() > limits().message;
    for (name, handlers) in hearing {
        let message = (!lost).then_some((key.name.as_str(), text));
        run_here(vm, &name, &handlers, message)?;
    }
    Ok(())
}

/// What a test's connection to the Postgres database at `url` heard
/// itself publish, each delivered as [`deliver_here`] delivers a
/// publish.
fn deliver_heard(vm: &mut Vm<'_>, url: &str, heard: Vec<(String, String)>) -> Result<(), Trap> {
    for (name, text) in heard {
        let key = ChannelKey {
            server: ServerKey::Postgres {
                url: url.to_string(),
            },
            name,
            pattern: false,
        };
        deliver_here(vm, &key, &text)?;
    }
    Ok(())
}

/// A transaction on the Postgres database `id` (at `url`) has committed:
/// under `interceptChannels`, what it published is heard now, in the
/// order Postgres delivers it.
pub(crate) fn deliver_committed(vm: &mut Vm<'_>, id: u64, url: &str) -> Result<(), Trap> {
    if !intercepting() {
        return Ok(());
    }
    deliver_heard(vm, url, crate::postgres::heard(id))
}

/// Whether a subscription to `subscribed` hears a message published to
/// the channel `to`: the same channel, or a pattern on its server that
/// matches its name.
fn hears(subscribed: &ChannelKey, to: &ChannelKey) -> bool {
    if subscribed.server != to.server {
        return false;
    }
    if subscribed.pattern {
        glob(subscribed.name.as_bytes(), to.name.as_bytes())
    } else {
        subscribed.name == to.name
    }
}

/// One of a test's handlers, run inside the test's run as a run of its
/// own: `onMessage` with the message, or `onMissed` without one. A
/// failure is logged with the channel, as a server logs it; only a bug
/// in Skate stops the test.
fn run_here(
    vm: &mut Vm<'_>,
    name: &str,
    handlers: &Handlers,
    message: Option<(&str, &str)>,
) -> Result<Value, Trap> {
    let context = handlers.context.thaw();
    let (function, argument, which) = match message {
        Some((channel, text)) => (
            handlers.on_message.thaw(),
            message_value(vm, channel, text),
            "onMessage",
        ),
        None => (handlers.on_missed.thaw(), Value::str(name), "onMissed"),
    };
    match crate::stopping_writers(|| vm.call_value_as_run(&function, vec![argument, context])) {
        Ok(value) => {
            if let Some(failure) = vm.failure(&value) {
                let said = failure.message.unwrap_or(failure.rendered);
                vm.log(Level::Error, &failed(which, name, &said));
            }
            Ok(Value::Null)
        }
        Err(trap) if trap.kind == TrapKind::Internal => Err(trap),
        Err(trap) => {
            vm.log(Level::Error, &failed(which, name, &trap.message));
            Ok(Value::Null)
        }
    }
}

/// The `ChannelMessage` a handler is given.
pub fn message_value(vm: &Vm<'_>, channel: &str, text: &str) -> Value {
    vm.std_record(
        "ChannelMessage",
        &[("channel", Value::str(channel)), ("text", Value::str(text))],
    )
}

/// The log line for a handler that failed: which function, and the
/// channel it was subscribed to.
pub fn failed(which: &str, channel: &str, said: &str) -> String {
    format!("`{which}` for the channel `{channel}` failed: {said}")
}

/// Whether `text` matches the Redis glob `pattern`, as `PSUBSCRIBE`
/// matches one: `*` any run of bytes, `?` any one byte, `[abc]`, `[^a]`
/// and `[a-z]` one of a set, and `\` taking the next byte as it is.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    // Where to go back to after a `*`: the pattern after it, and the
    // next byte of text it could stop at.
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() {
            match pattern[p] {
                b'*' => {
                    star = Some((p + 1, t));
                    p += 1;
                    continue;
                }
                b'?' => {
                    p += 1;
                    t += 1;
                    continue;
                }
                b'[' => {
                    if let Some((matched, after)) = class(pattern, p, text[t])
                        && matched
                    {
                        p = after;
                        t += 1;
                        continue;
                    }
                }
                b'\\' if p + 1 < pattern.len() => {
                    if pattern[p + 1] == text[t] {
                        p += 2;
                        t += 1;
                        continue;
                    }
                }
                byte => {
                    if byte == text[t] {
                        p += 1;
                        t += 1;
                        continue;
                    }
                }
            }
        }
        match star {
            Some((after, at)) => {
                p = after;
                t = at + 1;
                star = Some((after, at + 1));
            }
            None => return false,
        }
    }
    pattern[p..].iter().all(|&b| b == b'*')
}

/// A `[…]` class starting at `pattern[at]`: whether `byte` is in it, and
/// where the pattern goes on after it. An unclosed class runs to the end
/// of the pattern, as Redis reads one.
fn class(pattern: &[u8], at: usize, byte: u8) -> Option<(bool, usize)> {
    let mut p = at + 1;
    let not = pattern.get(p) == Some(&b'^');
    if not {
        p += 1;
    }
    let mut matched = false;
    while p < pattern.len() && pattern[p] != b']' {
        if pattern[p] == b'\\' && p + 1 < pattern.len() {
            matched |= pattern[p + 1] == byte;
            p += 2;
        } else if p + 2 < pattern.len() && pattern[p + 1] == b'-' && pattern[p + 2] != b']' {
            let (low, high) = (
                pattern[p].min(pattern[p + 2]),
                pattern[p].max(pattern[p + 2]),
            );
            matched |= (low..=high).contains(&byte);
            p += 3;
        } else {
            matched |= pattern[p] == byte;
            p += 1;
        }
    }
    let after = (p + 1).min(pattern.len());
    Some((matched != not, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Redis's glob, against the nearest wrong answers: a `*` that must
    /// stop, a `?` that is one byte and not none, a class and its
    /// negation, a range, and an escaped `*` that is only a `*`.
    #[test]
    fn a_pattern_matches_as_redis_matches_it() {
        let yes = |p: &str, t: &str| assert!(glob(p.as_bytes(), t.as_bytes()), "{p} ~ {t}");
        let no = |p: &str, t: &str| assert!(!glob(p.as_bytes(), t.as_bytes()), "{p} !~ {t}");
        yes("orders.*", "orders.created");
        yes("orders.*", "orders.");
        no("orders.*", "invoices.created");
        no("orders.*", "orders");
        yes("*:cart:*", "__keyspace@0__:cart:42");
        no("*:cart:*", "__keyspace@0__:carts:42");
        yes("h?llo", "hello");
        no("h?llo", "hllo");
        yes("h[ae]llo", "hallo");
        no("h[ae]llo", "hillo");
        yes("h[^e]llo", "hallo");
        no("h[^e]llo", "hello");
        yes("item:[0-9]", "item:7");
        no("item:[0-9]", "item:x");
        yes("a\\*b", "a*b");
        no("a\\*b", "axb");
        yes("*", "");
        no("a", "");
        yes("a*b*c", "a-b-b-c");
        no("a*b*c", "a-b-b-d");
    }

    fn key(name: &str, pattern: bool, port: u16) -> ChannelKey {
        ChannelKey {
            server: ServerKey::Redis {
                url: redis::parse(&format!("redis://127.0.0.1:{port}")).unwrap(),
                root_certificate: None,
            },
            name: name.to_string(),
            pattern,
        }
    }

    /// A pattern hears the channels it matches on its own server only,
    /// and a channel only itself: `a*` the channel isn't `a*` the
    /// pattern.
    #[test]
    fn a_subscription_hears_its_channel_or_what_its_pattern_matches() {
        assert!(hears(&key("orders", false, 1), &key("orders", false, 1)));
        assert!(!hears(&key("orders", false, 1), &key("orders", false, 2)));
        assert!(!hears(&key("orders", false, 1), &key("invoices", false, 1)));
        assert!(hears(
            &key("orders.*", true, 1),
            &key("orders.new", false, 1)
        ));
        assert!(!hears(
            &key("orders.*", true, 1),
            &key("orders.new", false, 2)
        ));
        assert!(!hears(&key("a*", false, 1), &key("ab", false, 1)));
        assert!(hears(&key("a*", false, 1), &key("a*", false, 1)));
    }

    /// A channel on a `Database` is refused with what to do instead:
    /// SQLite has none, Postgres has no patterns, a Postgres name is 63
    /// bytes at most (64 is one over, and 63 passes), and holds no NUL.
    /// A name that passes all of them is a channel.
    #[test]
    fn a_channel_on_a_database_is_refused_saying_why() {
        let refused = |url: &str, name: &str, pattern: bool| {
            database_refusal(url, name, pattern).unwrap_or_default()
        };
        assert!(
            refused("sqlite:data.db", "jobs", false)
                .starts_with("a SQLite database has no channels")
        );
        assert!(
            refused("postgres://db/app", "jobs", true)
                .starts_with("only a `Redis` can take a pattern")
        );
        assert!(refused("postgres://db/app", &"j".repeat(64), false).contains("is 64 bytes"));
        assert!(refused("postgres://db/app", "a\0b", false).contains("can't hold a NUL character"));
        assert_eq!(
            database_refusal("postgres://db/app", &"j".repeat(63), false),
            None
        );
        assert_eq!(database_refusal("postgres://db/app", "Jobs", false), None);
    }

    /// A Postgres channel is its database's URL and its name: the same
    /// name on Redis, or on another database, is another channel, and a
    /// name in capitals isn't the one in lowercase.
    #[test]
    fn a_postgres_channel_is_its_database_and_its_exact_name() {
        let on = |url: &str, name: &str| ChannelKey {
            server: ServerKey::Postgres {
                url: url.to_string(),
            },
            name: name.to_string(),
            pattern: false,
        };
        let db = "postgres://db/app";
        assert!(hears(&on(db, "jobs"), &on(db, "jobs")));
        assert!(!hears(&on(db, "Jobs"), &on(db, "jobs")));
        assert!(!hears(&on(db, "jobs"), &on("postgres://db/other", "jobs")));
        assert!(!hears(&on(db, "jobs"), &key("jobs", false, 1)));
    }
}
