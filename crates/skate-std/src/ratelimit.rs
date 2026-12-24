//! `@skate.ratelimit`'s counts kept in this process: the backend a
//! `RateLimiter` has when it's given none.
//!
//! Requests run on separate VMs on separate threads, so the counts live
//! outside them, in one table behind one mutex that every worker shares.
//! Each limiter, by its name, has its own keys:
//!
//! - **A key is kept as 16 bytes**, the start of the hash the limiter
//!   already made of it, so an entry has a fixed size and no email or
//!   address is held.
//! - **A fixed window from a key's first count**: an entry is a count
//!   and the instant its window ends. A count after that starts a new
//!   window.
//! - **At most `capacity` keys a limiter**: a new key past it first
//!   drops the windows that have ended, then the entry nearest its end,
//!   logged once per limiter. Entries are kept in order of their end as
//!   well, so neither is a search.
//! - **The counts belong to the process**, not to a version of the
//!   program: a reload keeps them, a restart forgets them.
//!
//! Under `skate test`, `skate run` and anything else that started no
//! server, a thread has a table of its own, kept apart by the version a
//! harness gives each project ([`crate::timers::version`]), and a test
//! starts with none ([`release_test`]), so its limiters start empty. The
//! time is [`crate::timers::now`]: a test's clock once `advanceTime` has
//! moved it.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};

use skate_log::Level;
use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.ratelimit.countInProcess", count),
    ("@skate.ratelimit.readInProcess", read),
    ("@skate.ratelimit.resetInProcess", reset),
];

/// A key, as kept: the first 16 bytes of the limiter's hash of it.
type Key = [u8; 16];

/// One key's window: how many counts, and when it ends (microseconds
/// since the Unix epoch, as a `Timestamp` holds them).
#[derive(Debug, Clone, Copy)]
struct Window {
    count: i64,
    ends: i64,
}

/// One limiter's keys.
#[derive(Default)]
struct Limiter {
    windows: HashMap<Key, Window>,
    /// Every key by the end of its window, soonest first.
    by_end: BTreeSet<(i64, Key)>,
    /// Whether it has logged that it was full.
    told: bool,
}

impl Limiter {
    /// `key`'s window at `now`, if it hasn't ended.
    fn live(&self, key: &Key, now: i64) -> Option<Window> {
        self.windows.get(key).copied().filter(|w| w.ends > now)
    }

    fn forget(&mut self, key: &Key) {
        if let Some(window) = self.windows.remove(key) {
            self.by_end.remove(&(window.ends, *key));
        }
    }

    /// Makes room for one more key under `capacity`: the windows that
    /// ended go, then the one nearest its end. Whether one that hadn't
    /// ended went.
    fn make_room(&mut self, capacity: usize, now: i64) -> bool {
        while let Some(&(ends, key)) = self.by_end.first()
            && ends <= now
        {
            self.by_end.pop_first();
            self.windows.remove(&key);
        }
        let mut evicted = false;
        while self.windows.len() >= capacity {
            let Some((_, key)) = self.by_end.pop_first() else {
                break;
            };
            self.windows.remove(&key);
            evicted = true;
        }
        evicted
    }

    /// Counts one for `key` at `now` in a window of `window`
    /// microseconds: its count and window afterwards, and whether a key
    /// was evicted to make room.
    fn count(&mut self, key: Key, window: i64, capacity: usize, now: i64) -> (Window, bool) {
        if let Some(mut live) = self.live(&key, now) {
            live.count = live.count.saturating_add(1);
            self.windows.insert(key, live);
            return (live, false);
        }
        self.forget(&key);
        let evicted = self.make_room(capacity, now);
        let fresh = Window {
            count: 1,
            ends: now.saturating_add(window),
        };
        self.windows.insert(key, fresh);
        self.by_end.insert((fresh.ends, key));
        (fresh, evicted)
    }
}

/// Every limiter's keys, by its name.
type Table = HashMap<String, Limiter>;

static PROCESS: LazyLock<Mutex<Table>> = LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    /// The thread's own, when no server has started: by version, then name.
    static HERE: RefCell<HashMap<u64, Table>> = RefCell::new(HashMap::new());
}

/// Runs `f` on the table this run's counts are in.
fn with_table<T>(f: impl FnOnce(&mut Table) -> T) -> T {
    if crate::timers::is_serving() {
        let mut table = PROCESS.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut table)
    } else {
        let version = crate::timers::version();
        HERE.with(|here| f(here.borrow_mut().entry(version).or_default()))
    }
}

/// A test has ended: the next starts with no counts.
pub(crate) fn release_test() {
    HERE.with(|here| here.borrow_mut().clear());
}

/// The kept form of a key the limiter passes, `{name}:{hex}`: the first
/// 16 bytes of the hash in hex after the last `:`.
fn kept(key: &str) -> Result<Key, Trap> {
    let hex = key.rsplit(':').next().unwrap_or_default();
    let mut out = [0u8; 16];
    if hex.len() < 32 || !hex.is_char_boundary(32) {
        return Err(wrong("a rate limit's key that isn't its hash"));
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|_| wrong("a rate limit's key that isn't its hash"))?;
    }
    Ok(out)
}

