//! Rotating a background server's log on a schedule (decisions: *Daemon
//! mode and server control*, log rotation).
//!
//! With `rotateLog` in the profile, a server started with `-d` starts a
//! new `logFile` at every boundary of the interval, counted in UTC: the
//! old file is renamed for the period it holds (`app.log.2026-11-16`, or
//! `app.log.2026-11-16T09` for an interval in hours), the log goes on in
//! a new file at `logFile` (as SIGUSR1 opens it), and the renamed file is
//! compressed to `….gz` on a thread of its own. Then the compressed logs
//! beyond `keepLogs` are deleted, oldest first. Only names this writes are
//! counted or deleted: anything else beside the log is left alone.
//!
//! A server that stopped before a renamed file was compressed leaves it
//! as it was; the next one to start compresses it. A log left by an
//! earlier run that holds entries from before the current period is
//! rotated as the server starts, so each file holds its own period.

use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

use skate_config::{LogInterval, LogRotation};
use skate_log::{Level, Log};

/// Where the rotation reads the time: the system's, or for tests, a file.
pub trait Clock: Send + 'static {
    /// Seconds since 1 January 1970, UTC.
    fn now(&self) -> i64;
    /// The longest to wait before reading the time again: a sleep is
    /// measured on another clock than the wall's, which may be set or
    /// jump while the machine sleeps.
    fn patience(&self) -> Duration;
}

/// The system's clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        seconds(SystemTime::now())
    }

    fn patience(&self) -> Duration {
        Duration::from_secs(60)
    }
}

/// Names a file holding the time as RFC 3339 (`2026-11-16T09:30:00Z`),
/// which the rotation reads instead of the system's clock. For tests
/// only, which can't wait an hour for a boundary.
const TEST_CLOCK: &str = "SKATE_SERVE_TEST_CLOCK";

/// A clock read from a file, for tests: see [`TEST_CLOCK`]. A file that
/// can't be read leaves the time as it was.
struct FileClock {
    path: PathBuf,
    last: AtomicI64,
}

impl Clock for FileClock {
    fn now(&self) -> i64 {
        let read = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| text.trim().parse::<jiff::Timestamp>().ok());
        if let Some(time) = read {
            self.last.store(time.as_second(), Ordering::SeqCst);
        }
        self.last.load(Ordering::SeqCst)
    }

    fn patience(&self) -> Duration {
        Duration::from_millis(20)
    }
}

/// The clock the rotation runs on: the system's, unless a test names a
/// file.
pub fn clock() -> Box<dyn Clock> {
    match std::env::var_os(TEST_CLOCK) {
        Some(path) => Box::new(FileClock {
            path: PathBuf::from(path),
            last: AtomicI64::new(SystemClock.now()),
        }),
        None => Box::new(SystemClock),
    }
}

fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

/// The start of the period holding `time`: the boundary at or before it,
/// a whole number of intervals since 1 January 1970, UTC. An interval in
/// hours divides a day, so its boundaries fall at the same times every
/// day, counted from midnight.
pub fn period_start(time: i64, every: LogInterval) -> i64 {
    let length = every.seconds();
    time.div_euclid(length) * length
}

/// The date a rotated file is named for, the start of the period it
/// holds, in UTC: `2026-11-16`, with the hour when `hourly` (for an
/// interval in hours), `2026-11-16T09`.
pub fn stamp(start: i64, hourly: bool) -> String {
    let time = jiff::Timestamp::from_second(start).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let format = if hourly { "%Y-%m-%dT%H" } else { "%Y-%m-%d" };
    time.strftime(format).to_string()
}

/// `log` with `.suffix` added to its name: `app.log.2026-11-16`.
fn beside(log: &Path, suffix: &str) -> PathBuf {
    let mut name = log.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// The name to rename `log` to for the period stamped `stamp`:
/// `app.log.2026-11-16`, or, if that or its compressed file is there
/// already (the interval was changed by a reload), the first of
/// `app.log.2026-11-16.1`, `.2` and on that isn't.
pub fn rotated_name(log: &Path, stamp: &str) -> PathBuf {
    let taken = |path: &Path| path.exists() || compressed_name(path).exists();
    let plain = beside(log, stamp);
    if !taken(&plain) {
        return plain;
    }
    (1..)
        .map(|n| beside(log, &format!("{stamp}.{n}")))
        .find(|path| !taken(path))
        .expect("a free name")
}

/// Where `rotated` is compressed to: `app.log.2026-11-16.gz`.
fn compressed_name(rotated: &Path) -> PathBuf {
    beside(rotated, "gz")
}

/// A file this rotation wrote beside the log, read from its name. They
/// sort oldest first: by when their period began (a date alone is its
/// midnight), then by the number added to a name that was taken.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rotated {
    /// The stamp with the hour always written, `2026-11-16T00`.
    began: String,
    pub number: u32,
    pub stamp: String,
    pub compressed: bool,
}

