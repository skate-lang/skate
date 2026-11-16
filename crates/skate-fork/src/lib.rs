//! Forking the process, behind a safe interface.
//!
//! `fork` copies only the thread that calls it. In a process with other
//! threads, the child can find a lock held forever by a thread that
//! didn't come with it (the allocator's, the standard library's), so
//! [`fork`] refuses unless it can count the threads and there's one.
//! This crate is the only one in the workspace that allows `unsafe`, on
//! the two calls that need it.

/// Which process [`fork`] returned in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forked {
    /// The process that called it, with the new process's id.
    Parent { child: u32 },
    /// The new process.
    Child,
}

/// Forks the process.
///
/// **Precondition, checked:** the process has exactly one thread. With
/// more, or where the count can't be read ([`thread_count`] is `None`:
/// systems other than Linux and macOS), it doesn't fork and fails, so
/// call it before starting any thread: an async runtime, a pool, a
/// logger that writes from a thread of its own. Flush buffered output
/// first, or both processes will write it.
pub fn fork() -> std::io::Result<Forked> {
    match thread_count() {
        Some(1) => raw_fork(),
        Some(count) => Err(std::io::Error::other(format!(
            "{count} threads are running, and only a process with one can be forked safely"
        ))),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "the number of threads can't be read on this system, so it can't be forked safely",
        )),
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn raw_fork() -> std::io::Result<Forked> {
    // SAFETY: `fork` has just counted one thread, this one, so the child
    // is a whole copy of the process: no lock is held by a thread it
    // lacks, and the allocator and the standard library are in a state
    // they can go on from.
    let pid = unsafe { libc::fork() };
    match pid {
        -1 => Err(std::io::Error::last_os_error()),
        0 => Ok(Forked::Child),
        child => Ok(Forked::Parent {
            child: u32::try_from(child).unwrap_or_default(),
        }),
    }
}

#[cfg(not(unix))]
fn raw_fork() -> std::io::Result<Forked> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "only Unix systems fork",
    ))
}

/// How many threads this process has, where the system says: Linux and
/// macOS. `None` elsewhere.
pub fn thread_count() -> Option<usize> {
    threads()
}

#[cfg(target_os = "linux")]
fn threads() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .and_then(|count| count.trim().parse().ok())
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn threads() -> Option<usize> {
    let size = std::mem::size_of::<libc::proc_taskinfo>();
    // SAFETY: `proc_taskinfo` is plain integers, so all zeroes is a value
    // of it, and `proc_pidinfo` writes at most `size` bytes into it.
    let (written, info) = unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let written = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            (&raw mut info).cast(),
            i32::try_from(size).ok()?,
        );
        (written, info)
    };
    (usize::try_from(written).ok() == Some(size))
        .then(|| usize::try_from(info.pti_threadnum).ok())
        .flatten()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn threads() -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    /// The count is the process's own: a thread more is one more counted.
    /// (The test harness has threads of its own, so the count isn't one
    /// here, and isn't steady from test to test: this crate has no other
    /// test running beside it.)
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_new_thread_is_counted() {
        let before = super::thread_count().expect("a count");
        let (started, wait) = std::sync::mpsc::channel();
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            started.send(()).unwrap();
            let _ = stopped.recv();
        });
        wait.recv().unwrap();
        assert_eq!(super::thread_count(), Some(before + 1));
        // With more than one thread, `fork` refuses rather than forking.
        let refused = super::fork().expect_err("more than one thread");
        assert!(
            refused
                .to_string()
                .ends_with("threads are running, and only a process with one can be forked safely"),
            "{refused}"
        );
        stop.send(()).unwrap();
        thread.join().unwrap();
    }
}
