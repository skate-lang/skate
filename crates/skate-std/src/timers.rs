//! `@skate.process`'s `Timers`: how code runs later (decisions:
//! *WebSockets and pub/sub*, 19 and 27, and *Application value*, 9 to
//! 11). There's no `sleep`: a timer that falls due starts a run of its
//! own, calling its function with the context it was set with, and the
//! runtime is what waits.
//!
//! Timers are kept in one of two places:
//!
//! - **A server's table** ([`serve`]), one per process: a thread waits
//!   for the soonest timer and hands each one that falls due to the
//!   server, which runs it on a worker on the version that set it
//!   ([`Due`], [`begin`], [`finished`]). A timer belongs to that version
//!   until it's released ([`drop_version`]); one set while its version
//!   loads (its top level, its `onStart`) waits until the version goes
//!   live ([`go_live`]), so a failed `onStart` leaves nothing behind.
//! - **A test's**, per thread, when no server has been started: nothing
//!   falls due until the test moves its clock with `advanceTime`, which
//!   runs each timer it passes in order, at its own time, as a run of its
//!   own inside the test's. `Timestamp.now()` reads that clock once it
//!   has moved ([`now`]). Each test starts with none ([`release_test`]).
//!
//! **One key never overlaps itself.** While a key's function runs (or
//! waits for a worker), a `set` of that key is kept and armed when the
//! run ends; a `set` or `cancel` before the run has started stops it from
//! starting. Timers of different keys run side by side.

use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use skate_bytecode::{Code, FieldId};
use skate_log::Level;
use skate_vm::{Args, FrozenValue, Resource, Trap, TrapKind, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.process.Timers.create", create),
    ("@skate.process.Timers.set", set),
    ("@skate.process.Timers.cancel", cancel),
    ("@skate.test.advanceTime", advance_time),
];

/// How many may wait at once when no profile has said: the built-in
/// profiles' `timers.maximum`.
const MAXIMUM: usize = 100_000;

/// How long a timer that fell due waits before it's handed to the server
/// again, when the server couldn't take it (its queue was full).
const RETRY: Duration = Duration::from_millis(10);

static PROCESS_MAXIMUM: AtomicUsize = AtomicUsize::new(MAXIMUM);
static PROCESS_VERSION: AtomicU64 = AtomicU64::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static THREAD_MAXIMUM: Cell<Option<usize>> = const { Cell::new(None) };
    static THREAD_VERSION: Cell<Option<u64>> = const { Cell::new(None) };
    static TEST: RefCell<Test> = RefCell::new(Test::default());
}

/// Sets `[profiles.<name>.timers] maximum`: for the process, or
/// (`thread`) for this thread only, as a harness running several
/// projects at once does.
pub fn set_maximum(maximum: usize, thread: bool) {
    if thread {
        THREAD_MAXIMUM.with(|m| m.set(Some(maximum)));
    } else {
        PROCESS_MAXIMUM.store(maximum, Ordering::SeqCst);
    }
}

/// Names the version of the program whose runs this thread (or, without
/// `thread`, the process) runs from now on: the timers they set belong
/// to it.
pub fn set_version(version: u64, thread: bool) {
    if thread {
        THREAD_VERSION.with(|v| v.set(Some(version)));
    } else {
        PROCESS_VERSION.store(version, Ordering::SeqCst);
    }
}

/// Gives this thread's runs a version of their own, which no server's
/// version and no other thread's is: a harness running several projects
/// at once, each in a thread, keeps their timers and `Shared` values
/// apart by it. Returns it.
pub fn own_version_here() -> u64 {
    /// Far above any number of reloads, so never a server's version.
    static NEXT: AtomicU64 = AtomicU64::new(1 << 48);
    let version = NEXT.fetch_add(1, Ordering::Relaxed);
    set_version(version, true);
    version
}

fn maximum() -> usize {
    THREAD_MAXIMUM
        .with(Cell::get)
        .unwrap_or_else(|| PROCESS_MAXIMUM.load(Ordering::SeqCst))
}

/// The version the running run belongs to.
pub fn version() -> u64 {
    THREAD_VERSION
        .with(Cell::get)
        .unwrap_or_else(|| PROCESS_VERSION.load(Ordering::SeqCst))
}

/// A timer waiting for its time.
#[derive(Clone)]
struct Waiting {
    /// Microseconds since the Unix epoch, as a `Timestamp` holds them.
    at: i64,
    version: u64,
    context: Arc<FrozenValue>,
    run: Arc<FrozenValue>,
    /// When it was set, among every timer: two due at once run in the
    /// order they were set.
    order: u64,
}

