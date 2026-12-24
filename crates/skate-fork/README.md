# skate-fork

A safe interface for forking the process. It refuses to fork unless the
process has exactly one thread. This is the only crate in the workspace
that allows `unsafe`.

## What it's for

`fork` copies only the thread that calls it. If the process has other
threads, one of them may hold a lock (the allocator's, or the standard
library's). The child then gets a locked lock, but not the thread that
would release it. So `skate_fork::fork` counts the process's threads
first, and refuses unless there's exactly one.

It is **not** responsible for anything that happens around a fork: the
readiness pipe, leaving the terminal, the pid file, and the log file are
[`skate-daemon`](../skate-daemon/README.md)'s.

## Place in the system

- **In:** nothing but the process it runs in.
- **Out:** `Forked::Parent { child }` or `Forked::Child`, or an
  `io::Error` that says why it didn't fork.
- **Depends on:** no workspace crate; `libc` on Unix only.
- **Called by:** `skate-daemon` alone (`skate_daemon::fork`). `skate
  serve -d` and `skate run -d` use that function, and nothing else in
  the workspace forks.

## Important pieces

Everything is in `src/lib.rs` (about 140 lines):

- `fork()`: checks `thread_count()`, then calls `raw_fork`. With more
  than one thread it fails with "N threads are running…"; where the
  count can't be read it fails with `ErrorKind::Unsupported`.
- `Forked`: which side of the fork you're on.
- `thread_count()`: the process's threads, read from
  `/proc/self/status` on Linux and `proc_pidinfo(PROC_PIDTASKINFO)` on
  macOS; `None` everywhere else.
- `raw_fork()`: the `libc::fork` call, `#[allow(unsafe_code)]`, with a
  `SAFETY` comment. On non-Unix targets it always fails.

## Change recipes

**Support another operating system.** Add a `#[cfg(target_os = "…")]`
`threads()` that reads the count from the system, beside the Linux and
macOS ones. Without one, `fork` refuses on that system, and `skate serve
-d` says to run in the foreground under a supervisor instead.

**Add an `unsafe` call.** Avoid this if there's another way. The crate's
`Cargo.toml` sets `unsafe_code = "deny"` (the workspace forbids it) so
that `#[allow(unsafe_code)]` works here on the two calls that need it,
and every other crate keeps the workspace's `forbid`. A new one needs
its own `#[allow]` and a `SAFETY` comment.

## Testing it

- One unit test in `src/lib.rs`, `a_new_thread_is_counted`: a spawned
  thread raises the count by one, and `fork` refuses while it runs.
  `cargo nextest run -p skate-fork`.
- `skate-serve`'s `tests/daemon.rs` and `skate-run`'s `tests/cli.rs`
  (`-d`) test the fork itself end to end.
- No fuzz targets or benches.

## Invariants and gotchas

- **Fork before any thread starts.** An async runtime, a thread pool, a
  file watcher, or a logger with its own thread makes `fork` refuse.
  `skate serve` forks after compiling and binding, and starts its timer,
  channel, watcher, and runtime threads only afterwards (see the comments
  in `skate-serve/src/main.rs`'s `serve` and `run`). A thread that has
  finished and been joined no longer counts.
- **Flush buffered output first**, or both processes write it.
  `skate_daemon::fork` flushes standard output and error before calling
  this.
- The test can't assert an absolute count: the test harness has
  threads of its own.

## See also

- [`skate-daemon`](../skate-daemon/README.md), the one caller.
- [`skate-serve`](../skate-serve/README.md) and
  [`skate-run`](../skate-run/README.md), the commands that run in the
  background.
- [The crates overview](../README.md).
- `docs/<minor>/tools/serve.md` and `docs/<minor>/tools/run.md`, for `-d`.
