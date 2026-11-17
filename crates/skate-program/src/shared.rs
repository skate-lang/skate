//! The memory a server's workers keep between requests: the program's
//! top-level constants, checked against `[limits] shared` once, before
//! serving. Each worker thread thaws its own copy of a constant the first
//! time a request there reads it, and keeps it for every later request,
//! so the copies count once per worker; the `bytes` the constants hold
//! (an embedded file's) are one buffer every thread shares, so they count
//! once. Sizes are the memory count's own (see `skate_vm::heap`), worked
//! out from the frozen constants without thawing them, and assume every
//! constant is read on every worker, which is what a long-running server
//! comes to.

use std::collections::HashSet;

use skate_config::{Profile, Workers, show_bytes as show, show_bytes_up as show_up};
use skate_diagnostics::Diagnostic;

use crate::Loaded;

/// What the constants take across a number of workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedMemory {
    /// Bytes of one worker's copy of every constant.
    pub per_worker: u64,
    pub workers: usize,
    /// Bytes of the `bytes` buffers the constants hold, kept once for
    /// every worker.
    pub bytes: u64,
    /// Every constant that takes anything, the most first.
    pub constants: Vec<ConstantSize>,
}

/// One top-level constant's part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstantSize {
    pub name: String,
    /// The file declaring it.
    pub file: String,
    /// Bytes of each worker's copy.
    pub copy: u64,
    /// Bytes of the shared buffers first met in it.
    pub bytes: u64,
}

impl ConstantSize {
    /// What it adds to the total across `workers`.
    fn takes(&self, workers: usize) -> u64 {
        self.copy.saturating_mul(workers as u64) + self.bytes
    }
}

/// How many of the largest constants a refusal names.
const NAMED: usize = 3;

impl Loaded {
    /// The server's check before serving under `profile`: what the
    /// constants take with its most workers, or E0720 when that's more
    /// than its `[limits] shared`.
    pub fn check_shared(&self, profile: &Profile) -> Result<SharedMemory, Box<Diagnostic>> {
        let workers = profile.server.workers;
        let shared = self.shared_memory(workers.maximum());
        match shared.refusal(profile.limits.shared, &profile.name, workers) {
            Some(refusal) => Err(Box::new(refusal)),
            None => Ok(shared),
        }
    }

    /// What the program's constants would take with `workers` workers,
    /// each keeping its own copy.
    pub fn shared_memory(&self, workers: usize) -> SharedMemory {
        let sizes = self.globals.sizes();
        // A `Shared` value a constant holds is counted as part of it, at
        // what it holds now: each worker keeps a copy of that too.
        let mut counted = HashSet::new();
        let held: Vec<(u64, u64)> = self
            .globals
            .iter()
            .map(|constant| {
                constant
                    .resources()
                    .iter()
                    .filter(|r| r.kind == "Shared" && counted.insert(r.id))
                    .filter_map(|r| skate_std::shared::size(r.id))
                    .fold((0, 0), |(copy, bytes), size| {
                        (copy + size.copy, bytes + size.bytes)
                    })
            })
            .collect();
        let mut constants: Vec<ConstantSize> = self
            .code
            .globals
            .iter()
            .zip(sizes.constants.iter().zip(&sizes.bytes))
            .zip(&held)
            .map(
                |((global, (copy, bytes)), (shared_copy, shared_bytes))| ConstantSize {
                    name: global.name.clone(),
                    file: self
                        .code
                        .functions
                        .get(global.init.0 as usize)
                        .and_then(|init| self.code.files.get(init.file as usize))
                        .cloned()
                        .unwrap_or_default(),
                    copy: *copy as u64 + shared_copy,
                    bytes: *bytes as u64 + shared_bytes,
                },
            )
            .filter(|c| c.copy + c.bytes > 0)
            .collect();
        constants.sort_by_key(|c| std::cmp::Reverse(c.takes(workers)));
        SharedMemory {
            per_worker: sizes.constants.iter().map(|&size| size as u64).sum::<u64>()
                + held.iter().map(|(copy, _)| copy).sum::<u64>(),
            workers,
            bytes: sizes.bytes.iter().map(|&size| size as u64).sum::<u64>()
                + held.iter().map(|(_, bytes)| bytes).sum::<u64>(),
            constants,
        }
    }

    /// What `[limits] shared` leaves the `Shared` values once the
    /// constants are counted, with `workers` workers each keeping a
    /// copy: what a `set` is checked against.
    pub fn shared_budget(&self, profile: &Profile, workers: usize) -> skate_std::shared::Budget {
        let sizes = self.globals.sizes();
        let per_worker: u64 = sizes.constants.iter().map(|&size| size as u64).sum();
        let bytes: u64 = sizes.bytes.iter().map(|&size| size as u64).sum();
        skate_std::shared::Budget {
            limit: profile.limits.shared,
            workers,
            constants: per_worker.saturating_mul(workers as u64) + bytes,
            profile: profile.name.clone(),
        }
    }
}

impl SharedMemory {
    /// Bytes across every worker: each one's copy, and the shared
    /// buffers once.
    pub fn total(&self) -> u64 {
        self.per_worker.saturating_mul(self.workers as u64) + self.bytes
    }

