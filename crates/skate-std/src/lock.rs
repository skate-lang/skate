//! `@skate.lock`: a lock across the runs of one process, by key. The one
//! native the session library needs, and a general one: a key starts
//! with what it's for (`session/…`, `idempotency/…`, `rate/…`).
//!
//! Requests run on separate VMs on separate threads and share no
//! values, so something outside them has to arbitrate. The table here
//! holds no data, only who holds which key and who is waiting for it.
//!
//! - **Exclusive and fair**: waiters are served in the order they came.
//! - **Bounded**: a wait ends at `wait` or the run's deadline, whichever
//!   is sooner, and at most `queue` runs wait for one key.
//! - **A lease**: a run held past its deadline (and a grace) loses its
//!   locks to the next waiter, since a stuck run is abandoned by the
//!   worker pool and may never come back. The VM stops such a run at
//!   its next limit check, so Skate code never writes after losing one.
//! - **Released when the run ends** ([`release_all`]), with the run's
//!   database connections: a handler that fails or panics leaves no lock
//!   behind.
//!
//! One process only. Several processes or machines share nothing here,
//! except through a lock on a `Redis` (`redis/lock.rs`), which takes a
//! key in this table first and then the same key in Redis, and is given
//! back by the same `release` and [`release_all`].

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use skate_log::Level;
use skate_vm::{Args, Resource, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.lock.Lock.acquire", acquire),
    ("@skate.lock.Lock.release", release),
    ("@skate.lock.Lock.held", held),
];

/// How long past its deadline a run keeps its locks: the worker pool's
/// own grace before it abandons a stuck run.
pub(crate) const GRACE: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Key {
    /// The token holding it, and until when (`None`: a run with no
    /// deadline, which keeps it until it releases or ends).
    holder: Option<(u64, Option<Instant>)>,
    /// Tokens waiting, first come first served.
    waiting: VecDeque<u64>,
}

impl Key {
    /// Whether nobody holds it, or the holder's lease has run out.
    fn free(&self, now: Instant) -> bool {
        match self.holder {
            None => true,
            Some((_, Some(until))) => now >= until,
            Some((_, None)) => false,
        }
    }
}

struct Table {
    keys: Mutex<HashMap<String, Key>>,
    changed: Condvar,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| Table {
    keys: Mutex::new(HashMap::new()),
    changed: Condvar::new(),
});

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// What giving a lock back must also do outside this process: a lock on
/// a `Redis` deletes its key there. It's handed the deadline to finish
/// by (the run's, or `None` once the run has ended), and says why it
/// couldn't, for the log.
pub(crate) type Remote = Box<dyn FnOnce(Option<Instant>) -> Result<(), String>>;

/// A lock the thread's current run holds.
struct Held {
    key: String,
    token: u64,
    remote: Option<Remote>,
}

thread_local! {
    /// What this thread's current run holds.
    static HELD: RefCell<Vec<Held>> = const { RefCell::new(Vec::new()) };
}

/// Gives back every lock the thread's current run holds. Called when a
/// run (a request, a test, a program's load) ends, before its
/// connections go back, since a lock on a `Redis` is given back on one;
/// `log` is told what couldn't be.
pub fn release_all(log: &mut dyn FnMut(&str)) {
    let held: Vec<Held> = HELD.with(|held| held.borrow_mut().drain(..).collect());
    if held.is_empty() {
        return;
    }
    // Each key elsewhere first, so that the run here next in line for
    // it finds it free there too.
    let mut local = Vec::with_capacity(held.len());
    for Held { key, token, remote } in held {
        if let Some(remote) = remote
            && let Err(reason) = remote(None)
        {
            log(&reason);
        }
        local.push((key, token));
    }
    let mut keys = TABLE.keys.lock().unwrap_or_else(|e| e.into_inner());
    for (key, token) in local {
        give_back(&mut keys, &key, token);
    }
    drop(keys);
    TABLE.changed.notify_all();
}

/// The key of a lock the thread's current run holds, if it holds any:
/// its lease was set from the run's deadline as it was then.
pub(crate) fn held_key() -> Option<String> {
    HELD.with(|held| held.borrow().first().map(|h| h.key.clone()))
}

/// Records that the current run holds `key` by `token`, to be given back
/// by `release` or when the run ends; `remote` is what that must also do.
pub(crate) fn hold(key: &str, token: u64, remote: Option<Remote>) {
    HELD.with(|held| {
        held.borrow_mut().push(Held {
            key: key.to_string(),
            token,
            remote,
        });
    });
}

/// Gives `key` back now, for a lock taken here and then refused
/// elsewhere, so never held by the run.
pub(crate) fn put_back(key: &str, token: u64) {
    let mut keys = TABLE.keys.lock().unwrap_or_else(|e| e.into_inner());
    give_back(&mut keys, key, token);
    drop(keys);
    TABLE.changed.notify_all();
}

