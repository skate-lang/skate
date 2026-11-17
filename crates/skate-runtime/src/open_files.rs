//! The open files a server needs, checked once as it starts (decisions:
//! *WebSockets and pub/sub*, 14). Each WebSocket connection is an open
//! file, and so is each request's connection, so a server allowed
//! `websockets.maximum` connections can need more than the 1,024 a
//! process is commonly given. Found as it starts, that's a refusal
//! naming both numbers and the line that fixes it; found later, it's the
//! 1,025th connection failing inside `accept` with an error no user can
//! act on.

use skate_config::{ServerSettings, WebSocketSettings};
use skate_diagnostics::Diagnostic;

/// What each worker may hold open of its own: a SQLite database and the
/// journal, WAL and shared-memory files beside it, or a connection to a
/// database server.
const PER_WORKER: u64 = 4;

/// What the server holds whatever it serves: standard input, output and
/// error, its listening socket, its pid and log files, and what the I/O
/// threads poll with.
const SERVER: u64 = 32;

/// The open files a profile needs, by what needs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenFiles {
    /// `websockets.maximum`.
    pub connections: u64,
    /// `server.queue.capacity`: requests waiting, each holding its
    /// connection.
    pub waiting: u64,
    /// The most workers: requests running, each holding its connection.
    pub workers: u64,
}

/// What `server` and `websockets` need open at once, at most.
pub fn open_files(server: &ServerSettings, websockets: &WebSocketSettings) -> OpenFiles {
    OpenFiles {
        connections: websockets.maximum as u64,
        waiting: server.queue.capacity as u64,
        workers: server.workers.maximum() as u64,
    }
}

impl OpenFiles {
    /// The sum.
    pub fn need(&self) -> u64 {
        self.connections + self.waiting + self.workers * (1 + PER_WORKER) + SERVER
    }

    /// Raises this process's limit on open files toward what's needed,
    /// as far as the system lets it go: to the hard limit, or where that
    /// is unlimited, to the need. Returns the limit before and after.
    #[cfg(unix)]
    pub fn raise(&self) -> (u64, u64) {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let read = || getrlimit(Resource::Nofile).current.unwrap_or(u64::MAX);
        let before = read();
        if before >= self.need() {
            return (before, before);
        }
        let limits = getrlimit(Resource::Nofile);
        // macOS refuses an unlimited soft limit for open files, so where
        // the hard one is unlimited, the need is asked for.
        let tries = [limits.maximum, Some(self.need())];
        for current in tries.into_iter().flatten() {
            let raised = Rlimit {
                current: Some(current),
                maximum: limits.maximum,
            };
            if current > before && setrlimit(Resource::Nofile, raised).is_ok() {
                break;
            }
        }
        (before, read())
    }

    #[cfg(not(unix))]
    pub fn raise(&self) -> (u64, u64) {
        (u64::MAX, u64::MAX)
    }

    /// E0735, when a process that may open `limit` files can't hold what
    /// `profile` needs.
    pub fn refusal(&self, limit: u64, profile: &str) -> Option<Diagnostic> {
        let need = self.need();
        if need <= limit {
            return None;
        }
        let running = self.workers;
        let worker_files = running * PER_WORKER;
        let mut diagnostic = Diagnostic::error(
            "E0735",
            format!(
                "the server needs {need} open files, and this process may open only {limit}"
            ),
        )
        .note(format!(
            "Each WebSocket connection is an open file, and so is each request's connection: {} for `websockets.maximum`, {} for requests ({} waiting, as `server.queue.capacity` allows, and {running} running), {worker_files} for what the workers open themselves ({PER_WORKER} each) and {SERVER} for the server's own. The server raises its own limit as far as the system lets it, and {limit} is as far as that goes.",
            self.connections,
            self.waiting + running,
            self.waiting,
        ))
        .help(format!(
            "raise the limit where the server is started: `ulimit -n {need}` in the shell or script that runs `skate serve`, or `LimitNOFILE={need}` in the `[Service]` section of its systemd unit"
        ));
        let others = need - self.connections;
        if let Some(fit) = limit.checked_sub(others).filter(|fit| *fit >= 1) {
            diagnostic = diagnostic.help(format!(
                "or hold fewer WebSocket connections at once: {fit} would fit\n    [profiles.{profile}.websockets]\n    maximum = {fit}"
            ));
        }
        Some(diagnostic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skate_config::{QueueSettings, Workers};
    use std::time::Duration;

    fn files(maximum: usize, capacity: usize, workers: usize) -> OpenFiles {
        let server = ServerSettings {
            address: skate_config::Address::Tcp("127.0.0.1:0".into()),
            workers: Workers::Range {
                minimum: 1,
                maximum: workers,
            },
            queue: QueueSettings {
                capacity,
                wait: Duration::from_secs(1),
            },
            shutdown_timeout: Duration::from_secs(1),
        };
        let mut websockets = skate_config::Config::default().profiles[0].websockets;
        websockets.maximum = maximum;
        open_files(&server, &websockets)
    }

    /// The need is the connections, the requests waiting and running,
    /// four files of each worker's own and the server's 32, and it's the
    /// workers' maximum that counts.
    #[test]
    fn the_need_sums_connections_requests_workers_and_the_server() {
        assert_eq!(files(1024, 256, 8).need(), 1024 + 256 + 8 + 32 + 32);
        assert_eq!(files(10, 4, 2).need(), 10 + 4 + 2 + 8 + 32);
    }

    /// At exactly the need the server starts; one file fewer is E0735,
    /// naming both numbers, the line to write, and the `maximum` that
    /// would fit.
    #[test]
    fn a_limit_one_below_the_need_is_refused_and_the_need_itself_is_not() {
        let files = files(1024, 256, 8);
        assert_eq!(files.refusal(1352, "production"), None);
        let refusal = files.refusal(1351, "production").unwrap();
        let rendered =
            skate_diagnostics::render_human(&[refusal], &skate_diagnostics::Files::new(), false);
        assert_eq!(
            rendered,
            "error[E0735]: the server needs 1352 open files, and this process may open only 1351
  │
  ├ note: Each WebSocket connection is an open file, and so is each request's connection: 1024 for `websockets.maximum`, 264 for requests (256 waiting, as `server.queue.capacity` allows, and 8 running), 32 for what the workers open themselves (4 each) and 32 for the server's own. The server raises its own limit as far as the system lets it, and 1351 is as far as that goes.
  ├ help: raise the limit where the server is started: `ulimit -n 1352` in the shell or script that runs `skate serve`, or `LimitNOFILE=1352` in the `[Service]` section of its systemd unit
  ╰ help: or hold fewer WebSocket connections at once: 1023 would fit
              [profiles.production.websockets]
              maximum = 1023

"
        );
    }

    /// With too few files even for the requests, fewer connections
    /// wouldn't help, so only the limit is offered.
    #[test]
    fn a_limit_below_the_rest_offers_only_raising_it() {
        let refusal = files(1024, 256, 8).refusal(256, "qa").unwrap();
        assert_eq!(refusal.help.len(), 1);
    }
}