/// A `RateCount`: the count, and the `Duration` left in its window.
fn rate_count(vm: &Vm<'_>, window: Window, now: i64) -> Value {
    vm.std_record(
        "RateCount",
        &[
            ("count", Value::Int(window.count)),
            ("remaining", Value::Int(window.ends.saturating_sub(now))),
        ],
    )
}

/// `countInProcess(name, capacity, key, window)`.
fn count(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let name = vm.arg(args, 0).as_str().to_string();
    let capacity = usize::try_from(vm.arg(args, 1).as_int().max(1)).unwrap_or(usize::MAX);
    let key = kept(vm.arg(args, 2).as_str())?;
    let window = vm.arg(args, 3).as_int();
    let now = crate::timers::now();
    let (counted, evicted) = with_table(|table| {
        let limiter = table.entry(name.clone()).or_default();
        let (counted, evicted) = limiter.count(key, window, capacity, now);
        let first = evicted && !limiter.told;
        limiter.told |= evicted;
        (counted, first)
    });
    if evicted {
        vm.log(
            Level::Warning,
            &format!(
                "rate limiter `{name}` is full ({capacity} keys), so it forgot the key whose window ends soonest to make room: raise its `capacity` if this happens under ordinary traffic (logged only once)"
            ),
        );
    }
    Ok(rate_count(vm, counted, now))
}

/// `readInProcess(name, key)`: the key's window, or `null` when it has
/// none that hasn't ended.
fn read(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let name = vm.arg(args, 0).as_str().to_string();
    let key = kept(vm.arg(args, 1).as_str())?;
    let now = crate::timers::now();
    let live = with_table(|table| table.get(&name).and_then(|l| l.live(&key, now)));
    Ok(match live {
        Some(window) => rate_count(vm, window, now),
        None => Value::Null,
    })
}

/// `resetInProcess(name, key)`.
fn reset(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let name = vm.arg(args, 0).as_str().to_string();
    let key = kept(vm.arg(args, 1).as_str())?;
    with_table(|table| {
        if let Some(limiter) = table.get_mut(&name) {
            limiter.forget(&key);
        }
    });
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> Key {
        [n; 16]
    }

    /// A window ends exactly `window` after its first count: one
    /// microsecond before, the count goes on; at its end, a new window
    /// starts from one.
    #[test]
    fn a_window_starts_at_the_first_count() {
        let mut limiter = Limiter::default();
        assert_eq!(limiter.count(key(1), 100, 10, 1_000).0.count, 1);
        assert_eq!(limiter.count(key(1), 100, 10, 1_099).0.count, 2);
        let (window, _) = limiter.count(key(1), 100, 10, 1_099);
        assert_eq!((window.count, window.ends), (3, 1_100));
        assert!(limiter.live(&key(1), 1_099).is_some());
        assert!(limiter.live(&key(1), 1_100).is_none());
        let (fresh, _) = limiter.count(key(1), 100, 10, 1_100);
        assert_eq!((fresh.count, fresh.ends), (1, 1_200));
        assert_eq!(limiter.by_end.len(), 1);
    }

    /// At capacity, the windows that ended go first, and aren't reported
    /// as evicted; then the entry nearest its end goes, and is.
    #[test]
    fn a_full_limiter_forgets_the_window_nearest_its_end() {
        let mut limiter = Limiter::default();
        limiter.count(key(1), 500, 2, 0); // ends 500
        limiter.count(key(2), 100, 2, 10); // ends 110
        let (_, evicted) = limiter.count(key(3), 1_000, 2, 20);
        assert!(evicted);
        assert!(limiter.live(&key(2), 20).is_none(), "nearest its end");
        assert!(limiter.live(&key(1), 20).is_some());
        assert!(limiter.live(&key(3), 20).is_some());
        // Key 1's window has ended by 600: dropping it makes the room,
        // and isn't reported.
        let (_, evicted) = limiter.count(key(4), 1_000, 2, 600);
        assert!(!evicted);
        assert_eq!(limiter.windows.len(), 2);
        assert!(limiter.live(&key(3), 600).is_some());
    }

    /// Two threads counting through the process's table share one count,
    /// as two workers do.
    #[test]
    fn every_thread_shares_the_process_table() {
        let count_on_a_thread = || {
            std::thread::spawn(|| {
                let mut table = PROCESS.lock().unwrap();
                let limiter = table.entry("shared-by-threads".to_string()).or_default();
                limiter.count(key(9), 1_000_000, 10, 0).0.count
            })
            .join()
            .unwrap()
        };
        let first = count_on_a_thread();
        let second = count_on_a_thread();
        assert_eq!((first, second), (1, 2));
    }

    #[test]
    fn a_key_is_kept_as_the_start_of_its_hash() {
        let hex = "00112233445566778899aabbccddeeff".repeat(2);
        assert_eq!(
            kept(&format!("login/address:{hex}")).unwrap(),
            [
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff
            ]
        );
        assert!(kept("login/address:short").is_err());
    }
}