/// A timer that has fallen due, for the server to run on the version
/// that set it: [`begin`] as its run starts, [`finished`] once it ends.
pub struct Due {
    pub version: u64,
    pub key: String,
    /// The `Timers` value it was set on.
    timers: u64,
    /// When it was due, in microseconds since the Unix epoch.
    pub at: i64,
    pub context: Arc<FrozenValue>,
    pub run: Arc<FrozenValue>,
}

/// What a version had waiting when it was let go of, for the log line
/// that names it (decisions: *Application value*, 11): its timers' keys,
/// soonest first, and (once channels exist) its subscriptions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dropped {
    pub timers: Vec<String>,
    pub subscriptions: Vec<String>,
}

impl Dropped {
    pub fn is_empty(&self) -> bool {
        self.timers.is_empty() && self.subscriptions.is_empty()
    }

    /// The log line, or `None` when nothing was dropped: `version 1: 2
    /// timers that hadn't fired and 1 subscription were dropped
    /// (reminder:17, reminder:18; tenant:acme)`.
    pub fn line(&self, version: u64) -> Option<String> {
        Some(format!("version {version}: {}", self.summary()?))
    }

    /// What was dropped, or `None` when nothing was: `2 timers that
    /// hadn't fired and 1 subscription were dropped (reminder:17,
    /// reminder:18; tenant:acme)`.
    pub fn summary(&self) -> Option<String> {
        /// Names past this many are counted, not listed.
        const NAMED: usize = 10;
        if self.is_empty() {
            return None;
        }
        let count = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        let names = |names: &[String]| {
            let mut text = names[..names.len().min(NAMED)].join(", ");
            if names.len() > NAMED {
                text.push_str(&format!(" and {} more", names.len() - NAMED));
            }
            text
        };
        let mut what = Vec::new();
        let mut listed = Vec::new();
        if !self.timers.is_empty() {
            what.push(count(
                self.timers.len(),
                "timer that hadn't fired",
                "timers that hadn't fired",
            ));
            listed.push(names(&self.timers));
        }
        if !self.subscriptions.is_empty() {
            what.push(count(
                self.subscriptions.len(),
                "subscription",
                "subscriptions",
            ));
            listed.push(names(&self.subscriptions));
        }
        let one = self.timers.len() + self.subscriptions.len() == 1;
        Some(format!(
            "{} {} dropped ({})",
            what.join(" and "),
            if one { "was" } else { "were" },
            listed.join("; ")
        ))
    }
}

/// A key of a server's table: the timer waiting under it, and the run
/// it's out on, if it has fallen due.
#[derive(Default)]
struct Key {
    waiting: Option<Waiting>,
    out: Option<Out>,
}

/// A key's timer handed to the server and not yet finished.
struct Out {
    version: u64,
    at: i64,
    /// Its run has begun.
    started: bool,
    /// Set or cancelled again before its run began: it won't begin.
    superseded: bool,
}

/// The table a server's timers wait in.
#[derive(Default)]
struct Table {
    keys: HashMap<(u64, String), Key>,
    /// Every armed timer, soonest first; one whose key has been set
    /// again, cancelled or dropped since is skipped when it comes up.
    soonest: BinaryHeap<Reverse<(i64, u64, u64, String)>>,
    /// The versions whose timers fall due: each from when its `onStart`
    /// returned until it's released.
    live: HashSet<u64>,
    /// How many keys have a timer waiting.
    count: usize,
    next_order: u64,
    /// Set at shutdown: nothing falls due from then on.
    stopped: bool,
}

/// What the server hands each timer that falls due to. A timer it can't
/// run now (its queue is full) it hands back with [`give_back`].
pub type Dispatch = Box<dyn Fn(Due) + Send + Sync>;

struct Server {
    table: Mutex<Table>,
    changed: Condvar,
    dispatch: Dispatch,
}

static SERVER: OnceLock<Server> = OnceLock::new();

fn server() -> Option<&'static Server> {
    SERVER.get()
}

/// Whether a server has started in this process: what keeps its runs'
/// state process-wide, rather than a test's or a script's thread's.
pub(crate) fn is_serving() -> bool {
    SERVER.get().is_some()
}