/// Whether `name` is one the rotation of `log_name` writes: `log_name`,
/// a dot, a stamp (`2026-11-16` or `2026-11-16T09`), optionally a dot
/// and a number, and optionally `.gz`. Nothing else is counted or
/// deleted.
pub fn rotated(log_name: &str, name: &str) -> Option<Rotated> {
    let rest = name.strip_prefix(log_name)?.strip_prefix('.')?;
    let (rest, compressed) = match rest.strip_suffix(".gz") {
        Some(rest) => (rest, true),
        None => (rest, false),
    };
    let (stamp, number) = match rest.split_once('.') {
        Some((stamp, number)) => {
            let digits = !number.is_empty()
                && !number.starts_with('0')
                && number.bytes().all(|b| b.is_ascii_digit());
            (stamp, digits.then(|| number.parse().ok()).flatten()?)
        }
        None => (rest, 0),
    };
    let shape = match stamp.len() {
        10 => "dddd-dd-dd",
        13 => "dddd-dd-ddTdd",
        _ => return None,
    };
    let fits = stamp.bytes().zip(shape.bytes()).all(|(b, s)| match s {
        b'd' => b.is_ascii_digit(),
        s => b == s,
    });
    fits.then(|| Rotated {
        began: if stamp.len() == 10 {
            format!("{stamp}T00")
        } else {
            stamp.to_string()
        },
        number,
        stamp: stamp.to_string(),
        compressed,
    })
}

/// The files beside `log` that its rotation wrote, each with its name
/// read, in order from oldest to newest.
fn listed(log: &Path) -> std::io::Result<Vec<(Rotated, PathBuf)>> {
    let folder = match log.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let Some(log_name) = log.file_name().and_then(|name| name.to_str()) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(read) = name.to_str().and_then(|name| rotated(log_name, name))
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            found.push((read, entry.path()));
        }
    }
    found.sort();
    Ok(found)
}

/// Compresses `rotated` to `rotated.gz` and removes it. Written to a
/// temporary name first and renamed, so a `.gz` is never half-written:
/// a server stopped half-way leaves `rotated` for the next to compress.
pub fn compress(rotated: &Path) -> std::io::Result<PathBuf> {
    let target = compressed_name(rotated);
    let partial = beside(&target, "partial");
    let mut input = std::fs::File::open(rotated)?;
    // Readable as the log was, by its owner and group only: made
    // readable by no one else, then given the log's permissions.
    let output = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&partial)?;
    let permissions = input.metadata()?.permissions();
    output.set_permissions(permissions)?;
    let mut encoder = flate2::write::GzEncoder::new(output, flate2::Compression::default());
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        encoder.write_all(&buffer[..read])?;
    }
    encoder.finish()?.sync_all()?;
    std::fs::rename(&partial, &target)?;
    std::fs::remove_file(rotated)?;
    Ok(target)
}

