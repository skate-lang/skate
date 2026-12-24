//! A process in the background, and the files it keeps: what `skate
//! serve -d` and `skate run -d` share.
//!
//! `skate serve -d` reads `skate.toml`, compiles, and binds in the process
//! that was started, then forks. The child leaves the terminal's session,
//! changes to the working directory, writes its output to `logFile`,
//! computes the top-level constants, and starts serving. It says through
//! a pipe that it's serving, or why it couldn't start. The parent waits
//! for that answer and exits with success or failure to match, so `skate
//! serve -d && curl …` works, and a server that can't start is reported
//! in the terminal it was started in. `skate run -d` does the same for a
//! script, which is ready once `main` is about to be called.
//!
//! The pid file is held with an exclusive `flock` for as long as the
//! server runs, in the foreground too, so a second server with the same
//! file refuses to start, and a file nobody holds was left by a server
//! that's gone. `skate serve stop` and `status` read it without taking
//! the lock for more than an instant.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rustix::fs::{FlockOperation, flock};

/// The pid file, locked: removed when it's dropped, unless it was
/// [`disown`](PidLock::disown)ed.
pub struct PidLock {
    file: File,
    path: PathBuf,
    /// The process id a file nobody held named: one left by a server
    /// that stopped without removing it, now replaced.
    pub stale: Option<u32>,
    /// Whether dropping it removes the file.
    owned: bool,
}

/// Why the pid file couldn't be locked.
pub enum LockError {
    /// Another server holds it: its process id, once it has written it.
    Held(Option<u32>),
    Io(std::io::Error),
}

/// How long [`PidLock::lock`] keeps trying while the file is held: long
/// enough for `skate serve status`, which holds it for an instant, to
/// let go.
const PATIENCE: Duration = Duration::from_millis(200);

impl PidLock {
    /// Locks the pid file at `path`, making it if it isn't there, and
    /// empties it. A file nobody holds is stale, and is taken over.
    pub fn lock(path: &Path) -> Result<PidLock, LockError> {
        let started = std::time::Instant::now();
        loop {
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o644)
                .open(path)
                .map_err(LockError::Io)?;
            match flock(&file, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => {
                    // The file is locked. But the server that held it may have
                    // removed it between the open and the lock, and then this
                    // lock is on a file no one else will find.
                    if !same_file(&file, path) {
                        if started.elapsed() < PATIENCE {
                            continue;
                        }
                        return Err(LockError::Io(std::io::Error::other(
                            "it keeps being removed as soon as it's made",
                        )));
                    }
                    let stale = read_pid(&mut file);
                    file.set_len(0).map_err(LockError::Io)?;
                    return Ok(PidLock {
                        file,
                        path: path.to_path_buf(),
                        stale,
                        owned: true,
                    });
                }
                Err(rustix::io::Errno::WOULDBLOCK) if started.elapsed() < PATIENCE => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(rustix::io::Errno::WOULDBLOCK) => {
                    return Err(LockError::Held(read_pid(&mut file)));
                }
                Err(error) => return Err(LockError::Io(error.into())),
            }
        }
    }

    /// Writes this process's id into the file, and beside it the
    /// settings it can't change while it runs (see [`Record`]), first,
    /// so a reader that finds the id finds them.
    pub fn write_pid(&mut self, fixed: &[(String, String)]) -> std::io::Result<()> {
        let pid = std::process::id();
        let record = Record {
            about: format!(
                "The settings that process {pid} read as it started, and that a reload can't change. `skate serve` writes this file for `skate serve reload`, and removes it when the server stops."
            ),
            pid,
            settings: fixed.to_vec(),
        };
        // Not a reason to stop: without it, `skate serve reload` says it
        // couldn't check, and the server checks for itself.
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .open(record_path(&self.path))
            .and_then(|mut file| {
                file.write_all(
                    serde_json::to_string_pretty(&record)
                        .expect("a record encodes")
                        .as_bytes(),
                )
            });
        self.file.set_len(0)?;
        self.file.rewind()?;
        writeln!(self.file, "{pid}")?;
        self.file.flush()
    }

    /// Writes this process's id into the file, with nothing beside it: a
    /// script in the background, which has no reload to check for.
    pub fn write_pid_alone(&mut self) -> std::io::Result<()> {
        self.file.set_len(0)?;
        self.file.rewind()?;
        writeln!(self.file, "{}", std::process::id())?;
        self.file.flush()
    }

    /// Closes the file without removing it. The process that forked the
    /// server calls this: it shares the lock with the server, which
    /// keeps it.
    pub fn disown(mut self) {
        self.owned = false;
    }
}

