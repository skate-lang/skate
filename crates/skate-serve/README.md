# skate-serve

The `skate serve` program. It runs a project as a web server, in the
foreground or in the background. It also stops, reloads, or reports on a
running server.

## What it's for

`skate-serve` is the server's *process*. To start, it reads
`skate.toml`, picks the profile, applies the profile's grants, compiles
the project (or reads a `.sk8r`), computes the top-level constants, runs
the application's `onStart`, binds, and passes requests to the runtime.

While the server runs, `skate-serve` handles signals, a reload on
SIGHUP, a rebuild when a file is saved (under the `development`
profile), the pid file and log of `-d`, log rotation, the status file,
and `skate serve stop | status | reload`.

It is **not** responsible for:

- HTTP, the I/O threads, the worker pool, and the queue:
  [`skate-runtime`](../skate-runtime/README.md) (`serve_on`, `bind`,
  `Current`, `Handler`);
- the held WebSockets and event streams, and header rules:
  [`skate-hub`](../skate-hub/README.md);
- forking, the readiness pipe, and the pid-file lock:
  [`skate-daemon`](../skate-daemon/README.md);
- reading and checking `skate.toml`:
  [`skate-config`](../skate-config/README.md);
- compiling and loading the program:
  [`skate-program`](../skate-program/README.md) over
  [`skate-semantics`](../skate-semantics/README.md);
- what the program's natives may do (files, network, timers, channels):
  [`skate-std`](../skate-std/README.md), whose process-wide settings this
  crate sets.

## Place in the system

`skate serve` runs the whole pipeline: parse (`skate-syntax`) → check
and lower (`skate-semantics`) → emit bytecode (`skate-compile`) →
execute (`skate-program`/`skate-vm`). It uses `skate-program`'s
`compile_to_run`, `load_compiled`, and `Loaded::run`.

- **In:** a project's `skate.toml` (or its folder), or a `.sk8r` that
  `skate build` wrote, which carries the `skate.toml` it was built with;
  `--profile` (default `production`); `-d`.
