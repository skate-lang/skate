# skate-runtime

The web runtime: the HTTP server under `skate serve`. It listens on a
TCP address or a Unix socket, reads each request in full, queues it for
a pool of worker threads, writes the response, and holds WebSocket and
event-stream connections open on its I/O threads once a response asks
it to.

## What it's for

This crate owns sockets and threads, and nothing about Skate the
language. It hands each fully read [`Request`](src/lib.rs) to a
[`Handler`](src/lib.rs) on a worker thread and writes back the
[`Response`](src/lib.rs) the handler sends; what the handler does with
the request (load a program, run `onRequest` on a VM) is the caller's
business. Along the way it enforces the limits that protect the server
from its clients: the shape of a request's head, body sizes, slow
uploads, slow readers, the queue's capacity and wait, and the number of
connections held open.

It is **not** responsible for:

- **The standard library's natives.** Older notes describe this crate
  as holding the "native standard library"; it doesn't. Every Rust body
  of a `=> native` declaration lives in `skate-std`, and this crate
  depends on neither `skate-std` nor `skate-vm`.
- **Running a program.** `skate-serve` implements `Handler` for its
  `Program` (`crates/skate-serve/src/main.rs`), which runs requests on
  a VM, and handles reloads, the daemon, status and log rotation.
- **The table of held connections.** `skate-hub` owns the `Hub` (each
  held connection's outbound queue), `Groups`, the WebSocket handshake
  rules (`handshake`, `accept_key`), the rules for response headers
  (`skate_hub::headers`) and the `Host` parser (`skate_hub::host`),
  because both the I/O threads here and the workers in `skate-std`
  need them.
- **Reading `skate.toml`.** `skate-config` parses the profile into the
  `ServerSettings`, `WebSocketSettings`, `EventStreamSettings` and
  `Proxies` this crate is given.

## Place in the system

The language pipeline (parse in `skate-syntax`, check and lower in
`skate-semantics`, emit bytecode in `skate-compile`, execute in
`skate-program`/`skate-vm`) produces a program; this crate is the
transport around it in web mode.

- **In:** a `Settings` (the profile's server settings and limits, a
  `Clock`, the server's `skate_log::Log`), a `Current` holding the
  `Handler`, a shutdown future, and a `ready` callback.
- **Out:** HTTP responses on the wire; `Request`s, `Event`s and `Task`
  work given to the handler on worker threads; log lines for every
  request the server refuses itself; `Counts` for `skate serve status`.

Workspace dependencies:

- `skate-config`: the settings types it's given (`ServerSettings`,
  `Address`, `Workers`, `Proxies`, `UPLOAD_GRACE`, `show_duration`).
- `skate-hub`: the held connections, shared with the workers.
- `skate-log`: the server's own log lines, and the request `Reference`
  every entry carries.
- `skate-diagnostics`: the E0735 diagnostic `OpenFiles::refusal` builds.

Callers:

- `skate-serve` (the `skate-serve` binary, run as `skate serve`): the
  only production caller. It binds with `bind`, serves with `serve_on`,
  implements `Handler`, calls `Current::replace` and
  `Current::close_version` on reload (`src/reload.rs`), reads
  `Current::counts` for status (`src/status.rs`), and uses
  `forwarded::sender`, `open_files`, `websocket::summary` and
  `event_stream::summary`.
- `skate-explain` (dev-dependency only): `tests/catalogue.rs` runs
  E0735's examples through `open_files` and `OpenFiles::refusal`.

## Important pieces

Read them in this order.

1. **`src/lib.rs`**: the crate doc is the best one-page summary of the
   threading model. Then the public types:
   - `Request`, `Response` (`Response::own`, `Response::text`,
     `Response::hold`), `Hold` and `Held`.
   - `Handler`: `handle` is the only required method; `event`, `run`,
     `settle`, `version` and `logs_requests` have defaults, so a test
     handler can be a few lines.
   - `Reply` and `EventReply`: the first `send` counts; a `Reply`
     dropped unsent is a 500, an `EventReply` dropped unsent a failure
     (the connection closes 1011).
   - `Event`, `EventKind` and `Outcome`: what a held connection's
     handler hears and returns.
   - `Task`: work the program asked for that isn't a request (a timer
     falling due), pinned to the handler that made it.
   - `Current`: the replaceable handler. `replace` swaps it (requests
     already running finish on the old one), `submit` queues a `Task`,
     `close_version` returns a `Closing` that spreads 1012 closes over
     `SPREAD`, and `counts` returns `Counts`.
   - `Settings`, `GRACE` and `SPREAD`.
