# skate-daemon

A process in the background, and the files it keeps: the fork, the
readiness pipe, the log file and the locked pid file that `skate serve -d`
and `skate run -d` share.

## What it's for

A command started with `-d` does its checking and compiling in the
foreground, then forks. The child leaves the terminal's session, changes
to the working directory, sends its output to the log file, and says
through a pipe whether it's serving (or ready to call `main`) or why it
couldn't start. The parent waits for that message and exits with it, so
`skate serve -d && curl …` works and a server that can't start is
reported in the terminal it was started from.

The pid file is held with an exclusive `flock` for as long as the server
runs, in the foreground too, so a second server with the same file
refuses to start, and a file nobody holds was left by a server that's
gone.

It is **not** responsible for:

- counting threads and calling `fork` itself: that's
  [`skate-fork`](../skate-fork/README.md);
- deciding *which* files to use: the profile's `[daemon]` and a
  script's `[scripts.<name>.daemon]` are read by
  [`skate-config`](../skate-config/README.md), and resolved by the
  commands;
- rotating the log: `skate-serve`'s `src/rotate.rs` renames and
  compresses it, then calls `reopen_log` from here;
- what a server's status file holds: `skate-serve`'s `src/status.rs`.

## Place in the system

- **Depends on:** `skate-fork` (the checked fork). Otherwise `rustix` and
  `libc` for `flock`, signals, `setsid` and `dup2`, and `serde_json` for
  the pipe's message and the settings record.
- **Called by:** `skate-serve` (`src/main.rs` to start and lock;
  `src/control.rs` for `stop`, `status` and `reload`; `src/rotate.rs`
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
     (printed by the caller as the foreground would have), or `Gone` when
     the child died without saying. For anything but `Ready` it reaps the
     child with `waitpid`, so the command returns only once nothing is
     left of it.
2. **The pid file:** `PidLock::lock(path)` opens or creates the file,
   takes a non-blocking exclusive `flock` and empties it. A file nobody
   held is stale: its old pid is reported in `PidLock::stale` and the
   file is taken over. Held by someone else, it retries for `PATIENCE`
   (200ms, so a `status` that holds it for an instant lets go) and then
   returns `LockError::Held(pid)`.
   - `write_pid(fixed)` writes the server's pid, and first the
     `<pidFile>.settings` record (`Record`): the settings a reload can't
     change, which `skate serve reload` compares a changed `skate.toml`
     against before sending SIGHUP. `write_pid_alone()` is the script
     form, with no record.
   - Dropping a `PidLock` removes the file and its record, if the path
     still names the file it holds. `disown()` stops that, for the parent
     process, which shares the lock with the child and leaves it to it.
3. **Reading from outside:** `probe(path)` takes a *shared* lock for an
   instant to tell `Probe::Missing`, `Probe::Stale(pid)` and
   `Probe::Running { pid, since }`. `read_record` and `record_path` read
   the settings record. `terminate(pid)` (SIGTERM) and `hang_up(pid)`
   (SIGHUP) return `Ok(false)` when there's no such process.
4. **The log file:** `open_log(path)` opens for appending, mode `0640`
   and `O_NOCTTY`; `reopen_log(path)` reopens it and `dup2`s it over
   standard output and error, which is what SIGUSR1 does after
   rotation.

## Change recipes

**Add a field to the readiness message.** Change `Starting::ready` (or
`refused`) and the matching parse in `Waiting::outcome` together, and
the `Outcome` variant. Then use it in both callers' `waited` functions
(`skate-serve/src/main.rs`, `skate-run/src/main.rs`). Cover it in
`skate-serve/tests/daemon.rs` (`the_server_is_serving_when_dash_d_returns`
is the model) and `skate-run/tests/cli.rs`.

**Record another setting a reload can't change.** The record is filled
from `skate-serve`'s `reload::fixed`; nothing changes here. See the
recipe in [`skate-serve`](../skate-serve/README.md).

**Add a file beside the pid file.** Follow `record_path` (and
`skate-serve`'s `status::path`): name it after the pid file, and remove
it in `PidLock`'s `Drop` if this crate writes it.

## Testing it

There are no tests in this crate: it is tested through the programs,
which is where the processes, terminals and signals are real.

- `skate-serve/tests/daemon.rs`: serving when `-d` returns; a failure
  reported where it was started; a second server refused; a stale pid
  file replaced; `status`, `stop`; SIGUSR1 reopening the log; the
  foreground writing and removing the pid file; SIGTERM as the port
  first accepts; log rotation. Each test holds a `Cleanup` that kills
  whatever is still running from its directory.
- `skate-serve/tests/reload.rs` and `watch.rs`, with `-d`.
- `skate-run/tests/cli.rs`, the cases that pass `-d`.

Run them with `cargo nextest run -p skate-serve --test daemon` and
`cargo nextest run -p skate-run --test cli`.

## Invariants and gotchas

- **Unix only.** The crate uses `std::os::unix` unconditionally; callers
  gate their use of it with `#[cfg(unix)]`, and `skate serve -d` says so
  on other systems.
- **Fork before any thread starts**, or `fork()` refuses (see
  [`skate-fork`](../skate-fork/README.md)). Both callers bind, compile
  and lock first, and start every thread after the fork.
- **Exactly one message per start.** `ready` and `refused` take `self`
  by value. A child that panics or is killed before either shows up as
  `Outcome::Gone`, and the parent's message points at the log.
- **The lock outlives the parent.** The parent and child share the
  `flock` (it's on the open file description), so the parent must
  `disown()` its `PidLock`, never drop it: dropping would remove the
  file out from under the running server.
- **Removed, then relocked.** `PidLock::lock` checks after locking that
  the path still names the file it opened (`same_file`), because the
  previous holder may have removed it in between; it retries within
  `PATIENCE`.
- **The pid file holds only the pid**, so scripts can `cat` it. Anything
  else goes in a sibling file.
- The log is created `0640`: it holds what requests asked for, which
  isn't everyone's to read.

## See also

- [`skate-fork`](../skate-fork/README.md),
  [`skate-serve`](../skate-serve/README.md),
  [`skate-run`](../skate-run/README.md),
  [`skate-config`](../skate-config/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/serve.md`, `docs/<minor>/tools/reloading.md`,
  `docs/<minor>/tools/run.md` and the generated
  `docs/<minor>/tools/skate-toml/daemon.md`.