- **Out:** a listening server; log lines on standard error (or the
  profile's `logFile` with `-d`); a pid file, its `.settings` record and
  its `.status` counts when the profile names a `pidFile`.
- **Depends on:**
  - `skate-cli`: common flags, `Output`, exit codes, rendering
    diagnostics, refusing a bare word as a project.
  - `skate-config`: `skate.toml`, `Profile`, `DaemonNeed`.
  - `skate-daemon`: `-d`, the pid file, `stop`/`status`/`reload`.
  - `skate-diagnostics`: the `Diagnostic` and `Files` it reports.
  - `skate-html`: escaping on the development error page.
  - `skate-hub`: `headers::SERVER_OWNED`, checked before a response goes
    out.
  - `skate-log`: the server's log.
  - `skate-program`: compiling, loading, running `onStart` and requests.
  - `skate-runtime`: binding and serving.
  - `skate-semantics`: `Project::from_config`.
  - `skate-std`: the natives, and the settings and services they read
    (grants, timers, channels, commands).
  - `skate-vm`: `Limits`, `Trap`, the VM's logging.
- **Called by:** the `skate` dispatcher, as `skate serve …` (it runs the
  `skate-serve` binary). No crate depends on it. `skate-init`'s
  `tests/every_starter.rs` runs the binary to check that each starter
  serves.

### The process model

The server is one process with two kinds of thread, and it can hold more
than one version of the program:

- **I/O threads** (a Tokio runtime in `skate-runtime`) accept
  connections, read requests, enforce the head and body limits, and
  write responses and held connections.
- **Workers** are OS threads, a fixed number or a range
  (`server.workers`), each running one request at a time on a VM of the
  request's own. Requests wait in a bounded queue (`server.queue`); a
  full queue is a 503. Timers that fall due and channel messages run on
  the same workers, through the same queue (`Versions::dispatch`,
  `Versions::deliver`).
- **Versions:** the program the workers run is a `Program` (the `Handler`)
  held in a `skate_runtime::Current`. Version 1 is the one the server
  started with. A reload builds the next version while the server keeps
  answering requests, then replaces the old version. Requests already
  running finish on the old version, which releases its constants and
  connections when its last request ends (`impl Drop for Program`). Each
  version has its own `Grants`, which a worker applies to its thread with
  its first request of that version.
- **`-d` forks once**, after compiling and binding and before starting
  any thread: the process you started waits on a pipe until the child
  says it's serving, then exits. There's no pre-forked worker pool,
  because the child is the whole server.

### How `skate.toml` flows through it

1. `find` (in `src/main.rs`) reads the project's `skate.toml` with
   `skate_config::read`, or for a `.sk8r`, the text built into it with
   `skate_config::read_text` (with a warning if there's a different
   `skate.toml` beside it).
2. `Found::profile` picks the profile named by `--profile`; the
   profile's `workingDirectory` is resolved with
   `Profile::usable_working_directory`.
3. Checks before anything is compiled: `Profile::daemon_refusal` for
   `-d`, `Profile::check_serving` (hosts, body limits), the open-files
   limit from `skate_runtime::open_files`.
4. `serve` sets the settings that the whole process reads in `skate-std`
   once: `Commands::resolve` and `set_commands`,
   `Grants::apply_to_process`, `timers::set_maximum`, `sql::set_pooled`,
   `websocket::set_settings`, `event_stream::set_settings`,
   `channel::set_limits`.
5. `reload::fixed` records the settings that a reload can't change, and
   `PidLock::write_pid` writes them beside the pid file.
6. Request limits come from `request_limits`, and the load's limits from
   `loading_limits`. The runtime gets a `skate_runtime::Settings` built
   from `profile.server`, `limits`, `websockets`, and `event_streams`.
7. On SIGHUP the `Reloader` reads `skate.toml` again, refuses a change
   to anything in `fixed`, and applies the rest (`live_changes` names
   them in the log).

## Important pieces

Read in this order:

1. **`src/main.rs`**
   - `Args` and `Control`: the command line. The long help is the best
     summary of the server's behaviour.
   - `main`: control commands go to `control::run`, everything else to
     `serve`.
   - `find`, `Found`, `Source`: where the program and settings come from.
   - `serve`: settings, checks, `skate-std` setup, the pid file, the log
     file, compiling, `skate_runtime::bind`, and the fork for `-d`. If a
     server can't start, `Startup` reports why: in the terminal, or for
     `-d` in the log and (through the pipe) in the waiting terminal.
   - `run`: starts the timer and channel threads, loads the program with
     `skate_program::load_compiled`, checks `[limits] shared`
     (`Loaded::check_shared`), runs `onStart` (`start`), builds the first
     `Program`, starts rotation, the `Reloader` and the watcher, and calls
     `skate_runtime::serve_on`.
   - `signals`: SIGTERM and Ctrl-C stop; SIGHUP reloads; SIGUSR1 reopens
     the log in the background. Shutdown stops channels and timers, and
     logs any messages or timers that didn't run.
   - `Program` and its `impl Handler`: `handle` (blocked CIDRs → 403,
     host checks → 400/421, the development "build failed" page, unknown
     methods → 501, then `onRequest`), `event` and `stream_event` (held
     connections), `run` (timers and channel turns), `settle`.
   - `Versions`: the versions being served, by number, so that a timer
     or a channel message runs on the version that registered it.
   - `Grants`: what the natives may reach under a version.
2. **`src/problem.rs`**: the answer to a failed request. Every request
   has a reference in the log and in a 500; production sends a plain
   500, `development` an HTML page or JSON with the trace and source
   excerpt. `broken` is the page for a failed rebuild; `limit_help`
   suggests the setting that raises a limit.
3. **`src/reload.rs`**: `fixed`, `restart_only`, `live_changes`,
   `compile`, and `Reloader`. `request` combines SIGHUPs, so that one
   reload runs at a time, on a `skate-reload` thread. The watcher calls
   `rebuild`. `Failing` holds the latest failed build's `Broken` page.
4. **`src/watch.rs`**: the development profile's watcher, on `notify`.
   It watches folders, not files. It waits until nothing has changed for
   `SETTLE` (150ms), then compares fingerprints of the content
   (`Snapshot`). So several quick saves cause one rebuild, and a save
   that changes nothing causes none. `embedded` finds the files that
   `embedFile`, `embedFiles`, and `addMessages` read.
5. **`src/control.rs`**: `skate serve stop | status | reload`, which find
   the server through the profile's `pidFile`. `reload` compiles and
   compares with the `.settings` record before sending SIGHUP. `status`
   exits 0, 3 (not running, as LSB init scripts do), or 1.
6. **`src/status.rs`**: the counts a running server writes to
   `<pidFile>.status` every `EVERY` (5s), for `status` to read. The
   server writes a file with another name, then renames it to replace
   the old one.
7. **`src/rotate.rs`**: `rotateLog`/`keepLogs` for a server started with
   `-d`: it renames the log at each UTC boundary, compresses the old one
   with gzip on its own thread, and deletes logs beyond `keepLogs`. When
   the server starts, it rotates a log from an earlier period. `Clock`
   supplies the time.

## Change recipes

**Add a server setting** (a key under `[profiles.<name>.server]` or
another profile table):

1. Add it to `skate-config` (schema, `Profile`, the reader): see the
   recipe in [`skate-config`](../skate-config/README.md). That also
   regenerates its reference page.
2. Decide whether a reload may change it. If not, add it to `reload::fixed`
   and extend `each_setting_fixed_at_start_is_named_when_it_changes` in
   `src/reload.rs`. If it applies on reload, add it to
   `reload::live_changes` and to
   `each_setting_a_reload_applies_is_named_when_it_changes`. No test checks
   that every setting is in one of the two lists.
3. Use it: in `serve`/`run` for something read once, in `Program::new`
   for something per version, or in `skate_runtime::Settings` for the
   I/O side.
4. Test it through the binary in `tests/cli.rs` (or `tests/reload.rs`
   for reload behaviour), with a `// describes:` naming the page.
5. If it needs more than its reference entry, document it in
   `docs/<minor>/tools/`. Add a `CHANGELOG.md` line.

**Add a check before the server starts.** Put it in `serve` before
`skate_runtime::bind` and report through `startup.refuse` with a
diagnostic (so `-d` reports it in the terminal too). A new code needs a
page in `crates/skate-diagnostics/codes/`. If `skate serve reload` should
catch it too, add it to `control.rs`'s `reload` or to `reload::compile`.

**Answer something before `onRequest`.** Add it to `Program::handle` in
the right place in the order (blocked → host → broken build → method →
program), log it with the request's reference, and document it in
`docs/<minor>/tools/request-lifecycle.md#before-on-request`.

**Add a signal.** Add it to `signals` in `src/main.rs`, which is
installed before the socket listens. Document it in the `Args` long help
and `docs/<minor>/tools/serve.md` / `reloading.md`; test it in
`tests/daemon.rs` or `tests/reload.rs`.

**Add something to `skate serve status`.** Count it (often in
`skate-hub` or `skate-std`), add a field to `status::Counts` and its
`count`, and a line to `status::lines`; extend
`status_shows_what_the_server_counts` in `tests/daemon.rs`.

## Testing it

Almost everything is tested through the real binary
(`CARGO_BIN_EXE_skate-serve`) against projects in temporary folders.

- `tests/cli.rs`: starting, serving over TCP and a Unix socket, refusals,
  limits, static files, cross-origin checks, a `.sk8r` without its
  source (`serves_a_compiled_file_without_the_source_or_its_settings`).
- `tests/daemon.rs`: `-d`, the pid file, `stop`, `status`, SIGUSR1,
  rotation.
- `tests/reload.rs` and `tests/watch.rs`: SIGHUP and the development
  watcher, in the foreground and with `-d`.
- `tests/websocket.rs`, `event_stream.rs`, `connection_groups.rs`,
  `client_address.rs`, `timers.rs`: held connections, groups, the client
  address behind proxies, timers, and `Shared` values. `tests/client/` is a
  raw WebSocket and event-stream client.
- `tests/channels.rs` and `tests/session_connections.rs` start throwaway
  `redis-server`s (`SKATE_TEST_REDIS_BIN` names its folder);
  `tests/postgres_channels.rs`, `tests/postgres_pool.rs`, and
  `session_connections.rs` start a throwaway Postgres
  (`SKATE_TEST_POSTGRES_BIN`). Without the programs, the tests are
  skipped and **say so**. `SKATE_TEST_REDIS=required` or
  `SKATE_TEST_POSTGRES=required` makes that a failure.
- Unit tests in `src/reload.rs`, `src/watch.rs`, `src/rotate.rs`,
  `src/status.rs`, and `src/main.rs`.
- Each test file's header names the corpus cases that test the same
  feature without a server (`corpus/features/websocket`,
  `corpus/features/timers`, `corpus/features/channels`, and others).

Run one target with `cargo nextest run -p skate-serve --test reload`.
`.config/nextest.toml` gives `reload`'s
`many_reloads_under_load_leave_nothing_behind` four test slots, because
it keeps four workers busy. There are no snapshots, benches, or fuzz
targets here; the web benchmarks are `make bench` (see
`bench/README.md`).

## Invariants and gotchas

- **Nothing may start a thread before the fork.** `serve` binds,
  compiles, and locks on one thread. `run` starts the timer and channel
  threads, the runtime, the rotator, the status writer, and the watcher
  only after the fork. If a thread starts earlier, `-d` refuses to fork.
- **Process-wide state.** The grants, commands, timers, channels, and
  WebSocket settings are in `skate-std` statics. Settings in
  `reload::fixed` are set once; per-version grants are applied
  thread-locally by each worker on its first request of a version
  (`GRANTED`, `Grants::apply_here`). A request still on the old version
  keeps the old grants.
- **The pid file is locked before compiling** and removed before the
  final "stopped" line. So when a script that waits for that line sees
  it, the file is gone.
- **Two reloads never run at the same time.** Signals during a reload
  set one `again` flag. The watcher's rebuild and a signal's reload
  share the `loading` lock.
- **Built `.sk8r` files carry their settings.** The server ignores a
  `skate.toml` beside one, with a warning when it differs, and doesn't
  watch a built program.
- **Top-level constants load with fixed limits**: `LOADING_TIME` (60s) and
  at least `LOADING_MEMORY` (512MB) or `[limits] shared`, not the
  request limits.
- The server warns if you use `development` on a non-loopback address,
  because error pages show source and values.
- `rotate.rs` reads the time from a `Clock` that the caller passes. The
  server passes the system's clock. The `Rotator`'s in-process test
  passes a manual one, so that it can cross a boundary without waiting.
  Nothing in the binary sets the time, so the daemon tests run on the
  real clock, and test what rotation does when the server starts.
- `status` reads counts from a file, not from the server, so the file of
  a killed server can be out of date. The pid file's lock shows whether
  the server is running.

## See also

- [`skate-runtime`](../skate-runtime/README.md),
  [`skate-hub`](../skate-hub/README.md),
  [`skate-daemon`](../skate-daemon/README.md),
  [`skate-config`](../skate-config/README.md),
  [`skate-program`](../skate-program/README.md),
  [`skate-std`](../skate-std/README.md),
  [`skate-build`](../skate-build/README.md) (the `.sk8r` it serves).
- [The crates overview](../README.md).
- `docs/<minor>/tools/serve.md`, `docs/<minor>/tools/reloading.md`,
  `docs/<minor>/tools/request-lifecycle.md`, `docs/<minor>/tools/log.md`,
  `docs/<minor>/tools/profiles.md`, `docs/<minor>/guides/choose-the-workers.md`,
  `docs/<minor>/guides/behind-a-proxy.md`, and the generated
  `docs/<minor>/tools/skate-toml/server.md` and `daemon.md`.