    /// The startup log's line: `shared memory: 3.1MB per worker × 8
    /// workers + 1.2MB of bytes kept once = 26MB of 256MB`.
    pub fn summary(&self, limit: u64) -> String {
        format!(
            "shared memory: {} per worker × {} + {} of bytes kept once = {} of {}",
            show(self.per_worker),
            count(self.workers, "worker"),
            show(self.bytes),
            show_up(self.total()),
            skate_config::show_size(limit)
        )
    }

    /// E0720, when the constants would take more than `limit` under
    /// `profile`, whose workers are `workers`.
    pub fn refusal(&self, limit: u64, profile: &str, workers: Workers) -> Option<Diagnostic> {
        let total = self.total();
        if total <= limit {
            return None;
        }
        let mut diagnostic = Diagnostic::error(
            "E0720",
            format!(
                "the top-level constants would take {} across {}, more than `[limits] shared` allows ({})",
                show_up(total),
                count(self.workers, "worker"),
                skate_config::show_size(limit),
            ),
        );
        let mut largest = String::new();
        let shown = &self.constants[..self.constants.len().min(NAMED)];
        let width = shown
            .iter()
            .map(|c| c.name.len() + c.file.len())
            .max()
            .unwrap_or(0);
        for constant in shown {
            let copies = format!("{} per worker", show(constant.copy));
            let bytes = format!("{} of bytes", show(constant.bytes));
            let parts = match (constant.copy, constant.bytes) {
                (_, 0) => vec![copies],
                (0, _) => vec![bytes],
                (copy, shared) if shared > copy => vec![bytes, copies],
                _ => vec![copies, bytes],
            };
            let pad = width - constant.name.len() - constant.file.len();
            largest.push_str(&format!(
                "\n    `{}` in {}{}   {}",
                constant.name,
                constant.file,
                " ".repeat(pad),
                parts.join(" and ")
            ));
        }
        if let Some(rest) = self.constants.get(NAMED..).filter(|rest| !rest.is_empty()) {
            let takes: u64 = rest.iter().map(|c| c.takes(self.workers)).sum();
            largest.push_str(&format!(
                "\n    and {} more, taking {} in all",
                count(rest.len(), "constant"),
                show(takes)
            ));
        }
        let bytes = match self.bytes {
            0 => String::new(),
            bytes => format!(
                "; `bytes` (such as an embedded file's) are one copy for all of them, {}",
                show(bytes)
            ),
        };
        diagnostic = diagnostic.note(format!(
            "Each worker keeps its own copy of the top-level constants between requests, {}, so {} take {}{bytes}. The largest:{largest}",
            show(self.per_worker),
            count(self.workers, "worker"),
            show_up(self.per_worker.saturating_mul(self.workers as u64)),
        ));
        diagnostic = diagnostic.help(format!(
            "raise the limit in `skate.toml`:\n    [profiles.{profile}.limits]\n    shared = '{}MB'",
            total.div_ceil(1 << 20)
        ));
        // The most workers whose copies fit beside the shared buffers.
        let fit = limit
            .checked_sub(self.bytes)
            .and_then(|room| room.checked_div(self.per_worker))
            .unwrap_or(0);
        if fit >= 1 {
            let fit = fit as usize;
            let line = match workers {
                Workers::Range { minimum, .. } if minimum < fit => {
                    format!("workers = {{ minimum = {minimum}, maximum = {fit} }}")
                }
                _ => format!("workers = {fit}"),
            };
            diagnostic = diagnostic.help(format!(
                "or run fewer workers: {fit} would fit\n    [profiles.{profile}.server]\n    {line}"
            ));
        }
        if let Some(first) = self.constants.first().filter(|c| c.copy > 0) {
            diagnostic = diagnostic.help(format!(
                "or make `{}` inside the function that needs it, instead of at the top level: a value a request makes counts against that request's `[limits] memory`, and is gone when it ends",
                first.name
            ));
        }
        Some(diagnostic)
    }
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_rounded_to_the_nearest() {
        assert_eq!(show(0), "0B");
        assert_eq!(show(1023), "1023B");
        assert_eq!(show(1024 + 511), "1KB");
        assert_eq!(show(1024 + 512), "2KB");
        assert_eq!(show((3 << 20) + 1), "3.0MB");
        assert_eq!(show((3 << 20) + (1 << 18) - 1), "3.2MB");
        assert_eq!(show((3 << 20) + (1 << 18)), "3.3MB");
        assert_eq!(show((26 << 20) + (1 << 19) - 1), "26MB");
        assert_eq!(show((26 << 20) + (1 << 19)), "27MB");
    }

    /// A total just over a limit doesn't read as the limit itself.
    #[test]
    fn totals_are_rounded_up() {
        assert_eq!(show_up(1025), "2KB");
        assert_eq!(show_up(3 << 20), "3.0MB");
        assert_eq!(show_up((3 << 20) + 1), "3.1MB");
        assert_eq!(show_up(26 << 20), "26MB");
        assert_eq!(show_up((26 << 20) + 1), "27MB");
    }
}