/// Deletes the compressed logs beside `log` beyond the newest `keep`,
/// returning the ones it deleted.
pub fn trim(log: &Path, keep: usize) -> std::io::Result<Vec<PathBuf>> {
    let compressed: Vec<PathBuf> = listed(log)?
        .into_iter()
        .filter(|(read, _)| read.compressed)
        .map(|(_, path)| path)
        .collect();
    let excess = compressed.len().saturating_sub(keep);
    let mut deleted = Vec::new();
    for path in compressed.into_iter().take(excess) {
        match std::fs::remove_file(&path) {
            Ok(()) => deleted.push(path),
            // Another trim got there first.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(deleted)
}

/// The rotated files beside `log` that were never compressed: left by a
/// server that stopped before it had, or renamed as this one started.
pub fn leftovers(log: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(listed(log)?
        .into_iter()
        .filter(|(read, _)| !read.compressed)
        .map(|(_, path)| path)
        .collect())
}

/// The start of the period a log last written at `modified` holds, if
/// that's an earlier period than `now`'s: the log an earlier run left,
/// to rotate before this one adds to it.
pub fn stale_period(modified: i64, now: i64, every: LogInterval) -> Option<i64> {
    let start = period_start(modified, every);
    (start < period_start(now, every)).then_some(start)
}

/// As the server starts, before it opens `log`: renames a log an earlier
/// run left with entries from an earlier period than now's, for the
/// rotation to compress once it starts. Returns the new name.
pub fn rotate_stale(log: &Path, every: LogInterval, now: i64) -> std::io::Result<Option<PathBuf>> {
    let metadata = match std::fs::metadata(log) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if metadata.len() == 0 {
        return Ok(None);
    }
    let Some(start) = stale_period(seconds(metadata.modified()?), now, every) else {
        return Ok(None);
    };
    let target = rotated_name(log, &stamp(start, every.hourly()));
    std::fs::rename(log, &target)?;
    Ok(Some(target))
}

/// Starts the log again at its path once it's been renamed:
/// [`daemon::reopen_log`](skate_daemon::reopen_log) in the server.
pub type Reopen = fn(&Path) -> std::io::Result<()>;

/// The rotation's thread, told of each reload's settings.
pub struct Rotator {
    settings: Sender<Option<LogRotation>>,
}

impl Rotator {
    /// Starts rotating `log_file` as `rotation` says, on a thread of its
    /// own: it compresses what an earlier run left first. With `None` it
    /// waits for a reload to turn rotation on.
    pub fn start(
        log_file: PathBuf,
        rotation: Option<LogRotation>,
        log: Arc<Log>,
        clock: Box<dyn Clock>,
        reopen: Reopen,
    ) -> std::io::Result<Rotator> {
        let (settings, updates) = std::sync::mpsc::channel();
        let state = State {
            log_file,
            log,
            clock,
            reopen,
        };
        std::thread::Builder::new()
            .name("skate-rotate".into())
            .spawn(move || state.run(rotation, &updates))?;
        Ok(Rotator { settings })
    }

    /// A reload's `rotateLog` and `keepLogs`, from the next boundary.
    pub fn set(&self, rotation: Option<LogRotation>) {
        let _ = self.settings.send(rotation);
    }
}

struct State {
    log_file: PathBuf,
    log: Arc<Log>,
    clock: Box<dyn Clock>,
    reopen: Reopen,
}

/// The file the log goes to now: the start of the period it began in,
/// and whether its name has the hour, for its name; and the boundary
/// it's rotated at.
struct Current {
    opened: i64,
    hourly: bool,
    next: i64,
}

impl Current {
    /// A file begun at `now`.
    fn new(now: i64, every: LogInterval) -> Current {
        let opened = period_start(now, every);
        Current {
            opened,
            hourly: every.hourly(),
            next: opened + every.seconds(),
        }
    }

    /// The same file when a reload changes the interval at `now`: still
    /// named for when it began, with the hour if either interval names
    /// one, so it sorts among the files before and after it; rotated at
    /// the new interval's next boundary.
    fn changed(self, now: i64, every: LogInterval) -> Current {
        Current {
            opened: self.opened,
            hourly: self.hourly || every.hourly(),
            next: period_start(now, every) + every.seconds(),
        }
    }
}

impl State {
    fn run(self, mut rotation: Option<LogRotation>, updates: &Receiver<Option<LogRotation>>) {
        let now = self.clock.now();
        let mut current = rotation.map(|rotation| {
            self.tidy(rotation.keep);
            Current::new(now, rotation.every)
        });
        loop {
            let wait = match (rotation, &current) {
                (Some(rotation), Some(file)) => {
                    let now = self.clock.now();
                    if now >= file.next {
                        self.rotate(rotation, &stamp(file.opened, file.hourly));
                        current = Some(Current::new(now, rotation.every));
                        continue;
                    }
                    let left = Duration::from_secs(u64::try_from(file.next - now).unwrap_or(0));
                    left.min(self.clock.patience())
                }
                // Nothing to do until a reload turns rotation on.
                _ => Duration::from_secs(3600),
            };
            match updates.recv_timeout(wait) {
                Ok(changed) if changed != rotation => {
                    let now = self.clock.now();
                    current = match (changed, current) {
                        (Some(changed), Some(file)) => Some(file.changed(now, changed.every)),
                        (Some(changed), None) => {
                            self.tidy(changed.keep);
                            Some(Current::new(now, changed.every))
                        }
                        (None, _) => None,
                    };
                    rotation = changed;
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// At a boundary: renames the log for the period it holds, stamped
    /// `stamp`, starts a new one, and compresses the old on a thread of
    /// its own.
    fn rotate(&self, rotation: LogRotation, stamp: &str) {
        let log_file = &self.log_file;
        let target = rotated_name(log_file, stamp);
        if let Err(error) = std::fs::rename(log_file, &target) {
            self.log.line(
                Level::Error,
                &format!(
                    "couldn't rotate the log file {}: renaming it to {} failed: {error}. The log goes on in the same file until the next boundary",
                    log_file.display(),
                    target.display()
                ),
            );
            return;
        }
        if let Err(error) = (self.reopen)(log_file) {
            // Still writing to the renamed file, so it isn't compressed:
            // the next server to start compresses it.
            self.log.line(
                Level::Error,
                &format!(
                    "renamed the log file to {}, and couldn't start a new one at {}: {error}. The log goes on in {}",
                    target.display(),
                    log_file.display(),
                    target.display()
                ),
            );
            return;
        }
        self.log.line(
            Level::Info,
            &format!(
                "rotated the log file (rotateLog = '{}'): the entries before this one are in {}, compressed next to {}",
                rotation.every,
                target.display(),
                compressed_name(&target).display()
            ),
        );
        let log = Arc::clone(&self.log);
        let log_file = log_file.clone();
        let shown = target.display().to_string();
        let spawned = std::thread::Builder::new()
            .name("skate-compress".into())
            .spawn(move || {
                if compressed(&log, &target) {
                    trimmed(&log, &log_file, rotation.keep);
                }
            });
        if let Err(error) = spawned {
            self.log.line(
                Level::Error,
                &format!(
                    "couldn't compress {shown}: no thread to do it on: {error}. The next server to start compresses it"
                ),
            );
        }
    }

    /// As rotation starts: compresses the rotated files left
    /// uncompressed, then deletes those beyond `keep`.
    fn tidy(&self, keep: usize) {
        match leftovers(&self.log_file) {
            Ok(found) => {
                for path in found {
                    if compressed(&self.log, &path) {
                        self.log.line(
                            Level::Info,
                            &format!(
                                "compressed {}, a rotated log that wasn't yet",
                                path.display()
                            ),
                        );
                    }
                }
            }
            Err(error) => self.log.line(
                Level::Error,
                &format!(
                    "couldn't look for rotated logs beside {}: {error}",
                    self.log_file.display()
                ),
            ),
        }
        trimmed(&self.log, &self.log_file, keep);
    }
}

/// [`compress`], saying in the log if it failed.
fn compressed(log: &Log, path: &Path) -> bool {
    match compress(path) {
        Ok(_) => true,
        Err(error) => {
            log.line(
                Level::Error,
                &format!(
                    "couldn't compress the rotated log {}: {error}. It's left as it is, and the next server to start tries again",
                    path.display()
                ),
            );
            false
        }
    }
}

/// [`trim`], saying in the log what it deleted, or why it couldn't.
fn trimmed(log: &Log, log_file: &Path, keep: usize) {
    match trim(log_file, keep) {
        Ok(deleted) => {
            for path in deleted {
                log.line(
                    Level::Info,
                    &format!(
                        "deleted {}, older than the {keep} rotated logs keepLogs keeps",
                        path.display()
                    ),
                );
            }
        }
        Err(error) => log.line(
            Level::Error,
            &format!(
                "couldn't delete rotated logs beyond the {keep} keepLogs keeps, beside {}: {error}",
                log_file.display()
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds since 1970 of an RFC 3339 time.
    fn at(text: &str) -> i64 {
        text.parse::<jiff::Timestamp>().unwrap().as_second()
    }

    /// `seconds` as RFC 3339, for reading a failure.
    fn shown(seconds: i64) -> String {
        jiff::Timestamp::from_second(seconds).unwrap().to_string()
    }

    /// Each interval's period around 09:30 UTC on a Monday, 16 November
    /// 2026: hours from midnight, days from 1 January 1970 (a Thursday,
    /// so seven days start on Thursdays). (decisions: *Daemon mode and
    /// server control*, log rotation; `tools/log#rotating`.)
    #[test]
    fn boundaries_are_counted_in_utc_for_each_interval() {
        let now = at("2026-11-16T09:30:00Z");
        for (every, start, next) in [
            (
                LogInterval::Hours(1),
                "2026-11-16T09:00:00Z",
                "2026-11-16T10:00:00Z",
            ),
            (
                LogInterval::Hours(2),
                "2026-11-16T08:00:00Z",
                "2026-11-16T10:00:00Z",
            ),
            (
                LogInterval::Hours(3),
                "2026-11-16T09:00:00Z",
                "2026-11-16T12:00:00Z",
            ),
            (
                LogInterval::Hours(4),
                "2026-11-16T08:00:00Z",
                "2026-11-16T12:00:00Z",
            ),
            (
                LogInterval::Hours(6),
                "2026-11-16T06:00:00Z",
                "2026-11-16T12:00:00Z",
            ),
            (
                LogInterval::Hours(8),
                "2026-11-16T08:00:00Z",
                "2026-11-16T16:00:00Z",
            ),
            (
                LogInterval::Hours(12),
                "2026-11-16T00:00:00Z",
                "2026-11-16T12:00:00Z",
            ),
            (
                LogInterval::Days(1),
                "2026-11-16T00:00:00Z",
                "2026-11-17T00:00:00Z",
            ),
            (
                LogInterval::Days(2),
                "2026-11-15T00:00:00Z",
                "2026-11-17T00:00:00Z",
            ),
            (
                LogInterval::Days(7),
                "2026-11-12T00:00:00Z",
                "2026-11-19T00:00:00Z",
            ),
        ] {
            let current = Current::new(now, every);
            assert_eq!(
                (shown(current.opened), shown(current.next)),
                (start.to_string(), next.to_string()),
                "{every}"
            );
        }
        // A boundary begins the period after it; a second before, the
        // period before.
        let hour = LogInterval::Hours(1);
        assert_eq!(
            period_start(at("2026-11-16T10:00:00Z"), hour),
            at("2026-11-16T10:00:00Z")
        );
        assert_eq!(
            period_start(at("2026-11-16T09:59:59Z"), hour),
            at("2026-11-16T09:00:00Z")
        );
        // Before 1970 too.
        assert_eq!(
            period_start(at("1969-12-31T23:30:00Z"), hour),
            at("1969-12-31T23:00:00Z")
        );
    }

    /// A rotated file is named for the start of the period it holds: the
    /// date, with the hour for an interval in hours.
    #[test]
    fn a_rotated_file_is_named_for_its_period() {
        let start = at("2026-11-16T09:00:00Z");
        assert_eq!(stamp(start, true), "2026-11-16T09");
        assert_eq!(stamp(at("2026-11-16T00:00:00Z"), false), "2026-11-16");
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("app.log");
        assert_eq!(
            rotated_name(&log, "2026-11-16T09"),
            folder.path().join("app.log.2026-11-16T09")
        );
        // A name taken, plain or compressed, gets a number.
        std::fs::write(folder.path().join("app.log.2026-11-16T09.gz"), "").unwrap();
        assert_eq!(
            rotated_name(&log, "2026-11-16T09"),
            folder.path().join("app.log.2026-11-16T09.1")
        );
        std::fs::write(folder.path().join("app.log.2026-11-16T09.1"), "").unwrap();
        assert_eq!(
            rotated_name(&log, "2026-11-16T09"),
            folder.path().join("app.log.2026-11-16T09.2")
        );
        // A reload changing the interval keeps the file's start, with the
        // hour if either interval has one.
        let daily = Current::new(at("2026-11-16T09:30:00Z"), LogInterval::Days(1));
        let hourly = daily.changed(at("2026-11-16T10:30:00Z"), LogInterval::Hours(1));
        assert_eq!(stamp(hourly.opened, hourly.hourly), "2026-11-16T00");
        assert_eq!(shown(hourly.next), "2026-11-16T11:00:00Z");
        let hourly = Current::new(at("2026-11-16T09:30:00Z"), LogInterval::Hours(1));
        let daily = hourly.changed(at("2026-11-16T10:30:00Z"), LogInterval::Days(1));
        assert_eq!(stamp(daily.opened, daily.hourly), "2026-11-16T09");
        assert_eq!(shown(daily.next), "2026-11-17T00:00:00Z");
    }

    /// Only the names rotation writes are read as rotated files.
    #[test]
    fn only_the_names_rotation_writes_are_its_own() {
        let read = |name| rotated("app.log", name).map(|r| (r.stamp, r.number, r.compressed));
        assert_eq!(
            read("app.log.2026-11-16"),
            Some(("2026-11-16".into(), 0, false))
        );
        assert_eq!(
            read("app.log.2026-11-16.gz"),
            Some(("2026-11-16".into(), 0, true))
        );
        assert_eq!(
            read("app.log.2026-11-16T09.gz"),
            Some(("2026-11-16T09".into(), 0, true))
        );
        assert_eq!(
            read("app.log.2026-11-16T09.2.gz"),
            Some(("2026-11-16T09".into(), 2, true))
        );
        for name in [
            "app.log",
            "app.log.gz",
            "app.log.1",
            "app.log.1.gz",
            "app.log.old.gz",
            "app.log.2026-11-1.gz",
            "app.log.2026-11-16T9.gz",
            "app.log.2026-11-16T09.0.gz",
            "app.log.2026-11-16T09.01.gz",
            "app.log.2026-11-16.gz.partial",
            "app.log.2026-11-16.txt",
            "app.log.2026_11_16.gz",
            "app.logs.2026-11-16.gz",
            "other.log.2026-11-16.gz",
            "app.log.2026-11-16.gz.gz",
        ] {
            assert_eq!(read(name), None, "{name}");
        }
    }

    fn gzip(text: &str) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    fn gunzip(path: &Path) -> String {
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    /// The names in `folder`, sorted.
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Trimming keeps the newest compressed logs, by the start of their
    /// period (a date alone starts at midnight, before that day's hours),
    /// and deletes nothing else: not an uncompressed one, and not a name
    /// rotation doesn't write.
    #[test]
    fn trimming_deletes_only_the_oldest_of_its_own_files() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("app.log");
        for name in [
            "app.log",
            "app.log.2026-11-13.gz",
            "app.log.2026-11-14",
            "app.log.2026-11-15.gz",
            "app.log.2026-11-16.gz",
            "app.log.2026-11-16T09.gz",
            "app.log.2026-11-16T09.1.gz",
            "app.log.2026-11-16T10.gz",
            "app.log.old.gz",
            "app.log.2026-11-1.gz",
            "other.log.2026-11-01.gz",
        ] {
            std::fs::write(folder.path().join(name), name).unwrap();
        }
        std::fs::create_dir(folder.path().join("app.log.2026-11-12.gz")).unwrap();
        let deleted = trim(&log, 3).unwrap();
        assert_eq!(
            deleted,
            [
                folder.path().join("app.log.2026-11-13.gz"),
                folder.path().join("app.log.2026-11-15.gz"),
                folder.path().join("app.log.2026-11-16.gz"),
            ]
        );
        assert_eq!(
            names(folder.path()),
            [
                "app.log",
                "app.log.2026-11-1.gz",
                "app.log.2026-11-12.gz",
                "app.log.2026-11-14",
                "app.log.2026-11-16T09.1.gz",
                "app.log.2026-11-16T09.gz",
                "app.log.2026-11-16T10.gz",
                "app.log.old.gz",
                "other.log.2026-11-01.gz",
            ]
        );
        assert_eq!(trim(&log, 3).unwrap(), Vec::<PathBuf>::new());
    }

    /// A log written in an earlier period is rotated as the server
    /// starts; one written in this period, or empty, isn't.
    #[test]
    fn a_log_from_an_earlier_period_is_rotated_at_start() {
        let day = LogInterval::Days(1);
        let now = at("2026-11-16T00:00:01Z");
        assert_eq!(
            stale_period(at("2026-11-15T23:59:59Z"), now, day),
            Some(at("2026-11-15T00:00:00Z"))
        );
        assert_eq!(stale_period(at("2026-11-16T00:00:00Z"), now, day), None);
        assert_eq!(
            stale_period(
                at("2026-11-16T08:59:59Z"),
                at("2026-11-16T09:00:00Z"),
                LogInterval::Hours(1)
            ),
            Some(at("2026-11-16T08:00:00Z"))
        );

        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("app.log");
        assert_eq!(rotate_stale(&log, day, now).unwrap(), None);
        std::fs::write(&log, "").unwrap();
        assert_eq!(
            rotate_stale(&log, day, at("2100-01-01T00:00:00Z")).unwrap(),
            None
        );
        std::fs::write(&log, "yesterday\n").unwrap();
        let written = seconds(std::fs::metadata(&log).unwrap().modified().unwrap());
        assert_eq!(rotate_stale(&log, day, written).unwrap(), None);
        let rotated = rotate_stale(&log, day, written + 86_400).unwrap().unwrap();
        assert_eq!(
            rotated,
            folder.path().join(format!(
                "app.log.{}",
                stamp(period_start(written, day), false)
            ))
        );
        assert_eq!(std::fs::read_to_string(rotated).unwrap(), "yesterday\n");
        assert!(!log.exists());
    }

    /// A rotated file left uncompressed is compressed, and one whose
    /// compression was cut short is compressed again over what it left.
    #[test]
    fn a_leftover_is_compressed_whole() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("app.log");
        std::fs::write(&log, "now\n").unwrap();
        let left = folder.path().join("app.log.2026-11-15");
        std::fs::write(&left, "the fifteenth\n").unwrap();
        let cut = folder.path().join("app.log.2026-11-14T23");
        std::fs::write(&cut, "the fourteenth\n").unwrap();
        std::fs::write(
            folder.path().join("app.log.2026-11-14T23.gz.partial"),
            &gzip("the fou")[..10],
        )
        .unwrap();
        assert_eq!(leftovers(&log).unwrap(), [cut.clone(), left.clone()]);
        for path in leftovers(&log).unwrap() {
            compress(&path).unwrap();
        }
        assert_eq!(
            names(folder.path()),
            [
                "app.log",
                "app.log.2026-11-14T23.gz",
                "app.log.2026-11-15.gz"
            ]
        );
        assert_eq!(
            gunzip(&folder.path().join("app.log.2026-11-15.gz")),
            "the fifteenth\n"
        );
        assert_eq!(
            gunzip(&folder.path().join("app.log.2026-11-14T23.gz")),
            "the fourteenth\n"
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "now\n");
    }

    /// A clock a test sets.
    struct Manual(Arc<AtomicI64>);

    impl Clock for Manual {
        fn now(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }

        fn patience(&self) -> Duration {
            Duration::from_millis(5)
        }
    }

    /// Waits up to five seconds for `done`.
    fn eventually(what: &str, done: impl Fn() -> bool) {
        let started = std::time::Instant::now();
        while !done() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "timed out waiting: {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The rotation's thread on a clock the test moves: what an earlier
    /// run left is compressed first; at each boundary the log is renamed
    /// for its period, a new one started with the rotation's line first,
    /// the old compressed with the log's permissions, and the oldest
    /// beyond `keepLogs` deleted, leaving a name it doesn't write alone; a
    /// reload's new interval or `keepLogs` takes over at its next
    /// boundary. The server runs this same thread on the system's clock.
    #[test]
    fn the_rotation_renames_compresses_and_trims_at_each_boundary() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let log_file = folder.path().join("app.log");
        std::fs::write(&log_file, "nine\n").unwrap();
        // As `daemon::open_log` makes it: readable by its owner and group.
        std::fs::set_permissions(&log_file, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::fs::write(folder.path().join("app.log.2026-11-15"), "the fifteenth\n").unwrap();
        std::fs::write(folder.path().join("app.log.old.gz"), "not the rotation's\n").unwrap();
        let time = Arc::new(AtomicI64::new(at("2026-11-16T09:30:00Z")));
        // What the rotation says goes to the file at the log's path, as
        // in the server, where the log is the log file itself; and it's
        // kept here too, in order.
        let said = Arc::new(std::sync::Mutex::new(Vec::new()));
        struct Shared {
            log_file: PathBuf,
            said: Arc<std::sync::Mutex<Vec<u8>>>,
        }
        impl Write for Shared {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.said.lock().unwrap().extend_from_slice(bytes);
                std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&self.log_file)?
                    .write_all(bytes)?;
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Arc::new(Log::to(
            Box::new(Shared {
                log_file: log_file.clone(),
                said: Arc::clone(&said),
            }),
            Level::Info,
        ));
        let rotator = Rotator::start(
            log_file.clone(),
            Some(LogRotation {
                every: LogInterval::Hours(1),
                keep: 2,
            }),
            log,
            Box::new(Manual(Arc::clone(&time))),
            // As `daemon::reopen_log` does, without moving standard error.
            |path| {
                std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .mode(0o640)
                    .open(path)
                    .map(|_| ())
            },
        )
        .unwrap();
        let gz = |name: &str| folder.path().join(format!("app.log.{name}.gz"));
        let shown = |name: &str| folder.path().join(name).display().to_string();
        // The messages of the lines in `text`, after their time and level;
        // a line the test wrote is kept whole.
        let messages = |text: &str| -> Vec<String> {
            text.lines()
                .map(|line| line.get(46..).filter(|_| line.len() > 46).unwrap_or(line))
                .map(str::to_string)
                .collect()
        };
        let says = |message: &str| {
            messages(&String::from_utf8_lossy(&said.lock().unwrap()))
                .iter()
                .any(|line| line == message)
        };
        let compressed =
            |name: &str| format!("compressed {}, a rotated log that wasn't yet", shown(name));
        let rotated = |every: &str, name: &str| {
            format!(
                "rotated the log file (rotateLog = '{every}'): the entries before this one are in {}, compressed next to {}",
                shown(name),
                shown(&format!("{name}.gz"))
            )
        };
        let deleted = |name: &str, keep: usize| {
            format!(
                "deleted {}, older than the {keep} rotated logs keepLogs keeps",
                shown(name)
            )
        };
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        eventually("the leftover compressed", || {
            says(&compressed("app.log.2026-11-15"))
        });
        assert_eq!(gunzip(&gz("2026-11-15")), "the fifteenth\n");

        // A second before the boundary, nothing; at it, a rotation.
        time.store(at("2026-11-16T09:59:59Z"), Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(
            names(folder.path()),
            ["app.log", "app.log.2026-11-15.gz", "app.log.old.gz"]
        );
        time.store(at("2026-11-16T10:00:00Z"), Ordering::SeqCst);
        eventually("the first rotation", || gz("2026-11-16T09").exists());
        // The entries before the boundary, the rotation's own included,
        // are in the file for the hour; the new log starts with the line
        // saying where they went.
        assert_eq!(
            messages(&gunzip(&gz("2026-11-16T09"))),
            ["nine".to_string(), compressed("app.log.2026-11-15")]
        );
        assert_eq!(
            messages(&std::fs::read_to_string(&log_file).unwrap()),
            [rotated("1h", "app.log.2026-11-16T09")]
        );
        assert_eq!(mode(&gz("2026-11-16T09")), 0o640);

        std::fs::write(&log_file, "ten\n").unwrap();
        time.store(at("2026-11-16T11:00:00Z"), Ordering::SeqCst);
        eventually("the second rotation, trimmed", || {
            says(&deleted("app.log.2026-11-15.gz", 2))
        });
        assert_eq!(
            names(folder.path()),
            [
                "app.log",
                "app.log.2026-11-16T09.gz",
                "app.log.2026-11-16T10.gz",
                "app.log.old.gz",
            ]
        );
        assert_eq!(gunzip(&gz("2026-11-16T10")), "ten\n");

        // A reload to one a day: the file begun at 11:00 is rotated at
        // midnight, still named for its hour.
        std::fs::write(&log_file, "eleven on\n").unwrap();
        rotator.set(Some(LogRotation {
            every: LogInterval::Days(1),
            keep: 2,
        }));
        time.store(at("2026-11-16T12:00:00Z"), Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!gz("2026-11-16T11").exists());
        time.store(at("2026-11-17T00:00:00Z"), Ordering::SeqCst);
        eventually("the day's rotation, trimmed", || {
            says(&deleted("app.log.2026-11-16T09.gz", 2))
        });
        assert_eq!(
            names(folder.path()),
            [
                "app.log",
                "app.log.2026-11-16T10.gz",
                "app.log.2026-11-16T11.gz",
                "app.log.old.gz",
            ]
        );
        assert_eq!(gunzip(&gz("2026-11-16T11")), "eleven on\n");

        // A reload to keep one: from the next boundary, two are deleted.
        std::fs::write(&log_file, "the seventeenth\n").unwrap();
        rotator.set(Some(LogRotation {
            every: LogInterval::Days(1),
            keep: 1,
        }));
        // Read before the boundary, or it would count from after it.
        std::thread::sleep(Duration::from_millis(50));
        time.store(at("2026-11-18T00:00:00Z"), Ordering::SeqCst);
        eventually("named for the day, trimmed to one", || {
            says(&deleted("app.log.2026-11-16T11.gz", 1))
        });
        assert_eq!(
            names(folder.path()),
            ["app.log", "app.log.2026-11-17.gz", "app.log.old.gz"]
        );
        assert_eq!(gunzip(&gz("2026-11-17")), "the seventeenth\n");
        assert_eq!(
            std::fs::read_to_string(folder.path().join("app.log.old.gz")).unwrap(),
            "not the rotation's\n"
        );

        // Turned off by a reload: no more rotation.
        rotator.set(None);
        std::fs::write(&log_file, "kept\n").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        time.store(at("2026-11-20T00:00:00Z"), Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(std::fs::read_to_string(&log_file).unwrap(), "kept\n");

        assert_eq!(
            messages(&String::from_utf8(said.lock().unwrap().clone()).unwrap()),
            [
                compressed("app.log.2026-11-15"),
                rotated("1h", "app.log.2026-11-16T09"),
                rotated("1h", "app.log.2026-11-16T10"),
                deleted("app.log.2026-11-15.gz", 2),
                rotated("1d", "app.log.2026-11-16T11"),
                deleted("app.log.2026-11-16T09.gz", 2),
                rotated("1d", "app.log.2026-11-17"),
                deleted("app.log.2026-11-16T10.gz", 1),
                deleted("app.log.2026-11-16T11.gz", 1),
            ]
        );
    }
}