/// Frees `key` if `token` holds it; forgets the key when nobody wants it.
fn give_back(keys: &mut HashMap<String, Key>, key: &str, token: u64) {
    if let Some(entry) = keys.get_mut(key) {
        if entry.holder.is_some_and(|(holder, _)| holder == token) {
            entry.holder = None;
        }
        if entry.holder.is_none() && entry.waiting.is_empty() {
            keys.remove(key);
        }
    }
}

/// Takes `key`, waiting until `until` behind at most `queue` others;
/// the token it's held by, or `None` when refused. The holder's lease
/// ends at `lease` (`None`: until released).
pub(crate) fn take(key: &str, until: Instant, queue: usize, lease: Option<Instant>) -> Option<u64> {
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let table = &*TABLE;
    let mut keys = table.keys.lock().unwrap_or_else(|e| e.into_inner());
    let entry = keys.entry(key.to_string()).or_default();
    let taken = if entry.free(Instant::now()) && entry.waiting.is_empty() {
        entry.holder = Some((token, lease));
        true
    } else if entry.waiting.len() >= queue {
        false
    } else {
        entry.waiting.push_back(token);
        loop {
            let now = Instant::now();
            let entry = keys.get_mut(key).expect("a key with a waiter is kept");
            if entry.free(now) && entry.waiting.front() == Some(&token) {
                entry.waiting.pop_front();
                entry.holder = Some((token, lease));
                break true;
            }
            if now >= until {
                entry.waiting.retain(|&t| t != token);
                break false;
            }
            // Wake at the wait's end, or when the holder's lease runs
            // out, whichever is first.
            let mut wake = until;
            if let Some((_, Some(lease_end))) = entry.holder
                && lease_end < wake
            {
                wake = lease_end;
            }
            let timeout = wake
                .saturating_duration_since(now)
                .max(Duration::from_millis(1));
            keys = table
                .changed
                .wait_timeout(keys, timeout)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    };
    if !taken {
        if let Some(entry) = keys.get(key)
            && entry.holder.is_none()
            && entry.waiting.is_empty()
        {
            keys.remove(key);
        }
        drop(keys);
        // Someone behind this one may be first now.
        table.changed.notify_all();
        return None;
    }
    Some(token)
}

/// A duration argument: an `opaque(s64)` of microseconds.
pub(crate) fn span(vm: &Vm<'_>, args: Args, i: usize) -> Duration {
    Duration::from_micros(u64::try_from(vm.arg(args, i).as_int()).unwrap_or(0))
}

/// The `queue` argument at `i`, which can't be negative.
pub(crate) fn queue(vm: &Vm<'_>, args: Args, i: usize) -> Result<usize, Trap> {
    let queue = vm.arg(args, i).as_int();
    if queue < 0 {
        return Err(panic(format!(
            "a lock's queue can't be negative, and it's {queue}"
        )));
    }
    Ok(usize::try_from(queue).unwrap_or(usize::MAX))
}

/// Whether this run already holds `key` (the program's `shown`). Taking
/// it again would wait for itself, a panic, unless the take doesn't wait
/// (`wait` is zero): then it's busy, as a key another run holds is, and
/// the caller answers `LockBusy`.
pub(crate) fn held_already(key: &str, shown: &str, wait: Duration) -> Result<bool, Trap> {
    let already = HELD.with(|held| held.borrow().iter().any(|h| h.key == key));
    if already && !wait.is_zero() {
        return Err(panic(format!(
            "this run already holds the lock on `{shown}`, so taking it again would wait for itself"
        )));
    }
    Ok(already)
}

/// When a wait that began at `started` for `wait` must end: then, or at
/// the run's deadline, whichever is first.
pub(crate) fn wait_until(vm: &Vm<'_>, started: Instant, wait: Duration) -> Instant {
    let until = started + wait;
    match vm.deadline() {
        Some(deadline) if deadline < until => deadline,
        _ => until,
    }
}

/// The `LockBusy` failure for a wait that began at `started`.
pub(crate) fn busy(vm: &Vm<'_>, started: Instant) -> Value {
    let waited = i64::try_from(started.elapsed().as_micros()).unwrap_or(i64::MAX);
    let error = vm.std_record("LockBusy", &[("waited", Value::Int(waited))]);
    Value::failure(error, Vec::new())
}

/// The `Lock` a run holds on `key` by `token`.
pub(crate) fn lock_value(key: String, token: u64) -> Value {
    Value::ok(Value::Resource(Rc::new(Resource {
        id: token,
        kind: "Lock".to_string(),
        settings: key,
        ty: None,
    })))
}

/// `Lock.acquire(key, wait, queue)`.
fn acquire(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = vm.arg(args, 0).as_str().to_string();
    let wait = span(vm, args, 1);
    let queue = queue(vm, args, 2)?;
    let started = Instant::now();
    if held_already(&key, &key, wait)? {
        return Ok(busy(vm, started));
    }
    let until = wait_until(vm, started, wait);
    let lease = vm.deadline().map(|d| d + GRACE);
    let Some(token) = take(&key, until, queue, lease) else {
        return Ok(busy(vm, started));
    };
    hold(&key, token, None);
    Ok(lock_value(key, token))
}

/// The key and token a `Lock` value holds.
fn lock_of(vm: &Vm<'_>, args: Args) -> Result<(String, u64), Trap> {
    match vm.arg(args, 0) {
        Value::Resource(resource) if resource.kind == "Lock" => {
            Ok((resource.settings.clone(), resource.id))
        }
        _ => Err(wrong("a `Lock` function given something else")),
    }
}

/// `lock.release()`: does nothing if it was already given back. A lock
/// on a `Redis` is given back there first; if that fails, Redis frees it
/// when its lease ends, and the log says so.
fn release(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (key, token) = lock_of(vm, args)?;
    let remote = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let at = held.iter().position(|h| h.token == token)?;
        held.remove(at).remote
    });
    if let Some(remote) = remote
        && let Err(reason) = remote(vm.deadline())
    {
        vm.log(Level::Warning, &reason);
    }
    put_back(&key, token);
    Ok(Value::Null)
}