2. **`src/listen.rs`**: the I/O side. `bind` makes the socket without
   starting a thread; `serve_on` builds the tokio runtime (`io_threads`:
   half the maximum workers, at least two), starts the `Pool`, creates
   the `Hub`, listens and runs `accept`. Then follow one request:
   `connection` (hyper's HTTP/1 connection over a `Counted` stream),
   `respond` (the head check, the body read, queueing, waiting for the
   answer, replacing a stuck worker), `receive` (reading the body under
   `limits.body`, `limits.bodies` and `minimumUploadPerSecond`),
   `accept_websocket` and `accept_event_stream` (handing a connection
   over to be held), and `reply_to`/`build` (the last check of response
   headers before writing).
3. **`src/head.rs`**: `check_head`, the fixed limits on a request's
   head (`HEAD`, `HEADERS`, `TARGET`, `PARAMETERS`, `SEGMENTS`) and the
   escapes and `Host` it accepts. There are no settings for these.
4. **`src/pool.rs`**: the worker pool. `Pool::start`, `submit`,
   `submit_event`, `submit_task`, `grow` (a worker is added when more
   work waits than workers are idle), `replace_stuck`, the `work` loop
   (which also `settle`s on a reload and stops idle workers above the
   minimum after `IDLE`), `run` (skips a request whose client has gone,
   503s one that waited past `server.queue.wait`), and `shutdown`.
5. **`src/bodies.rs`**: `Bodies` and `Reserved`, the `limits.bodies`
   budget shared by every request's body at once.
6. **`src/websocket.rs`**: the task that holds an accepted WebSocket:
   reading frames with `tungstenite`'s framing, pings, the close codes
   listed in the module doc, and the log lines. `FRAMING`, `CONTROLS`,
   `CLOSE_WAIT` and `IDLE` are its fixed limits; `summary` is the line
   `skate serve` prints about the profile's WebSocket settings.
7. **`src/event_stream.rs`**: the same for a server-sent event stream,
   whose body is fed through `Feed`; `HEADERS` are the headers every
   stream gets, and `summary` is its startup line.
8. **`src/forwarded.rs`**: `Peer`, `Sender` and `sender`: who sent a
   request, read through trusted proxies from the right of
   `x-forwarded-for` or `forwarded`. The module doc explains why the
   leftmost entry and `x-forwarded-proto` are never believed.
9. **`src/open_files.rs`**: `open_files`, `OpenFiles::need`,
   `OpenFiles::raise` (raising `RLIMIT_NOFILE` on Unix) and
   `OpenFiles::refusal` (E0735).
10. **`src/clock.rs`**: `Clock` (`System` or `Manual`) and
    `ManualClock`, which held connections' timers run on, so tests can
    move time by hand.

## Change recipes

### Add a server setting the runtime reads

1. Add the field to the settings type in
   `crates/skate-config/src/lib.rs` (`ServerSettings`,
   `ConnectionSettings`, `WebSocketSettings`, `EventStreamSettings` or
   the limits), parse it there, and describe the key in
   `crates/skate-config/src/schema.rs`.
2. If it isn't part of one of those structs, add it to `Settings` in
   `src/lib.rs`, and fill it in where `skate-serve` builds `Settings`
   (`run` in `crates/skate-serve/src/main.rs`).
3. Read it in `src/listen.rs`, `src/pool.rs` or the held-connection
   task that needs it. If it changes how many files the server holds
   open, update `OpenFiles` in `src/open_files.rs` and
   `crates/skate-diagnostics/codes/E0735.md`.
4. Test it in `tests/serve.rs` (or `tests/websocket.rs` /
   `tests/event_stream.rs`) with a hand-written expectation, and in
   `crates/skate-serve/tests/` if it shows through a real server.
5. Document the key under `docs/<minor>/tools/skate-toml/` (`server.md`,
   `limits.md`, `websockets.md` or `event-streams.md`) and add a line
   to `CHANGELOG.md`.

### Add a refusal of a request's head

1. Add the constant and the check to `check_head` in `src/head.rs`,
   keeping the documented order of refusals, and return a `Refusal`
   whose `reason` names the rule for the log.
2. Add a unit test in `src/head.rs`'s test module and an end-to-end
   case in `tests/serve.rs` that reads the status and body.
3. Describe it in `docs/<minor>/tools/request-lifecycle.md` and
   `CHANGELOG.md`.

### Change what a held connection does

1. Change the task in `src/websocket.rs` or `src/event_stream.rs`; if
   the change is to what's sent, grouped or retired, it probably
   belongs in `skate-hub` instead.
2. Add a case to `tests/websocket.rs` or `tests/event_stream.rs`,
   which speak the protocol byte by byte with a raw client and drive
   timers with `ManualClock`.
3. The Skate surface (`@skate.http`'s WebSocket and event-stream
   functions) lives in `skate-std` and `packages/skate/`; its cases are
   `corpus/features/websocket` and `corpus/features/event_stream`, and
   the real-server tests are `crates/skate-serve/tests/websocket.rs`
   and `crates/skate-serve/tests/event_stream.rs`. Update those if
   behaviour visible to a program changes, and the pages under
   `docs/<minor>/std/http/`.

### Add a new kind of work for the workers

`Task` is the general route: the handler puts whatever it needs in the
task's `Box<dyn Any + Send>` and gets it back in `Handler::run`, so new
kinds of background run (as timers did) need no change here. Add a
`Work` variant in `src/pool.rs` only if the work needs the I/O side to
wait on an answer, as requests and events do.

## Testing it

```sh
cargo nextest run -p skate-runtime
cargo nextest run -p skate-runtime --test websocket
```

- `tests/serve.rs`: an in-process server with a handler that answers
  after a pause: concurrency, the queue's 503s, limits, Unix sockets
  and shutdown.
- `tests/websocket.rs`: WebSockets held by the runtime, with a test
  handler that echoes on `/ws` and a raw frame-by-frame client.
- `tests/event_stream.rs`: event streams read byte by byte from a test
  handler's `/stream`.
- `tests/body_memory.rs`: the resident memory used while a large body
  arrives, read with `ps`; a failing bound is certain, a passing one is
  close (a sample can miss a peak).
- Unit tests in `src/head.rs`, `src/forwarded.rs`, `src/bodies.rs`,
  `src/open_files.rs`, `src/websocket.rs`, `src/event_stream.rs` and
  `src/listen.rs`.

No `corpus/` folder feeds this crate directly: the shared corpus
reaches the runtime only through `skate-serve`'s tests. There are no
snapshot tests here, so `make bless` changes nothing in this crate. No
test of this crate is in `.config/nextest.toml`'s run-alone list. The
fuzz target `fuzz/fuzz_targets/websocket_handshake.rs` exercises
`skate_hub::handshake` and `accept_key`, which this crate re-exports
from `websocket`; `fuzz/fuzz_targets/host.rs` covers the `Host` parsing
`check_head` uses. There are no benches.

The tests bind real sockets and use real time for requests (only held
connections' timers use the `Clock`), so a test that waits on a
deadline should leave room to spare.

## Invariants and gotchas

- **Nothing of a request's values crosses threads but the request and
  the response** (`src/lib.rs`'s crate doc). The VM runs entirely on
  one worker; don't put VM values in `Held` or a `Task` expecting
  another thread to read them.
- **A request runs on one handler from start to end.** A worker loads
  `Current`'s handler when it starts a request; `replace` only affects
  requests started afterwards. A held connection's events run on the
  handler that accepted it (`Reply::send` captures it), and a `Task` on
  the handler it was made with, so an old version stays alive until
  its last request, event and task have finished.
- **`Settings::time` is the maximum, not the default.** A request may
  raise its own limit with `setLimits` and the I/O threads can't see
  that, so they wait `queue.wait + time + GRACE` before giving up with
  a 500 and replacing the worker (`respond` in `src/listen.rs`). The
  stuck worker keeps running until its native returns; `replace_stuck`
  stops replacing once as many are stuck as the pool's maximum.
- **The worker stack is 16 MiB** (`STACK` in `src/pool.rs`), because
  the VM's interpreter loop nests when a native calls back into Skate.
- **Bind before threads.** `bind` starts no thread so the daemon can
  fork afterwards, and the socket only listens inside `serve_on` after
  the shutdown future (the signal handlers) has been made: until then
  a connection is refused rather than accepted by a process a signal
  would kill.
- **Held connections give back their connection slot.**
  `server.connections.maximum` counts HTTP connections only; WebSockets
  and event streams have their own maxima, and all three add up in
  `OpenFiles::need`. Changing one without the other breaks E0735's
  arithmetic.
- **Response headers are checked twice**: the workers refuse a bad one
  when it's set, and `reply_to` checks again with
  `skate_hub::headers::check_name`/`check_value` and leaves off
  `SERVER_OWNED` ones before writing. Keep both sides in `skate-hub`.
- **Slow readers are cut off by `Counted`**, because hyper has no write
  timeout; without it a client that never reads would hold its
  connection forever.
- **The forwarding headers are security-sensitive.** `forwarded::sender`
  reads them only from a trusted peer, from the right, and never takes
  the scheme from a header. Read the module doc before changing it, and
  see `docs/<minor>/guides/behind-a-proxy.md`.
- **Refusals the server makes itself are always logged**, even when
  `log.requests` is off, because the app never saw the request.
- **`OpenFiles::raise` on macOS** asks for the need rather than an
  unlimited soft limit, which macOS refuses.

## See also

- [`../README.md`](../README.md): the map of all the crates.
- [`../skate-serve/README.md`](../skate-serve/README.md): the server
  that drives this crate.
- [`../skate-hub/README.md`](../skate-hub/README.md): held connections,
  groups and header rules.
- [`../skate-config/README.md`](../skate-config/README.md): the
  settings it's given.
- [`../skate-std/README.md`](../skate-std/README.md): the natives,
  including the `@skate.http` WebSocket and event-stream ones.
- [`../skate-log/README.md`](../skate-log/README.md): the log and
  request references.
- User docs: `docs/<minor>/tools/serve.md`,
  `docs/<minor>/tools/request-lifecycle.md`, `docs/<minor>/tools/reloading.md`,
  `docs/<minor>/tools/skate-toml/server.md`,
  `docs/<minor>/tools/skate-toml/limits.md`,
  `docs/<minor>/tools/skate-toml/websockets.md`,
  `docs/<minor>/tools/skate-toml/event-streams.md`,
  `docs/<minor>/guides/choose-the-workers.md`,
  `docs/<minor>/guides/behind-a-proxy.md` and
  `docs/<minor>/std/http/websocket.md`.
