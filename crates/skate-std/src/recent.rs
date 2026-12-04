//! A cache that keeps only the entries used most recently, up to a fixed
//! count: for what a thread compiles once and reuses (a regex, a route's
//! pattern), whose text a program may build from a request's values. A
//! cache that kept every text it was given would grow with every new
//! one, outside any run's memory limit: 20,000 patterns built from
//! interpolations once held about 690MB.
//!
//! A program's own patterns are far fewer than the count, so they stay;
//! a stream of distinct ones pushes out the least recently used.

use std::collections::HashMap;

/// How many entries each cache keeps. Hundreds of patterns in one
/// program is a large one; past that, each still works, compiled again
/// when it comes back.
pub(crate) const KEPT: usize = 256;

pub(crate) struct Recent<V> {
    /// Each entry, with when it was last used.
    entries: HashMap<String, (V, u64)>,
    /// Counts uses, so a smaller stamp was used longer ago.
    clock: u64,
}

impl<V: Clone> Recent<V> {
    pub(crate) fn new() -> Recent<V> {
        Recent {
            entries: HashMap::new(),
            clock: 0,
        }
    }

    /// The entry for `key`, marked as just used.
    pub(crate) fn find(&mut self, key: &str) -> Option<V> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(key).map(|(value, used)| {
            *used = clock;
            value.clone()
        })
    }

    /// Keeps `value` for `key`; when the cache is full, the entry used
    /// longest ago goes. Finding it is a walk over the entries, which
    /// happens only when a new pattern is compiled, a far larger cost.
    pub(crate) fn insert(&mut self, key: String, value: V) {
        self.clock += 1;
        if self.entries.len() >= KEPT && !self.entries.contains_key(&key) {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key, (value, self.clock));
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Full, the cache drops the entry used longest ago, not the one
    /// made longest ago: the first entry, used again, stays.
    #[test]
    fn the_entry_used_longest_ago_goes() {
        let mut recent = Recent::new();
        for i in 0..KEPT {
            recent.insert(i.to_string(), i);
        }
        assert_eq!(recent.find("0"), Some(0));
        recent.insert("new".to_string(), KEPT);
        assert_eq!(recent.count(), KEPT);
        assert_eq!(recent.find("0"), Some(0));
        assert_eq!(recent.find("1"), None);
        assert_eq!(recent.find("2"), Some(2));
        assert_eq!(recent.find("new"), Some(KEPT));
    }

    /// However many distinct keys come, it holds no more than [`KEPT`].
    #[test]
    fn many_keys_keep_the_cache_at_its_count() {
        let mut recent = Recent::new();
        for i in 0..10 * KEPT {
            recent.insert(i.to_string(), i);
        }
        assert_eq!(recent.count(), KEPT);
        assert_eq!(
            recent.find(&(10 * KEPT - 1).to_string()),
            Some(10 * KEPT - 1)
        );
        // Kept again under a key it holds, nothing else goes.
        recent.insert((10 * KEPT - 1).to_string(), 0);
        assert_eq!(recent.count(), KEPT);
        assert_eq!(
            recent.find(&(10 * KEPT - 2).to_string()),
            Some(10 * KEPT - 2)
        );
    }
}
