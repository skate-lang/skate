//! The clock a held connection's timers run on: when to ping a silent
//! client, when to give up on one, how long to wait for a client's
//! close. The system's, or for a test one it moves by hand, passed in
//! by the test's own process: a test can't wait thirty seconds for a
//! ping, and shouldn't guess at a shorter one. Nothing in a server
//! chooses the manual one.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::sync::watch;

/// Times are durations since the clock began.
#[derive(Clone, Default)]
pub enum Clock {
    #[default]
    System,
    Manual(Arc<ManualClock>),
}

/// When the system clock began, for this process.
fn origin() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

impl Clock {
    pub(crate) fn now(&self) -> Duration {
        match self {
            Clock::System => origin().elapsed(),
            Clock::Manual(clock) => clock.now(),
        }
    }

    /// Completes once the clock reads `at`.
    pub(crate) async fn sleep_until(&self, at: Duration) {
        match self {
            Clock::System => {
                tokio::time::sleep_until(tokio::time::Instant::from_std(origin() + at)).await;
            }
            Clock::Manual(clock) => clock.sleep_until(at).await,
        }
    }
}

/// A clock that moves only when a test moves it.
pub struct ManualClock {
    now: watch::Sender<Duration>,
    /// When each timer waiting on it is due, so a test can move the
    /// clock once the timer it means to fire is set.
    sleepers: Mutex<Vec<Duration>>,
}

impl ManualClock {
    pub fn new() -> Arc<ManualClock> {
        Arc::new(ManualClock {
            now: watch::channel(Duration::ZERO).0,
            sleepers: Mutex::new(Vec::new()),
        })
    }

    pub fn now(&self) -> Duration {
        *self.now.borrow()
    }

    /// Moves the clock on by `by`, firing every timer due by then.
    pub fn advance(&self, by: Duration) {
        self.now.send_modify(|now| *now += by);
    }

    /// Waits, for up to five seconds of real time, until a timer is due
    /// at `at`. Returns whether one is.
    pub fn wait_for_timer(&self, at: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            if self.sleepers().contains(&at) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    fn sleepers(&self) -> std::sync::MutexGuard<'_, Vec<Duration>> {
        self.sleepers.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn sleep_until(&self, at: Duration) {
        /// Takes the timer off the list however the wait ends.
        struct Sleeping<'a>(&'a ManualClock, Duration);
        impl Drop for Sleeping<'_> {
            fn drop(&mut self) {
                let mut sleepers = self.0.sleepers();
                if let Some(i) = sleepers.iter().position(|at| *at == self.1) {
                    sleepers.swap_remove(i);
                }
            }
        }
        let mut now = self.now.subscribe();
        self.sleepers().push(at);
        let _sleeping = Sleeping(self, at);
        // The sender lives as long as the clock, which outlives this.
        let _ = now.wait_for(|now| *now >= at).await.map(|_| ());
    }
}