impl Drop for PidLock {
    /// Removes the file and its record, if it's still this one, before
    /// the lock goes with it.
    fn drop(&mut self) {
        if self.owned && same_file(&self.file, &self.path) {
            let _ = std::fs::remove_file(record_path(&self.path));
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// What a server records beside its pid file, as `<pidFile>.settings`:
/// the settings it read as it started that a reload can't change
/// (`reload::fixed`), for `skate serve reload` to compare a changed
/// `skate.toml` with before it sends anything. The pid file itself
/// holds only the id, which scripts read with `cat`.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Record {
    about: String,
    pub pid: u32,
    /// Each setting's name and value, as `reload::fixed` gives them.
    pub settings: Vec<(String, String)>,
}

/// Where the [`Record`] of the server holding `pid_file` is.
pub fn record_path(pid_file: &Path) -> PathBuf {
    let mut path = pid_file.as_os_str().to_owned();
    path.push(".settings");
    PathBuf::from(path)
}

/// The record beside `pid_file`, if there's one that can be read.
pub fn read_record(pid_file: &Path) -> Option<Record> {
    let text = std::fs::read_to_string(record_path(pid_file)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Sends SIGHUP to `pid`, to reload: `Ok(false)` when there's no such
/// process.
pub fn hang_up(pid: u32) -> std::io::Result<bool> {
    send(pid, rustix::process::Signal::HUP)
}

/// Whether `path` names the file `file` has open.
fn same_file(file: &File, path: &Path) -> bool {
    match (file.metadata(), std::fs::metadata(path)) {
        (Ok(open), Ok(named)) => open.dev() == named.dev() && open.ino() == named.ino(),
        _ => false,
    }
}

/// The process id a pid file holds, if it holds one.
fn read_pid(file: &mut File) -> Option<u32> {
    let mut text = String::new();
    file.rewind().ok()?;
    file.read_to_string(&mut text).ok()?;
    text.trim().parse().ok().filter(|pid| *pid > 0)
}

/// What a pid file says about its server.
pub enum Probe {
    /// There's no pid file.
    Missing,
    /// A pid file nobody holds: left by a server that stopped without
    /// removing it, naming the process it was.
    Stale(Option<u32>),
    /// A server holds it. Its id is missing only while it starts; `since`
    /// is when it wrote the file.
    Running {
        pid: Option<u32>,
        since: Option<SystemTime>,
    },
}

/// Reads the pid file at `path`, holding its lock for no more than an
/// instant.
pub fn probe(path: &Path) -> std::io::Result<Probe> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Probe::Missing),
        Err(error) => return Err(error),
    };
    match flock(&file, FlockOperation::NonBlockingLockShared) {
        Ok(()) => {
            let pid = read_pid(&mut file);
            let _ = flock(&file, FlockOperation::Unlock);
            Ok(Probe::Stale(pid))
        }
        Err(rustix::io::Errno::WOULDBLOCK) => Ok(Probe::Running {
            pid: read_pid(&mut file),
            since: file.metadata().and_then(|m| m.modified()).ok(),
        }),
        Err(error) => Err(error.into()),
    }
}

/// Sends SIGTERM to `pid`: `Ok(false)` when there's no such process.
pub fn terminate(pid: u32) -> std::io::Result<bool> {
    send(pid, rustix::process::Signal::TERM)
}

fn send(pid: u32, signal: rustix::process::Signal) -> std::io::Result<bool> {
    let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return Ok(false);
    };
    match rustix::process::kill_process(pid, signal) {
        Ok(()) => Ok(true),
        Err(rustix::io::Errno::SRCH) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Opens the log file to add to, making it readable by its owner and
/// group only (as the umask allows): a log holds what requests asked for
/// and what went wrong, which isn't everyone's to read. Opening it never
/// makes it the process's controlling terminal.
pub fn open_log(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o640)
        .custom_flags(libc::O_NOCTTY)
        .open(path)
}

/// Opens the log file again and sends standard output and error to it:
/// SIGUSR1's job, after log rotation has moved the old file away.
pub fn reopen_log(path: &Path) -> std::io::Result<()> {
    let file = open_log(path)?;
    rustix::stdio::dup2_stdout(file.as_fd())?;
    rustix::stdio::dup2_stderr(file.as_fd())?;
    Ok(())
}

/// Which process [`fork`] returned in.
pub enum Side {
    /// The process that was started, waiting for the server to say it's
    /// serving.
    Parent(Waiting),
    /// The server, which says so once it is.
    Child(Starting),
}

/// Forks, for a process in the background: refused by `skate_fork`
/// unless this process has one thread.
pub fn fork() -> Result<Side, String> {
    let (parent, child) = UnixStream::pair().map_err(|error| {
        format!("couldn't make a pipe to the process in the background: {error}")
    })?;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    match skate_fork::fork() {
        Ok(skate_fork::Forked::Parent { child: server }) => {
            drop(child);
            Ok(Side::Parent(Waiting {
                pipe: parent,
                server,
            }))
        }
        Ok(skate_fork::Forked::Child) => {
            drop(parent);
            Ok(Side::Child(Starting(child)))
        }
        Err(error) => Err(format!(
            "couldn't fork: {error}. Until that's fixed, run it in the foreground, under a supervisor such as systemd"
        )),
    }
}

/// The server's side, after the fork: it leaves the terminal and says
/// how starting went.
pub struct Starting(UnixStream);

impl Starting {
    /// Leaves the terminal's session, changes to `directory`, reads
    /// nothing, and writes its standard output and error to `log`.
    pub fn detach(&self, log: File, directory: &Path) -> Result<(), String> {
        rustix::process::setsid()
            .map_err(|error| format!("couldn't leave the terminal's session: {error}"))?;
        std::env::set_current_dir(directory).map_err(|error| {
            format!(
                "couldn't change to the working directory {}: {error}",
                directory.display()
            )
        })?;
        let nothing =
            File::open("/dev/null").map_err(|error| format!("couldn't open /dev/null: {error}"))?;
        rustix::stdio::dup2_stdin(nothing.as_fd())
            .and_then(|()| rustix::stdio::dup2_stdout(log.as_fd()))
            .and_then(|()| rustix::stdio::dup2_stderr(log.as_fd()))
            .map_err(|error| format!("couldn't send the output to the log file: {error}"))
    }

