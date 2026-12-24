# skate-daemon

This crate runs a process in the background and keeps its files. It holds
what `skate serve -d` and `skate run -d` share: the fork, the readiness
pipe, the log file, and the locked pid file.

## What it's for

A command started with `-d` does its checking and compiling in the
foreground, then forks. The child leaves the terminal's session, changes
to the working directory, and sends its output to the log file. Through
a pipe, it tells the parent that it's serving (or ready to call `main`),
or why it couldn't start. The parent waits for that message and exits
with the matching status. So `skate serve -d && curl …` works, and if a
server can't start, the terminal that started it shows why.

The server holds the pid file with an exclusive `flock` for as long as
it runs, in the foreground too. So a second server with the same file
refuses to start. If no process holds the file, a server that has
stopped left it there.

It is **not** responsible for:

- counting threads and calling `fork` itself: that's
  [`skate-fork`](../skate-fork/README.md);
- deciding *which* files to use:
  [`skate-config`](../skate-config/README.md) reads the profile's
  `[daemon]` and a script's `[scripts.<name>.daemon]`, and the commands
  resolve them;
- rotating the log: `skate-serve`'s `src/rotate.rs` renames and
  compresses it, then calls `reopen_log` from here;
- what a server's status file holds: `skate-serve`'s `src/status.rs`.

## Place in the system

- **Depends on:** `skate-fork` (the checked fork). Otherwise `rustix` and
  `libc` for `flock`, signals, `setsid`, and `dup2`, and `serde_json` for
  the pipe's message and the settings record.
- **Called by:** `skate-serve` (`src/main.rs` to start and lock;
  `src/control.rs` for `stop`, `status`, and `reload`; `src/rotate.rs`
  through `reopen_log`) and `skate-run` (`src/main.rs`, for `skate run
  -d`). Both are `skate-<command>` programs the `skate` dispatcher runs.

## Important pieces

Everything is in `src/lib.rs`. Read it in this order:

1. **Forking:** `fork()` makes a `UnixStream` pair, flushes standard
   output and error, and calls `skate_fork::fork`. It returns a `Side`:
   - `Side::Child(Starting)`: `Starting::detach(log, directory)` runs
     `setsid`, changes directory, points standard input at `/dev/null`
     and standard output and error at the log. Then exactly one of
     `Starting::ready(address)` (an empty address for a script) or
     `Starting::refused(stdout, stderr)` sends a JSON message and closes
     the pipe.
   - `Side::Parent(Waiting)`: `Waiting::wait()` reads that message into
     an `Outcome`: `Ready { pid, address }`, `Refused { stdout, stderr }`
     (which the caller prints as a foreground command would), or `Gone`
     when the child died without a message. For anything but `Ready`, it
     waits for the child to end with `waitpid`, so the command returns
     only when the child is gone.
2. **The pid file:** `PidLock::lock(path)` opens or creates the file,
   takes a non-blocking exclusive `flock` and empties it. If no process
   held the file, it's stale: `lock` reports its old pid in
   `PidLock::stale` and uses the file. If another process holds it,
   `lock` retries for `PATIENCE` (200ms, enough for a `status` that
   holds the file for an instant), then returns `LockError::Held(pid)`.
   - `write_pid(fixed)` writes the `<pidFile>.settings` record
     (`Record`), then the server's pid. The record holds the settings
     that a reload can't change. `skate serve reload` compares a changed
     `skate.toml` with them before it sends SIGHUP. `write_pid_alone()`
     is the form for scripts, with no record.
   - Dropping a `PidLock` removes the file and its record, if the path
     still names the file it holds. `disown()` prevents this. The parent
     process calls it, because it shares the lock with the child and must
     leave the file to the child.
3. **Reading from outside:** `probe(path)` takes a *shared* lock for an
   instant, and returns `Probe::Missing`, `Probe::Stale(pid)`, or
   `Probe::Running { pid, since }`. `read_record` and `record_path` read
   the settings record. `terminate(pid)` (SIGTERM) and `hang_up(pid)`
   (SIGHUP) return `Ok(false)` when there's no such process.
4. **The log file:** `open_log(path)` opens for appending, mode `0640`
   and `O_NOCTTY`; `reopen_log(path)` reopens it and replaces standard
   output and error with it (`dup2`). SIGUSR1 does this after rotation.

## Change recipes

**Add a field to the readiness message.** Change `Starting::ready` (or
`refused`) and the matching parse in `Waiting::outcome` together, and
the `Outcome` variant. Then use it in both callers' `waited` functions
(`skate-serve/src/main.rs`, `skate-run/src/main.rs`). Cover it in
`skate-serve/tests/daemon.rs` (`the_server_is_serving_when_dash_d_returns`
is the model) and `skate-run/tests/cli.rs`.

**Record another setting a reload can't change.** `skate-serve`'s
`reload::fixed` fills the record, so nothing changes here. See the
recipe in [`skate-serve`](../skate-serve/README.md).

**Add a file beside the pid file.** Follow `record_path` (and
`skate-serve`'s `status::path`): name it after the pid file, and remove
it in `PidLock`'s `Drop` if this crate writes it.

## Testing it

There are no tests in this crate. The programs' tests cover it, because
they use real processes, terminals, and signals.

- `skate-serve/tests/daemon.rs`: the server is serving when `-d`
  returns; a failure is reported in the terminal that started the
  server; a second server is refused; a stale pid file is replaced;
  `status` and `stop`; SIGUSR1 reopens the log; a foreground server
  writes and removes the pid file; SIGTERM arrives as the port first
  accepts; log rotation. Each test holds a `Cleanup` that kills any
  process still running from its directory.
- `skate-serve/tests/reload.rs` and `watch.rs`, with `-d`.
- `skate-run/tests/cli.rs`, the cases that pass `-d`.

Run them with `cargo nextest run -p skate-serve --test daemon` and
`cargo nextest run -p skate-run --test cli`.

## Invariants and gotchas

- **Unix only.** The crate uses `std::os::unix` unconditionally; callers
  put `#[cfg(unix)]` on their use of it. On other systems, `skate serve
  -d` says that it needs Unix.
- **Fork before any thread starts**, or `fork()` refuses (see
  [`skate-fork`](../skate-fork/README.md)). Both callers bind, compile,
  and lock first, and start every thread after the fork.
- **Exactly one message per start.** `ready` and `refused` take `self`
  by value. If the child panics or is killed before it sends one, the
  parent gets `Outcome::Gone`, and its message names the log.
- **The lock outlives the parent.** The parent and child share the
  `flock` (it's on the open file description), so the parent must
  `disown()` its `PidLock`, never drop it. Dropping it would remove the
  running server's file.
- **Removed, then relocked.** `PidLock::lock` checks after locking that
  the path still names the file it opened (`same_file`), because the
  previous holder may have removed it in between. If the path doesn't,
  `lock` retries within `PATIENCE`.
- **The pid file holds only the pid**, so scripts can `cat` it. Anything
  else goes in a sibling file.
- The log is created `0640`, because it holds what requests asked for,
  and not every user should read that.

## See also

- [`skate-fork`](../skate-fork/README.md),
  [`skate-serve`](../skate-serve/README.md),
  [`skate-run`](../skate-run/README.md),
  [`skate-config`](../skate-config/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/serve.md`, `docs/<minor>/tools/reloading.md`,
  `docs/<minor>/tools/run.md`, and the generated
  `docs/<minor>/tools/skate-toml/daemon.md`.
