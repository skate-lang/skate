//! Stopping what a test leaves running, for the tests that start
//! servers in the background: `daemon.rs`, `reload.rs`, and `watch.rs`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use skate_daemon::{Probe, probe};

/// Kills the server holding the project's pid file, `app.pid`, when it's
/// dropped: a test that fails half-way leaves no server behind.
///
/// A server started with `-d` isn't the test's child, so its id comes
/// from the pid file, which the server holds locked for as long as it
/// runs. A locked file names a live server of this test's own project;
/// one nobody holds may name any process by now, and is left alone.
/// Nothing is found by its command line, which another process may share.
pub struct Cleanup {
    pid_file: PathBuf,
}

impl Cleanup {
    /// For the project in `dir`. Declared after the project, so it's
    /// dropped first, while the pid file is still there.
    pub fn of(dir: &Path) -> Cleanup {
        Cleanup {
            pid_file: dir.join("app.pid"),
        }
    }
}

impl Drop for Cleanup {
    /// Waits for the server to let go of the file, and for one that is
    /// still starting to write its id or give up. It never panics, since
    /// the test may be panicking already.
    fn drop(&mut self) {
        let started = Instant::now();
        while let Ok(Probe::Running { pid, .. }) = probe(&self.pid_file) {
            if started.elapsed() > Duration::from_secs(30) {
                eprintln!(
                    "a server still holds {} (process {pid:?})",
                    self.pid_file.display()
                );
                return;
            }
            if let Some(pid) = pid
                .and_then(|pid| i32::try_from(pid).ok())
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