    /// Tells the waiting process the server is serving, at `address`, or
    /// a script is about to run (its `address` is empty).
    pub fn ready(self, address: &str) {
        self.send(serde_json::json!({
            "ready": { "pid": std::process::id(), "address": address }
        }));
    }

    /// Tells the waiting process the server couldn't start, with what to
    /// print: on standard output (a JSON report) and on standard error.
    pub fn refused(self, stdout: &str, stderr: &str) {
        self.send(serde_json::json!({
            "refused": { "stdout": stdout, "stderr": stderr }
        }));
    }

    fn send(mut self, message: serde_json::Value) {
        let _ = self.0.write_all(message.to_string().as_bytes());
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// The waiting process's side: the pipe the server says how starting
/// went on, and the server's process id.
pub struct Waiting {
    pipe: UnixStream,
    server: u32,
}

/// How starting the server went.
pub enum Outcome {
    Ready {
        pid: u32,
        address: String,
    },
    Refused {
        stdout: String,
        stderr: String,
    },
    /// It stopped without saying: killed, or a panic.
    Gone,
}

impl Waiting {
    /// Waits until the server is serving, or has failed to and ended: a
    /// server that couldn't start says so before it has removed its pid
    /// file and exited, and the command that started it returns only
    /// once nothing is left of it.
    pub fn wait(self) -> Outcome {
        let server = self.server;
        let outcome = self.outcome();
        if !matches!(outcome, Outcome::Ready { .. })
            && let Some(pid) = i32::try_from(server)
                .ok()
                .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty());
        }
        outcome
    }

    fn outcome(mut self) -> Outcome {
        let mut text = String::new();
        if self.pipe.read_to_string(&mut text).is_err() {
            return Outcome::Gone;
        }
        let Ok(message) = serde_json::from_str::<serde_json::Value>(&text) else {
            return Outcome::Gone;
        };
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_string();
        if let Some(ready) = message.get("ready") {
            return Outcome::Ready {
                pid: ready["pid"]
                    .as_u64()
                    .and_then(|pid| u32::try_from(pid).ok())
                    .unwrap_or_default(),
                address: text(&ready["address"]),
            };
        }
        match message.get("refused") {
            Some(refused) => Outcome::Refused {
                stdout: text(&refused["stdout"]),
                stderr: text(&refused["stderr"]),
            },
            None => Outcome::Gone,
        }
    }
}
