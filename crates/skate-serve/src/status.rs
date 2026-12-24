//! What a running server is doing, for `skate serve status` (decisions:
//! *WebSockets and pub/sub*, 36; *Daemon mode and server control*).
//!
//! `status` can't ask the server anything, so the server writes what it
//! counts beside its pid file, as `<pidFile>.status`, every [`EVERY`]:
//! the workers and the queue, the WebSockets and event streams it holds,
//! the groups they're in, the timers waiting, and the subscriptions, by
//! the version that holds each. The file is written under another name
//! and renamed over the last, so a reader never sees half of one, and
//! it's removed when the server stops.
//!
//! A server that's killed leaves the file behind. So `status` decides
//! from the pid file's lock whether the server is running, and reads the
//! counts only from a running server's file. It shows them with their
//! age. A control socket that answers with live counts would be a better
//! design, and could give the same output.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use skate_runtime::Current;

/// How often the server counts.
pub const EVERY: Duration = Duration::from_secs(5);

/// Where the counts of the server holding `pid_file` are.
pub fn path(pid_file: &Path) -> PathBuf {
    let mut path = pid_file.as_os_str().to_owned();
    path.push(".status");
    PathBuf::from(path)
}

/// The file as the server writes it.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct File {
    about: String,
    /// The server's process id: counts in a file another process wrote
    /// aren't this server's.
    pub pid: u32,
    pub counts: Counts,
}