/// `lock.held`: whether this run still holds it (not released, and its
/// lease hasn't passed to a waiter).
fn held(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (key, token) = lock_of(vm, args)?;
    let keys = TABLE.keys.lock().unwrap_or_else(|e| e.into_inner());
    let holds = keys.get(&key).is_some_and(|entry| {
        entry.holder.is_some_and(|(holder, _)| holder == token) && !entry.free(Instant::now())
    });
    Ok(Value::Bool(holds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    /// The native's own `take`, with the wait as a span from now.
    fn take(key: &str, wait: Duration, queue: usize, lease: Option<Instant>) -> Option<u64> {
        super::take(key, Instant::now() + wait, queue, lease)
    }

    fn put(key: &str, token: u64) {
        let mut keys = TABLE.keys.lock().unwrap();
        give_back(&mut keys, key, token);
        drop(keys);
        TABLE.changed.notify_all();
    }

    /// Two holders of one key run one after the other: the second only
    /// gets it once the first gives it back.
    #[test]
    fn two_holders_take_turns() {
        let first = take("t/turns", Duration::ZERO, 4, None).expect("free");
        let second_has_it = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&second_has_it);
        let waiter = thread::spawn(move || {
            let token = take("t/turns", Duration::from_secs(5), 4, None).expect("after the first");
            flag.store(true, Ordering::SeqCst);
            put("t/turns", token);
        });
        thread::sleep(Duration::from_millis(100));
        assert!(
            !second_has_it.load(Ordering::SeqCst),
            "the second waits while the first holds it"
        );
        put("t/turns", first);
        waiter.join().unwrap();
        assert!(second_has_it.load(Ordering::SeqCst));
    }

    /// A wait shorter than the holder's hold gives up, and takes about
    /// as long as the wait.
    #[test]
    fn a_wait_times_out() {
        let holder = take("t/timeout", Duration::ZERO, 4, None).expect("free");
        let started = Instant::now();
        let refused = take("t/timeout", Duration::from_millis(150), 4, None);
        let waited = started.elapsed();
        assert!(refused.is_none());
        assert!(waited >= Duration::from_millis(140), "waited {waited:?}");
        assert!(waited < Duration::from_secs(2), "waited {waited:?}");
        put("t/timeout", holder);
    }

    /// With the queue full, one more is refused at once, without waiting.
    #[test]
    fn a_full_queue_refuses_at_once() {
        let holder = take("t/queue", Duration::ZERO, 1, None).expect("free");
        let waiter = thread::spawn(|| take("t/queue", Duration::from_secs(5), 1, None));
        thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        assert!(take("t/queue", Duration::from_secs(5), 1, None).is_none());
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "refused at once"
        );
        put("t/queue", holder);
        let token = waiter.join().unwrap().expect("the queued one gets it");
        put("t/queue", token);
    }

    /// A holder past its lease loses the lock to the next waiter.
    #[test]
    fn a_holder_past_its_lease_loses_it() {
        let lease = Instant::now() + Duration::from_millis(100);
        let _stuck = take("t/lease", Duration::ZERO, 4, Some(lease)).expect("free");
        let started = Instant::now();
        let next = take("t/lease", Duration::from_secs(5), 4, None).expect("after the lease");
        assert!(started.elapsed() >= Duration::from_millis(90));
        put("t/lease", next);
    }

    /// What a run holds is given back when it ends.
    #[test]
    fn locks_are_released_at_the_end_of_the_run() {
        let token = take("t/end", Duration::ZERO, 4, None).expect("free");
        hold("t/end", token, None);
        release_all(&mut |_| {});
        let again = take("t/end", Duration::ZERO, 4, None).expect("released at the end");
        put("t/end", again);
    }
}
