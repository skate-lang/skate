//! The open files a server needs, checked once as it starts (decisions:
//! *WebSockets and pub/sub*, 14 and 30). Each connection is an open
//! file: the `server.connections.maximum` clients may hold open, and
//! the `websockets.maximum` WebSockets and `eventStreams.maximum` event
//! streams the server holds besides, so a server can need more than the
//! 1,024 a process is commonly given. Found as it starts, that's a refusal
//! naming the numbers and the line that fixes it; found later, it's the
//! 1,025th connection failing inside `accept` with an error no user can
//! act on.

use skate_config::{EventStreamSettings, ServerSettings, WebSocketSettings};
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
    pub websockets: u64,
    /// `eventStreams.maximum`.
    pub event_streams: u64,
    /// `server.connections.maximum`: the connections clients hold open,
    /// idle or with a request waiting or running.
    pub connections: u64,
    /// The most workers, each opening files of its own.
    pub workers: u64,
}

/// What `server`, `websockets` and `event_streams` need open at once, at
/// most.
pub fn open_files(
    server: &ServerSettings,
    websockets: &WebSocketSettings,
    event_streams: &EventStreamSettings,
) -> OpenFiles {
    OpenFiles {
        websockets: websockets.maximum as u64,
        event_streams: event_streams.maximum as u64,
        connections: server.connections.maximum as u64,
        workers: server.workers.maximum() as u64,
    }
}

impl OpenFiles {
    /// The sum.
    pub fn need(&self) -> u64 {
        self.connections + self.websockets + self.event_streams + self.workers * PER_WORKER + SERVER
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
        let worker_files = self.workers * PER_WORKER;
        let mut diagnostic = Diagnostic::error(
            "E0735",
            format!(
                "the server needs {need} open files, and this process may open only {limit}"
            ),
        )
        .note(format!(
            "Each connection is an open file: {} for `server.connections.maximum`, {} for `websockets.maximum`, {} for `eventStreams.maximum`, {worker_files} for what the {} workers open themselves ({PER_WORKER} each) and {SERVER} for the server's own. The server raises its own limit as far as the system lets it, and {limit} is as far as that goes.",
            self.connections,
            self.websockets,
            self.event_streams,
            self.workers,
        ))
        .help(format!(
            "raise the limit where the server is started: `ulimit -n {need}` in the shell or script that runs `skate serve`, or `LimitNOFILE={need}` in the `[Service]` section of its systemd unit"
        ));
        let connections = self.websockets + self.event_streams;
        let others = need - connections;
        if let Some(fit) = limit.checked_sub(others).filter(|fit| *fit >= 2) {
            // The room shared as the two maxima share it now, each kind
            // keeping at least one.
            let websockets = (fit * self.websockets / connections).clamp(1, fit - 1);
            let event_streams = fit - websockets;
            diagnostic = diagnostic.help(format!(
                "or hold fewer connections at once: {fit} WebSockets and event streams between them would fit\n    [profiles.{profile}.websockets]\n    maximum = {websockets}\n    [profiles.{profile}.eventStreams]\n    maximum = {event_streams}"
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

    fn files(websockets: usize, streams: usize, connections: usize, workers: usize) -> OpenFiles {
        let server = ServerSettings {
            address: skate_config::Address::Tcp("127.0.0.1:0".into()),
            workers: Workers::Range {
                minimum: 1,
                maximum: workers,
            },
            queue: QueueSettings {
                capacity: 256,
                wait: Duration::from_secs(1),
            },
            connections: skate_config::ConnectionSettings {
                maximum: connections,
                stall: Duration::from_secs(30),
            },
            shutdown_timeout: Duration::from_secs(1),
        };
        let profile = &skate_config::Config::default().profiles[0];
        let mut sockets = profile.websockets;
        sockets.maximum = websockets;
        let mut event_streams = profile.event_streams;
        event_streams.maximum = streams;
        open_files(&server, &sockets, &event_streams)
    }

    /// The need is the connections clients hold, the WebSockets and the
    /// event streams, four files of each worker's own and the server's
    /// 32, and it's the workers' maximum that counts. The queue's
    /// capacity (256 here) isn't counted: a waiting request holds one
    /// of the connections.
    // describes: "tools/skate-toml/server#connections.maximum"
    #[test]
    fn the_need_sums_connections_streams_workers_and_the_server() {
        assert_eq!(
            files(1024, 1024, 300, 8).need(),
            300 + 1024 + 1024 + 32 + 32
        );
        assert_eq!(files(10, 3, 4, 2).need(), 4 + 10 + 3 + 8 + 32);
    }

    /// At exactly the need the server starts; one file fewer is E0735,
    /// naming the numbers, the line to write, and maxima that would fit.
    /// A limit that would hold the WebSockets alone doesn't hold both.
    #[test]
    fn a_limit_one_below_the_need_is_refused_and_the_need_itself_is_not() {
        let files = files(1024, 512, 300, 8);
        assert_eq!(files.refusal(1900, "production"), None);
        let refusal = files.refusal(1899, "production").unwrap();
        let rendered =
            skate_diagnostics::render_human(&[refusal], &skate_diagnostics::Files::new(), false);
        assert_eq!(
            rendered,
            "error[E0735]: the server needs 1900 open files, and this process may open only 1899
  │
  ├ note: Each connection is an open file: 300 for `server.connections.maximum`, 1024 for `websockets.maximum`, 512 for `eventStreams.maximum`, 32 for what the 8 workers open themselves (4 each) and 32 for the server's own. The server raises its own limit as far as the system lets it, and 1899 is as far as that goes.
  ├ help: raise the limit where the server is started: `ulimit -n 1900` in the shell or script that runs `skate serve`, or `LimitNOFILE=1900` in the `[Service]` section of its systemd unit
  ╰ help: or hold fewer connections at once: 1535 WebSockets and event streams between them would fit
              [profiles.production.websockets]
              maximum = 1023
              [profiles.production.eventStreams]
              maximum = 512

"
        );
        // 1,388 holds the 1,024 WebSockets and the rest, not the streams
        // too.
        assert!(files.refusal(1388, "production").is_some());
    }

    /// With too few files even for the requests, fewer connections
    /// wouldn't help, so only the limit is offered.
    #[test]
    fn a_limit_below_the_rest_offers_only_raising_it() {
        let refusal = files(1024, 1024, 300, 8).refusal(300, "qa").unwrap();
        assert_eq!(refusal.help.len(), 1);
    }
}