impl Server {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Makes this process's timers a server's: from now on they fall due by
/// the clock, each handed to `dispatch` on a thread of the table's own.
/// Called once, as the server starts, before its program loads.
pub fn serve(dispatch: Dispatch) -> std::io::Result<()> {
    let server = Server {
        table: Mutex::new(Table::default()),
        changed: Condvar::new(),
        dispatch,
    };
    if SERVER.set(server).is_err() {
        return Ok(());
    }
    std::thread::Builder::new()
        .name("skate-timers".into())
        .spawn(wait_for_timers)?;
    Ok(())
}

/// The microseconds since the Unix epoch on the real clock.
fn real_now() -> i64 {
    jiff::Timestamp::now().as_microsecond()
}

/// The table's thread: hands each timer to the server as it falls due.
fn wait_for_timers() {
    let Some(server) = server() else { return };
    let mut table = server.table();
    loop {
        if table.stopped {
            return;
        }
        let now = real_now();
        match table.next_due(now) {
            Next::Due(due) => {
                drop(table);
                (server.dispatch)(due);
                table = server.table();
            }
            Next::At(at) => {
                let wait = Duration::from_micros(u64::try_from(at - now).unwrap_or(0));
                table = server
                    .changed
                    .wait_timeout(table, wait)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            Next::Nothing => {
                table = server
                    .changed
                    .wait(table)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

enum Next {
    Due(Due),
    At(i64),
    Nothing,
}

impl Table {
    /// Takes the soonest timer if it's due at `now`, marking its key as
    /// out; otherwise when the soonest falls due.
    fn next_due(&mut self, now: i64) -> Next {
        while let Some(Reverse((at, order, timers, key))) = self.soonest.peek().cloned() {
            let armed = self.keys.get(&(timers, key.clone())).is_some_and(|k| {
                k.out.is_none()
                    && k.waiting
                        .as_ref()
                        .is_some_and(|w| w.order == order && self.live.contains(&w.version))
            });
            if !armed {
                self.soonest.pop();
                continue;
            }
            if at > now {
                return Next::At(at);
            }
            self.soonest.pop();
            let entry = self.keys.get_mut(&(timers, key.clone())).expect("armed");
            let waiting = entry.waiting.take().expect("armed");
            self.count -= 1;
            entry.out = Some(Out {
                version: waiting.version,
                at: waiting.at,
                started: false,
                superseded: false,
            });
            return Next::Due(Due {
                version: waiting.version,
                key,
                timers,
                at: waiting.at,
                context: waiting.context,
                run: waiting.run,
            });
        }
        Next::Nothing
    }

    /// Arms a key's waiting timer, if its version is live and its key
    /// isn't out.
    fn arm(&mut self, timers: u64, key: &str) {
        let Some(entry) = self.keys.get(&(timers, key.to_string())) else {
            return;
        };
        if entry.out.is_some() {
            return;
        }
        if let Some(waiting) = &entry.waiting
            && self.live.contains(&waiting.version)
        {
            self.soonest.push(Reverse((
                waiting.at,
                waiting.order,
                timers,
                key.to_string(),
            )));
        }
    }

    /// Forgets a key that has nothing waiting and isn't out.
    fn tidy(&mut self, timers: u64, key: &str) {
        let at = (timers, key.to_string());
        if self
            .keys
            .get(&at)
            .is_some_and(|k| k.waiting.is_none() && k.out.is_none())
        {
            self.keys.remove(&at);
        }
    }
}

/// A due timer the server couldn't run: handed to it again shortly,
/// unless its key has been set again or cancelled meanwhile, or the
/// server is stopping.
pub fn give_back(due: Due) {
    let Some(server) = server() else { return };
    let mut table = server.table();
    if table.stopped {
        return;
    }
    let order = table.next_order;
    table.next_order += 1;
    let at = (due.timers, due.key.clone());
    let Some(entry) = table.keys.get_mut(&at) else {
        return;
    };
    let superseded = entry.out.take().is_some_and(|out| out.superseded);
    if !superseded && entry.waiting.is_none() {
        let retry = real_now() + i64::try_from(RETRY.as_micros()).unwrap_or(0);
        entry.waiting = Some(Waiting {
            at: retry,
            version: due.version,
            context: due.context,
            run: due.run,
            order,
        });
        table.count += 1;
    }
    table.arm(due.timers, &due.key);
    table.tidy(due.timers, &due.key);
    drop(table);
    server.changed.notify_all();
}

/// As a due timer's run starts: whether it should, or was set again or
/// cancelled while it waited for a worker. Either way, call [`finished`]
/// once it's done with.
pub fn begin(due: &Due) -> bool {
    let Some(server) = server() else {
        return false;
    };
    let mut table = server.table();
    match table
        .keys
        .get_mut(&(due.timers, due.key.clone()))
        .and_then(|k| k.out.as_mut())
    {
        Some(out) if !out.superseded => {
            out.started = true;
            true
        }
        _ => false,
    }
}

/// A due timer's run has ended (or never began): a `set` of its key made
/// meanwhile is armed now.
pub fn finished(due: &Due) {
    let Some(server) = server() else { return };
    let mut table = server.table();
    if let Some(entry) = table.keys.get_mut(&(due.timers, due.key.clone())) {
        entry.out = None;
    }
    table.arm(due.timers, &due.key);
    table.tidy(due.timers, &due.key);
    drop(table);
    server.changed.notify_all();
}

/// Version `version`'s `onStart` returned `ok`: the timers it (and its
/// top level) set fall due from now on.
pub fn go_live(version: u64) {
    let Some(server) = server() else { return };
    let mut table = server.table();
    table.live.insert(version);
    let keys: Vec<(u64, String)> = table
        .keys
        .iter()
        .filter(|(_, k)| k.waiting.as_ref().is_some_and(|w| w.version == version))
        .map(|(at, _)| at.clone())
        .collect();
    for (timers, key) in keys {
        table.arm(timers, &key);
    }
    drop(table);
    server.changed.notify_all();
}

/// Lets go of every timer this thread's runs set outside a server, and
/// every subscription they made, saying which, the timers soonest
/// first: a script's, once it has ended, since nothing will run them.
pub fn drop_here() -> Dropped {
    let mut dropped: Vec<(i64, u64, String)> = TEST.with(|test| {
        test.borrow_mut()
            .waiting
            .drain()
            .map(|((_, key), waiting)| (waiting.at, waiting.order, key))
            .collect()
    });
    dropped.sort();
    Dropped {
        timers: dropped.into_iter().map(|(_, _, key)| key).collect(),
        subscriptions: crate::channel::drop_here(),
    }
}

/// Lets go of every timer version `version` set that hadn't fired: it was
/// released after a reload, or failed to load. Says which, soonest first.
pub fn drop_version(version: u64) -> Dropped {
    let Some(server) = server() else {
        return Dropped::default();
    };
    let mut table = server.table();
    table.live.remove(&version);
    let mut dropped: Vec<(i64, String)> = Vec::new();
    let mut count = table.count;
    for ((_, key), entry) in table.keys.iter_mut() {
        if let Some(waiting) = entry.waiting.take_if(|w| w.version == version) {
            count -= 1;
            dropped.push((waiting.at, key.clone()));
        }
        if let Some(out) = entry.out.as_mut()
            && out.version == version
            && !out.started
            && !out.superseded
        {
            out.superseded = true;
            dropped.push((out.at, key.clone()));
        }
    }
    table.count = count;
    table
        .keys
        .retain(|_, k| k.waiting.is_some() || k.out.is_some());
    dropped.sort();
    Dropped {
        timers: dropped.into_iter().map(|(_, key)| key).collect(),
        subscriptions: Vec::new(),
    }
}

/// How many timers each version has waiting for their time, for `skate
/// serve status`: one fallen due and running isn't waiting.
pub fn waiting() -> std::collections::BTreeMap<u64, usize> {
    let mut counts = std::collections::BTreeMap::new();
    if let Some(server) = server() {
        for key in server.table().keys.values() {
            if let Some(waiting) = &key.waiting {
                *counts.entry(waiting.version).or_default() += 1;
            }
        }
    }
    counts
}

/// The server is shutting down: nothing falls due from now on, and a
/// `set` does nothing. Says what each version had waiting, by version.
pub fn stop() -> Vec<(u64, Dropped)> {
    let Some(server) = server() else {
        return Vec::new();
    };
    let versions: Vec<u64> = {
        let mut table = server.table();
        table.stopped = true;
        let mut versions: Vec<u64> = table
            .keys
            .values()
            .flat_map(|k| {
                let waiting = k.waiting.as_ref().map(|w| w.version);
                let out = k.out.as_ref().filter(|o| !o.started).map(|o| o.version);
                waiting.into_iter().chain(out)
            })
            .collect();
        versions.sort_unstable();
        versions.dedup();
        versions
    };
    server.changed.notify_all();
    versions
        .into_iter()
        .map(|version| (version, drop_version(version)))
        .filter(|(_, dropped)| !dropped.is_empty())
        .collect()
}

// ---- a test's timers ----

/// A test's timers and clock, on its own thread.
#[derive(Default)]
struct Test {
    /// The test's clock, in microseconds since the Unix epoch, once
    /// `advanceTime` has moved it; the real clock until then.
    clock: Option<i64>,
    waiting: HashMap<(u64, String), Waiting>,
    next_order: u64,
}

/// The time now, in microseconds since the Unix epoch: the test's clock
/// once it has moved, otherwise the real one. What `Timestamp.now()`
/// reads.
pub(crate) fn now() -> i64 {
    TEST.with(|test| test.borrow().clock)
        .unwrap_or_else(real_now)
}

/// A test has ended: the next starts with no timers and the real clock.
pub(crate) fn release_test() {
    TEST.with(|test| *test.borrow_mut() = Test::default());
}

// ---- the natives ----

/// `Timers.create()`: a namespace of keys.
fn create(_vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    Ok(Value::Resource(Rc::new(Resource {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        kind: "Timers".to_string(),
        settings: String::new(),
        ty: None,
    })))
}

/// The id of the `Timers` value at `i`.
fn timers_id(vm: &Vm<'_>, args: Args) -> Result<u64, Trap> {
    match vm.arg(args, 0) {
        Value::Resource(resource) if resource.kind == "Timers" => Ok(resource.id),
        _ => Err(wrong("a `Timers` function given something else")),
    }
}

/// `timers.set(key, at, context, run)`.
fn set(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let timers = timers_id(vm, args)?;
    let key = vm.arg(args, 1).as_str().to_string();
    let at = vm.arg(args, 2).as_int();
    let kept = Keeping::timer(&key);
    let context = keep(vm, vm.arg(args, 3), &kept, "context")?;
    let run = keep(vm, vm.arg(args, 4), &kept, "run")?;
    let version = version();
    let maximum = maximum();
    match server() {
        Some(server) => {
            let mut table = server.table();
            if table.stopped {
                return Ok(Value::Null);
            }
            let id = (timers, key.clone());
            let waits = table.keys.get(&id).is_some_and(|k| k.waiting.is_some());
            if !waits && table.count >= maximum {
                return Err(over_maximum(&key, maximum));
            }
            let order = table.next_order;
            table.next_order += 1;
            let entry = table.keys.entry(id).or_default();
            entry.waiting = Some(Waiting {
                at,
                version,
                context,
                run,
                order,
            });
            if let Some(out) = entry.out.as_mut()
                && !out.started
            {
                out.superseded = true;
            }
            if !waits {
                table.count += 1;
            }
            table.arm(timers, &key);
            drop(table);
            server.changed.notify_all();
        }
        None => TEST.with(|test| {
            let mut test = test.borrow_mut();
            let id = (timers, key.clone());
            if !test.waiting.contains_key(&id) && test.waiting.len() >= maximum {
                return Err(over_maximum(&key, maximum));
            }
            let order = test.next_order;
            test.next_order += 1;
            test.waiting.insert(
                id,
                Waiting {
                    at,
                    version,
                    context,
                    run,
                    order,
                },
            );
            Ok(())
        })?,
    }
    Ok(Value::Null)
}

/// One more timer than `timers.maximum` lets wait.
fn over_maximum(key: &str, maximum: usize) -> Trap {
    let profile = crate::process::profile();
    panic(format!(
        "the timer `{key}` can't be set: as many timers as `timers.maximum` allows ({maximum}) are already waiting. Set fewer, such as one timer that goes through a table rather than one per row, or raise it under `[profiles.{profile}.timers]` in `skate.toml`"
    ))
}

/// `timers.cancel(key)`.
fn cancel(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let timers = timers_id(vm, args)?;
    let key = vm.arg(args, 1).as_str().to_string();
    match server() {
        Some(server) => {
            let mut table = server.table();
            let id = (timers, key.clone());
            if let Some(entry) = table.keys.get_mut(&id) {
                let was = entry.waiting.take().is_some();
                if let Some(out) = entry.out.as_mut()
                    && !out.started
                {
                    out.superseded = true;
                }
                if was {
                    table.count -= 1;
                }
            }
            table.tidy(timers, &key);
        }
        None => TEST.with(|test| {
            test.borrow_mut().waiting.remove(&(timers, key));
        }),
    }
    Ok(Value::Null)
}

/// `advanceTime(by)`: moves the test's clock, running each timer it
/// passes at its own time.
fn advance_time(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let by = vm.arg(args, 0).as_int();
    if server().is_some() {
        return Err(panic(
            "`advanceTime` works only under `skate test`, where it moves the test's clock: a server's timers use the real clock",
        ));
    }
    if by < 0 {
        return Err(panic(format!(
            "a test's clock only moves forward, and `advanceTime` was given -{}: give it a span of 0 or more",
            skate_config::show_duration(Duration::from_micros(by.unsigned_abs()))
        )));
    }
    let start = TEST.with(|test| *test.borrow_mut().clock.get_or_insert_with(real_now));
    let target = start.saturating_add(by);
    loop {
        let next = TEST.with(|test| {
            let mut test = test.borrow_mut();
            let id = test
                .waiting
                .iter()
                .filter(|(_, w)| w.at <= target)
                .min_by_key(|(_, w)| (w.at, w.order))
                .map(|(id, _)| id.clone())?;
            let waiting = test.waiting.remove(&id).expect("found");
            let clock = test.clock.unwrap_or(start);
            test.clock = Some(clock.max(waiting.at));
            Some((id.1, waiting))
        });
        let Some((key, waiting)) = next else { break };
        run_here(vm, &key, &waiting)?;
    }
    TEST.with(|test| {
        let mut test = test.borrow_mut();
        let clock = test.clock.unwrap_or(start);
        test.clock = Some(clock.max(target));
    });
    Ok(Value::Null)
}

/// A test's timer, run inside the test's run as a run of its own. A
/// failure is logged with the key, as a server logs it; only a bug in
/// Skate stops the test.
fn run_here(vm: &mut Vm<'_>, key: &str, waiting: &Waiting) -> Result<(), Trap> {
    let context = waiting.context.thaw();
    let run = waiting.run.thaw();
    match crate::stopping_writers(|| vm.call_value_as_run(&run, vec![context])) {
        Ok(value) => {
            if let Some(failure) = vm.failure(&value) {
                let said = failure.message.unwrap_or(failure.rendered);
                vm.log(Level::Error, &format!("the timer `{key}` failed: {said}"));
            }
            Ok(())
        }
        Err(trap) if trap.kind == TrapKind::Internal => Err(trap),
        Err(trap) => {
            vm.log(
                Level::Error,
                &format!("the timer `{key}` failed: {}", trap.message),
            );
            Ok(())
        }
    }
}

// ---- keeping a value for a later run ----

/// What a value kept for a later run is kept for, as a panic about one
/// that can't be kept names it.
pub(crate) struct Keeping {
    /// `the timer `reminder:17``.
    subject: String,
    /// Where the program takes a lock instead: `the timer's function`.
    inside: &'static str,
    /// When the later run is: `before the timer runs`.
    before: &'static str,
    /// What makes its own: `the timer`.
    needs: &'static str,
}

impl Keeping {
    /// The timer `key`'s `context` or `run`.
    pub(crate) fn timer(key: &str) -> Keeping {
        Keeping {
            subject: format!("the timer `{key}`"),
            inside: "the timer's function",
            before: "before the timer runs",
            needs: "the timer",
        }
    }

    /// A subscription's `context` or functions, to the channel `name`.
    pub(crate) fn subscription(name: &str) -> Keeping {
        Keeping {
            subject: format!("the subscription to `{name}`"),
            inside: "the handler",
            before: "before any message arrives",
            needs: "the handler",
        }
    }
}

/// `value`, frozen to be given to a later run: a timer's `context` or
/// `run`, a subscription's `context` or functions. Something that
/// belongs to this run (a `Lock` it holds, an open iterator) can't
/// outlive it, so it's a panic naming where it is.
pub(crate) fn keep(
    vm: &Vm<'_>,
    value: &Value,
    kept: &Keeping,
    root: &str,
) -> Result<Arc<FrozenValue>, Trap> {
    if let Some((path, held)) = held_by_run(vm, value, root) {
        let (what, fix) = match held {
            Held::Lock => (
                "a `Lock` this run holds",
                format!(
                    "take the lock in {} instead, since this run gives it back as it ends, {}",
                    kept.inside, kept.before
                ),
            ),
            Held::Iterator => (
                "an iterator",
                "give it the values instead (`.toArray()`), since an iterator is used up by the run that reads it".to_string(),
            ),
            Held::Handle => (
                "a value only this run can use",
                format!("give it what {} needs to make its own", kept.needs),
            ),
        };
        return Err(panic(format!(
            "{} can't be given `{path}`, {what}: {fix}",
            kept.subject
        )));
    }
    FrozenValue::freeze(value).map(Arc::new)
}

/// What only the run holding it can use.
pub(crate) enum Held {
    Lock,
    Iterator,
    Handle,
}

/// Where in `value` (written from `root`) something is that only the run
/// holding it can use, and what it is.
pub(crate) fn held_by_run(vm: &Vm<'_>, value: &Value, root: &str) -> Option<(String, Held)> {
    find_held(vm.code(), value, root)
}

/// One step from a value into a part of it.
enum Step<'v> {
    Field(FieldId),
    Index(usize),
    Key(&'v Value),
}

/// [`held_by_run`]'s walk, over a worklist, so a value nested as deep as
/// a loop makes it can't overflow the stack. A part's path is written
/// only once something held is found there, from the steps taken to
/// it: writing every part's path as the walk reached it copied each
/// path above it, so a value `n` deep took time in proportion to `n²`.
/// A part the value holds more than once is looked at once: once per
/// path to it took as long as those paths (`a = [a, a]` forty times is
/// 41 arrays with 2^40 paths through them).
fn find_held<'v>(code: &Code, value: &'v Value, root: &str) -> Option<(String, Held)> {
    // Each step taken, with the place in `steps` of the one before it.
    let mut steps: Vec<(Option<usize>, Step<'v>)> = Vec::new();
    // Each part still to look at, with the place of the step to it.
    let mut pending: Vec<(&'v Value, Option<usize>)> = vec![(value, None)];
    // The shared parts met, by address: one met again holds nothing.
    let mut seen = HashSet::new();
    while let Some((value, at)) = pending.pop() {
        if let Some(address) = value.find_shared()
            && !seen.insert(address)
        {
            continue;
        }
        let held = match value {
            Value::Resource(resource) if resource.kind == "Lock" => Held::Lock,
            Value::Handle(_) => Held::Handle,
            Value::Iterator(_) => Held::Iterator,
            Value::Record(record) => {
                let layout = &code.layouts[usize::from(record.tag)];
                for (field, part) in layout.fields.iter().zip(record.fields.iter()) {
                    steps.push((at, Step::Field(*field)));
                    pending.push((part, Some(steps.len() - 1)));
                }
                continue;
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    steps.push((at, Step::Index(i)));
                    pending.push((item, Some(steps.len() - 1)));
                }
                continue;
            }
            Value::Map(map) => {
                for (key, item) in map.iter() {
                    steps.push((at, Step::Key(&key.0)));
                    pending.push((item, Some(steps.len() - 1)));
                }
                continue;
            }
            // What a function captured is kept with it: named by the
            // function, since its captures have no names of their own.
            Value::Closure(closure) => {
                pending.extend(closure.captures.iter().map(|item| (item, at)));
                continue;
            }
            Value::Ok(inner) => {
                pending.push((inner, at));
                continue;
            }
            Value::Secret(inner) => {
                pending.push((&inner.0, at));
                continue;
            }
            Value::Failure(failure) => {
                pending.push((&failure.error, at));
                continue;
            }
            _ => continue,
        };
        return Some((write_path(code, root, &steps, at), held));
    }
    None
}

/// The path from `root` through the steps that end at `at`:
/// `context.users[0]`.
fn write_path(
    code: &Code,
    root: &str,
    steps: &[(Option<usize>, Step<'_>)],
    at: Option<usize>,
) -> String {
    let mut taken = Vec::new();
    let mut at = at;
    while let Some(place) = at {
        let (before, step) = &steps[place];
        taken.push(step);
        at = *before;
    }
    let mut path = root.to_string();
    for step in taken.into_iter().rev() {
        match step {
            Step::Field(field) => {
                path.push('.');
                path.push_str(&code.fields[usize::from(field.0)]);
            }
            Step::Index(i) => path.push_str(&format!("[{i}]")),
            Step::Key(key) => path.push_str(&format!("[{}]", skate_vm::render(code, key))),
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    /// A program's code with one record type, `{ users, lock }`.
    fn code_with_a_record() -> Code {
        Code {
            fields: keys(&["users", "lock"]),
            layouts: vec![skate_bytecode::Layout {
                name: "Context".to_string(),
                fields: vec![FieldId(0), FieldId(1)],
                ancestors: Vec::new(),
                field_types: Vec::new(),
                named: true,
                opaque: None,
                field_setters: Vec::new(),
                defaults: Vec::new(),
            }],
            ..Code::default()
        }
    }

    /// What's held is named by the path to it, through fields, indexes,
    /// map keys and what a function captured, the first found when the
    /// walk takes the last part first; a value holding nothing gives
    /// nothing.
    #[test]
    fn what_a_run_holds_is_named_by_its_path() {
        let code = code_with_a_record();
        let mut by_name = indexmap::IndexMap::new();
        by_name.insert(skate_vm::Key(Value::str("ada")), Value::Int(1));
        by_name.insert(
            skate_vm::Key(Value::str("bo")),
            Value::closure(0, vec![Value::Int(2), Value::handle(())]),
        );
        let context = Value::record(
            0,
            vec![
                Value::array(vec![Value::Int(0), Value::map(by_name)]),
                Value::Int(3),
            ],
        );
        let (path, held) = find_held(&code, &context, "context").unwrap();
        assert_eq!(path, "context.users[1]['bo']");
        assert!(matches!(held, Held::Handle));

        let plain = Value::record(0, vec![Value::array(vec![Value::Int(0)]), Value::Int(3)]);
        assert!(find_held(&code, &plain, "context").is_none());
    }

    /// The walk takes time in proportion to the value, however deep it
    /// nests: a value 100,000 arrays deep is walked in well under a
    /// second. Writing each part's path as the walk reached it copied
    /// every path above it, and took about ten seconds in a debug build.
    #[test]
    fn a_deep_value_is_walked_in_linear_time() {
        const DEPTH: usize = 100_000;
        let mut value = Value::handle(());
        for _ in 0..DEPTH {
            value = Value::array(vec![Value::Int(0), value]);
        }
        let started = std::time::Instant::now();
        let (path, held) = find_held(&Code::default(), &value, "context").unwrap();
        let took = started.elapsed();
        assert_eq!(path, format!("context{}", "[1]".repeat(DEPTH)));
        assert!(matches!(held, Held::Handle));
        assert!(took < Duration::from_secs(1), "took {took:?}");
    }

    /// A part the value holds many times over is looked at once: a
    /// record whose two fields are one record, 40 levels of it, is 41
    /// records with 2^40 paths through them, which a walk once per path
    /// took hours over. What's held at the innermost is still found, by
    /// the path the walk took, and a value holding nothing gives nothing.
    #[test]
    fn a_shared_part_is_walked_once() {
        const DEPTH: usize = 40;
        let code = code_with_a_record();
        let double = |innermost: Value| {
            let mut value = innermost;
            for _ in 0..DEPTH {
                value = Value::record(0, vec![value.clone(), value]);
            }
            value
        };
        let started = std::time::Instant::now();
        let (path, held) = find_held(&code, &double(Value::handle(())), "context").unwrap();
        let nothing = find_held(&code, &double(Value::Int(0)), "context");
        let took = started.elapsed();
        assert_eq!(path, format!("context{}", ".lock".repeat(DEPTH)));
        assert!(matches!(held, Held::Handle));
        assert!(nothing.is_none());
        // Microseconds; once per path took hours.
        assert!(took < Duration::from_secs(1), "took {took:?}");
    }

    /// The line names timers, then subscriptions after a semicolon, with
    /// each count pluralised, and says nothing when nothing was dropped
    /// (decisions: *Application value*, 11).
    #[test]
    fn the_release_line_counts_and_names_what_was_dropped() {
        assert_eq!(Dropped::default().line(1), None);
        let one = Dropped {
            timers: keys(&["reminder:17"]),
            subscriptions: Vec::new(),
        };
        assert_eq!(
            one.line(1).unwrap(),
            "version 1: 1 timer that hadn't fired was dropped (reminder:17)"
        );
        let two = Dropped {
            timers: keys(&["reminder:17", "reminder:18"]),
            subscriptions: Vec::new(),
        };
        assert_eq!(
            two.line(3).unwrap(),
            "version 3: 2 timers that hadn't fired were dropped (reminder:17, reminder:18)"
        );
        let both = Dropped {
            timers: keys(&["reminder:17", "reminder:18"]),
            subscriptions: keys(&["tenant:acme"]),
        };
        assert_eq!(
            both.line(1).unwrap(),
            "version 1: 2 timers that hadn't fired and 1 subscription were dropped (reminder:17, reminder:18; tenant:acme)"
        );
        let subscriptions = Dropped {
            timers: Vec::new(),
            subscriptions: keys(&["a", "b"]),
        };
        assert_eq!(
            subscriptions.line(2).unwrap(),
            "version 2: 2 subscriptions were dropped (a, b)"
        );
    }

    /// A long list is cut after ten names, counting the rest: eleven
    /// names show ten and "and 1 more", ten show all ten.
    #[test]
    fn a_long_list_is_cut_after_ten_names() {
        let names: Vec<String> = (1..=11).map(|i| format!("k{i}")).collect();
        let eleven = Dropped {
            timers: names.clone(),
            subscriptions: Vec::new(),
        };
        assert_eq!(
            eleven.line(1).unwrap(),
            "version 1: 11 timers that hadn't fired were dropped (k1, k2, k3, k4, k5, k6, k7, k8, k9, k10 and 1 more)"
        );
        let ten = Dropped {
            timers: names[..10].to_vec(),
            subscriptions: Vec::new(),
        };
        assert_eq!(
            ten.line(1).unwrap(),
            "version 1: 10 timers that hadn't fired were dropped (k1, k2, k3, k4, k5, k6, k7, k8, k9, k10)"
        );
    }
}
