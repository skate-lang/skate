//! `limits.bodies`: what the bodies of every request at once may take
//! (decisions: *Hardening the paths client data takes*, 2). A request
//! sets its body's space aside before reading it, from its
//! `Content-Length`, or as a body without one arrives, and gives it back
//! once it's answered; one that doesn't fit is answered 503. Without it,
//! `limits.body` bounds each body but not how many arrive at once.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The space left for bodies.
pub(crate) struct Bodies {
    left: AtomicU64,
}

impl Bodies {
    pub(crate) fn new(total: u64) -> Arc<Bodies> {
        Arc::new(Bodies {
            left: AtomicU64::new(total),
        })
    }

    /// Sets `bytes` aside, if there's room.
    pub(crate) fn reserve(self: &Arc<Bodies>, bytes: u64) -> Option<Reserved> {
        self.take(bytes).then(|| Reserved {
            bodies: Arc::clone(self),
            held: bytes,
        })
    }

    fn take(&self, bytes: u64) -> bool {
        let mut left = self.left.load(Ordering::Acquire);
        loop {
            let Some(after) = left.checked_sub(bytes) else {
                return false;
            };
            match self
                .left
                .compare_exchange(left, after, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(now) => left = now,
            }
        }
    }

    /// What's left, for a test.
    #[cfg(test)]
    fn left(&self) -> u64 {
        self.left.load(Ordering::Acquire)
    }
}

/// Space one request's body holds, given back when it's dropped.
pub(crate) struct Reserved {
    bodies: Arc<Bodies>,
    held: u64,
}

impl Reserved {
    /// Holds `bytes` in all, taking more if there's room; `false` when
    /// there isn't, holding what it held.
    pub(crate) fn grow(&mut self, bytes: u64) -> bool {
        if bytes <= self.held {
            return true;
        }
        if !self.bodies.take(bytes - self.held) {
            return false;
        }
        self.held = bytes;
        true
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        self.bodies.left.fetch_add(self.held, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Space is taken up to the total exactly, refused one byte past
    /// it, and given back when each reservation goes.
    #[test]
    fn space_is_reserved_up_to_the_total_and_given_back() {
        let bodies = Bodies::new(100);
        let mut first = bodies.reserve(60).unwrap();
        assert!(bodies.reserve(41).is_none());
        let second = bodies.reserve(40).unwrap();
        assert_eq!(bodies.left(), 0);
        assert!(!first.grow(61));
        drop(second);
        assert!(first.grow(100));
        assert!(bodies.reserve(1).is_none());
        drop(first);
        assert_eq!(bodies.left(), 100);
    }
}