/// What the server counted, at one moment. Its JSON is the `counts` of
/// `skate serve status --format json`'s `server`, so it's part of the
/// public schema.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    /// When, as RFC 3339 in UTC, to the second.
    pub at: String,
    pub workers: Workers,
    /// Requests, and the connections' and timers' runs, waiting in the
    /// queue for a worker.
    pub requests_waiting: usize,
    pub connections: Connections,
    pub groups: Groups,
    /// Timers set and not yet fallen due.
    pub timers: usize,
    pub subscriptions: usize,
    /// The same, by the version of the program that holds each: more
    /// than one while a reload's old version is being let go of.
    pub versions: Vec<Version>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workers {
    pub running: usize,
    pub busy: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connections {
    pub open: usize,
    /// How many may be open: `websockets.maximum` and
    /// `eventStreams.maximum` together.
    pub maximum: usize,
    pub web_sockets: usize,
    /// Absent from an older server's file, which had none.
    #[serde(default)]
    pub event_streams: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Groups {
    /// Groups with a member, in every `ConnectionGroups`.
    pub count: usize,
    /// Their members: a connection in two groups counts in each.
    pub members: usize,
    /// Connections closed for falling more than their buffer behind
    /// (`websockets.buffer`, 1013; `eventStreams.buffer`), since the
    /// server started.
    pub fell_behind: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub version: u64,
    /// Whether new requests run on it.
    pub serving: bool,
    pub web_sockets: usize,
    #[serde(default)]
    pub event_streams: usize,
    pub timers: usize,
    pub subscriptions: usize,
}

/// Counts what the server serving on `current` is doing now.
fn count(current: &Current) -> Counts {
    let runtime = current.counts();
    let timers = skate_std::timers::waiting();
    let subscriptions = skate_std::channel::serve::subscriptions();
    let tally = skate_std::groups::tally();
    let serving = current.handler().version();
    let numbers: BTreeSet<u64> = runtime
        .websockets
        .keys()
        .chain(runtime.event_streams.keys())
        .chain(timers.keys())
        .chain(subscriptions.keys())
        .copied()
        .chain([serving])
        .collect();
    let of = |counts: &BTreeMap<u64, usize>, version: u64| counts.get(&version).copied();
    let versions = numbers
        .into_iter()
        .map(|version| Version {
            version,
            serving: version == serving,
            web_sockets: of(&runtime.websockets, version).unwrap_or_default(),
            event_streams: of(&runtime.event_streams, version).unwrap_or_default(),
            timers: of(&timers, version).unwrap_or_default(),
            subscriptions: of(&subscriptions, version).unwrap_or_default(),
        })
        .collect();
    let web_sockets = runtime.websockets.values().sum();
    let event_streams = runtime.event_streams.values().sum();
    Counts {
        at: now(),
        workers: Workers {
            running: runtime.workers,
            busy: runtime.busy,
        },
        requests_waiting: runtime.waiting,
        connections: Connections {
            open: web_sockets + event_streams,
            maximum: runtime.websockets_maximum + runtime.event_streams_maximum,
            web_sockets,
            event_streams,
        },
        groups: Groups {
            count: tally.groups,
            members: tally.members,
            fell_behind: runtime.fell_behind,
        },
        timers: timers.values().sum(),
        subscriptions: subscriptions.values().sum(),
        versions,
    }
}

/// Now, as RFC 3339 in UTC, to the second.
fn now() -> String {
    let now = jiff::Timestamp::now();
    jiff::Timestamp::from_second(now.as_second())
        .unwrap_or(now)
        .to_string()
}

/// Writes the counts to `path` through a file beside it, renamed over
/// it, so a reader finds the last whole file or this one.
fn write(path: &Path, counts: Counts) -> std::io::Result<()> {
    let pid = std::process::id();
    let file = File {
        about: format!(
            "What process {pid} was doing. The server writes this file every {}s for `skate serve status`, and removes it when it stops.",
            EVERY.as_secs()
        ),
        pid,
        counts,
    };
    let mut next = path.as_os_str().to_owned();
    next.push(".new");
    let next = PathBuf::from(next);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .open(&next)?;
    out.write_all(
        serde_json::to_string_pretty(&file)
            .expect("counts encode")
            .as_bytes(),
    )?;
    out.flush()?;
    drop(out);
    std::fs::rename(&next, path)
}

/// The counts in the file at `path`, if there's one that can be read.
pub fn read(path: &Path) -> Option<File> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// The server's counting, on a thread of its own: stopped, and its file
/// removed, when it's dropped.
pub struct Writer {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
    path: PathBuf,
}

impl Writer {
    /// Counts now, and every [`EVERY`] after, into `path`. A file that
    /// can't be written isn't a reason to stop serving: `status` says
    /// it has no counts.
    pub fn start(path: PathBuf, current: Arc<Current>) -> std::io::Result<Writer> {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let file = path.clone();
        let thread = std::thread::Builder::new()
            .name("skate-status".into())
            .spawn(move || {
                loop {
                    let _ = write(&file, count(&current));
                    match stopped.recv_timeout(EVERY) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })?;
        Ok(Writer {
            stop: Some(stop),
            thread: Some(thread),
            path,
        })
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `1 thing`, `2 things`.
fn count_of(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The lines `skate serve status` prints under the ones it always has,
/// each labelled in the same column: `workers        8 (3 busy), 0
/// requests waiting`. `age` is how long ago the counts were made.
pub fn lines(counts: &Counts, age: Option<Duration>) -> Vec<(String, String)> {
    let mut lines = vec![
        (
            "workers".to_string(),
            format!(
                "{} ({} busy), {} waiting",
                counts.workers.running,
                counts.workers.busy,
                count_of(counts.requests_waiting, "request", "requests")
            ),
        ),
        (
            "connections".to_string(),
            format!(
                "{} open of {} ({} WebSocket, {})",
                counts.connections.open,
                counts.connections.maximum,
                counts.connections.web_sockets,
                count_of(
                    counts.connections.event_streams,
                    "event stream",
                    "event streams"
                ),
            ),
        ),
        (
            "groups".to_string(),
            format!(
                "{} ({}), {} closed since start because their buffer was full",
                counts.groups.count,
                count_of(counts.groups.members, "member", "members"),
                count_of(
                    usize::try_from(counts.groups.fell_behind).unwrap_or(usize::MAX),
                    "connection",
                    "connections"
                ),
            ),
        ),
        ("timers".to_string(), format!("{} waiting", counts.timers)),
        (
            "subscriptions".to_string(),
            counts.subscriptions.to_string(),
        ),
    ];
    for version in &counts.versions {
        if version.serving {
            continue;
        }
        lines.push((
            format!("version {}", version.version),
            format!(
                "being released, with {}, {}, {}, and {}",
                count_of(version.web_sockets, "WebSocket", "WebSockets"),
                count_of(version.event_streams, "event stream", "event streams"),
                count_of(version.timers, "timer", "timers"),
                count_of(version.subscriptions, "subscription", "subscriptions")
            ),
        ));
    }
    let when = match age {
        Some(age) => format!("{}s ago, at {}", age.as_secs(), counts.at),
        None => format!("at {}", counts.at),
    };
    lines.push(("counted".to_string(), when));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(versions: Vec<Version>) -> Counts {
        Counts {
            at: "2026-11-16T09:13:04Z".into(),
            workers: Workers {
                running: 8,
                busy: 3,
            },
            requests_waiting: 0,
            connections: Connections {
                open: 3412,
                maximum: 10000,
                web_sockets: 3398,
                event_streams: 14,
            },
            groups: Groups {
                count: 212,
                members: 3398,
                fell_behind: 9,
            },
            timers: 14,
            subscriptions: 1,
            versions,
        }
    }

    /// The lines as the decision lays them out, event streams counted
    /// apart from WebSockets (decisions: *WebSockets and pub/sub*, 30 and
    /// 36).
    #[test]
    fn the_lines_follow_the_decided_layout() {
        let serving = Version {
            version: 1,
            serving: true,
            web_sockets: 3398,
            event_streams: 14,
            timers: 14,
            subscriptions: 1,
        };
        let shown: Vec<String> = lines(&counts(vec![serving]), Some(Duration::from_secs(2)))
            .into_iter()
            .map(|(label, text)| format!("{label:<14} {text}"))
            .collect();
        assert_eq!(
            shown,
            [
                "workers        8 (3 busy), 0 requests waiting",
                "connections    3412 open of 10000 (3398 WebSocket, 14 event streams)",
                "groups         212 (3398 members), 9 connections closed since start because their buffer was full",
                "timers         14 waiting",
                "subscriptions  1",
                "counted        2s ago, at 2026-11-16T09:13:04Z",
            ]
        );
    }

    /// A version a reload replaced has a line of its own while it's let
    /// go of, saying what it still holds; the serving one doesn't.
    #[test]
    fn a_version_being_let_go_of_says_what_it_holds() {
        let versions = vec![
            Version {
                version: 1,
                serving: false,
                web_sockets: 2,
                event_streams: 1,
                timers: 1,
                subscriptions: 0,
            },
            Version {
                version: 2,
                serving: true,
                web_sockets: 3396,
                event_streams: 13,
                timers: 13,
                subscriptions: 1,
            },
        ];
        let shown = lines(&counts(versions), None);
        assert_eq!(
            shown[5],
            (
                "version 1".to_string(),
                "being released, with 2 WebSockets, 1 event stream, 1 timer, and 0 subscriptions"
                    .to_string()
            )
        );
        assert_eq!(
            shown[6],
            ("counted".to_string(), "at 2026-11-16T09:13:04Z".to_string())
        );
    }
}
