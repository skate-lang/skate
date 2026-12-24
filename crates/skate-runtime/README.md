# skate-runtime

The web runtime: the HTTP server that `skate serve` uses. It listens on
a TCP address or a Unix socket. It reads each request in full, queues it
for a pool of worker threads, and writes the response. When a response
asks for it, the runtime also holds a WebSocket or event-stream
connection open on its I/O threads.

## What it's for

This crate manages sockets and threads, and knows nothing about the
Skate language. It passes each fully read [`Request`](src/lib.rs) to a
[`Handler`](src/lib.rs) on a worker thread and writes back the
[`Response`](src/lib.rs) the handler sends; the caller decides what the
handler does with the request (load a program, run `onRequest` on a VM).
The crate also enforces the limits that protect the server from its
clients: the form of a request's head, body sizes, slow uploads, slow
readers, the queue's capacity and wait, and the number of connections
held open.

It is **not** responsible for:

- **The standard library's natives.** Older notes say that this crate
  holds the "native standard library", but it doesn't. Every Rust body
  of a `=> native` declaration is in `skate-std`, and this crate depends
  on neither `skate-std` nor `skate-vm`.
- **Running a program.** `skate-serve` implements `Handler` for its
  `Program` (`crates/skate-serve/src/main.rs`), which runs requests on
  a VM, and handles reloads, the daemon, status, and log rotation.
- **The table of held connections.** `skate-hub` owns the `Hub` (each
  held connection's outbound queue), `Groups`, the WebSocket handshake
  rules (`handshake`, `accept_key`), the rules for response headers
  (`skate_hub::headers`) and the `Host` parser (`skate_hub::host`),
  because both the I/O threads here and the workers in `skate-std`
  need them.
- **Reading `skate.toml`.** `skate-config` parses the profile into the
  `ServerSettings`, `WebSocketSettings`, `EventStreamSettings`, and
  `Proxies` this crate is given.

## Place in the system

The language pipeline (parse in `skate-syntax`, check and lower in
`skate-semantics`, emit bytecode in `skate-compile`, execute in
`skate-program`/`skate-vm`) produces a program. In web mode, this crate
carries requests to that program and its responses back.

- **In:** a `Settings` (the profile's server settings and limits, a
  `Clock`, the server's `skate_log::Log`), a `Current` holding the
  `Handler`, a shutdown future, and a `ready` callback.
- **Out:** HTTP responses to clients; `Request`s, `Event`s and `Task`
  work given to the handler on worker threads; log lines for every
  request the server refuses itself; `Counts` for `skate serve status`.

Workspace dependencies:

- `skate-config`: the settings types it's given (`ServerSettings`,
  `Address`, `Workers`, `Proxies`, `UPLOAD_GRACE`, `show_duration`).
- `skate-hub`: the held connections, shared with the workers.
- `skate-log`: the server's own log lines, and the request `Reference`
  every entry carries.
- `skate-diagnostics`: the E0735 diagnostic, which `OpenFiles::refusal`
  builds.

Callers:

- `skate-serve` (the `skate-serve` binary, run as `skate serve`): the
  only production caller. It binds with `bind`, serves with `serve_on`,
  implements `Handler`, calls `Current::replace` and
  `Current::close_version` on reload (`src/reload.rs`), reads
  `Current::counts` for status (`src/status.rs`), and uses
  `forwarded::sender`, `open_files`, `websocket::summary`, and
  `event_stream::summary`.
- `skate-explain` (dev-dependency only): `tests/error_index.rs` runs
  E0735's examples through `open_files` and `OpenFiles::refusal`.

## Important pieces

Read them in this order.

1. **`src/lib.rs`**: the crate doc is the best short summary of the
   threading model. Then the public types:
   - `Request`, `Response` (`Response::own`, `Response::text`,
     `Response::hold`), `Hold`, and `Held`.
   - `Handler`: `handle` is the only required method; `event`, `run`,
     `settle`, `version`, and `logs_requests` have defaults, so a test
     handler can be only a few lines.
   - `Reply` and `EventReply`: only the first `send` counts. If a
     `Reply` is dropped before it's sent, the answer is a 500. If an
     `EventReply` is dropped before it's sent, that's a failure (the
     connection closes with 1011).
   - `Event`, `EventKind`, and `Outcome`: what a held connection's
     handler receives and returns.
   - `Task`: work that the program asked for and that isn't a request
     (such as a timer that falls due). It always runs on the handler
     that made it.
   - `Current`: the replaceable handler. `replace` changes it (requests
     already running finish on the old one), and `submit` queues a
     `Task`. `close_version` returns a `Closing`, which closes
     connections with 1012 over the period `SPREAD`. `counts` returns
     `Counts`.
   - `Settings`, `GRACE`, and `SPREAD`.
2. **`src/listen.rs`**: the I/O side. `bind` makes the socket without
   starting a thread; `serve_on` builds the tokio runtime (`io_threads`:
   half the maximum workers, at least two), starts the `Pool`, creates
   the `Hub`, listens, and runs `accept`. Then follow one request:
   `connection` (hyper's HTTP/1 connection over a `Counted` stream),
   `respond` (the head check, the body read, queueing, waiting for the
   answer, replacing a stuck worker), `receive` (reading the body under
   `limits.body`, `limits.bodies`, and `minimumUploadPerSecond`),
   `accept_websocket`, and `accept_event_stream` (which pass on a
   connection to be held), and `reply_to`/`build` (the last check of
   response headers before writing).
3. **`src/head.rs`**: `check_head`, the fixed limits on a request's
   head (`HEAD`, `HEADERS`, `TARGET`, `SEGMENTS`) and the
   escapes and `Host` it accepts. There are no settings for these.
4. **`src/pool.rs`**: the worker pool. `Pool::start`, `submit`,
   `submit_event`, `submit_task`, `grow` (a worker is added when more
   work waits than workers are idle), `replace_stuck`, the `work` loop
   (which also calls `settle` on a reload, and stops idle workers above
   the minimum after `IDLE`), `run` (which skips a request whose client
   has gone, and answers 503 to one that waited past
   `server.queue.wait`), and `shutdown`.
5. **`src/bodies.rs`**: `Bodies` and `Reserved`, the `limits.bodies`
   budget that the bodies of all current requests share.
6. **`src/websocket.rs`**: the task that holds an accepted WebSocket:
   reading frames with `tungstenite`'s framing, pings, the close codes
   listed in the module doc, and the log lines. `FRAMING`, `CONTROLS`,
   `CLOSE_WAIT`, and `IDLE` are its fixed limits; `summary` is the line
   `skate serve` prints about the profile's WebSocket settings.
7. **`src/event_stream.rs`**: the same for a server-sent event stream.
   `Feed` supplies the stream's body, `HEADERS` are the headers that
   every stream gets, and `summary` is its startup line.
8. **`src/forwarded.rs`**: `Peer`, `Sender`, and `sender`: who sent a
   request. `sender` reads `x-forwarded-for` or `forwarded` from the
   right, past the trusted proxies. The module doc explains why it never
   trusts the leftmost entry or `x-forwarded-proto`.
9. **`src/open_files.rs`**: `open_files`, `OpenFiles::need`,
   `OpenFiles::raise` (raising `RLIMIT_NOFILE` on Unix), and
   `OpenFiles::refusal` (E0735).
10. **`src/clock.rs`**: `Clock` (`System` or `Manual`) and
    `ManualClock`. Held connections' timers use this clock, so tests can
    move time by hand.

## Change recipes

### Add a server setting the runtime reads

1. Add the field to the settings type in
   `crates/skate-config/src/lib.rs` (`ServerSettings`,
   `ConnectionSettings`, `WebSocketSettings`, `EventStreamSettings`, or
   the limits), parse it there, and describe the key in
   `crates/skate-config/src/schema.rs`.
2. If it isn't part of one of those structs, add it to `Settings` in
   `src/lib.rs`, and fill it in where `skate-serve` builds `Settings`
   (`run` in `crates/skate-serve/src/main.rs`).
3. Read it in `src/listen.rs`, `src/pool.rs`, or the held-connection
   task that needs it. If it changes how many files the server holds
   open, update `OpenFiles` in `src/open_files.rs` and
   `crates/skate-diagnostics/codes/E0735.md`.
4. Test it in `tests/serve.rs` (or `tests/websocket.rs` /
   `tests/event_stream.rs`) with a hand-written expectation, and in
   `crates/skate-serve/tests/` if it affects a real server.
5. Document the key under `docs/<minor>/tools/skate-toml/` (`server.md`,
   `limits.md`, `websockets.md`, or `event-streams.md`) and add a line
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
   the change affects what's sent, grouped, or retired, it probably
   belongs in `skate-hub` instead.
2. Add a case to `tests/websocket.rs` or `tests/event_stream.rs`, which
   send and read the protocol byte by byte with a raw client, and
   control timers with `ManualClock`.
3. The Skate functions (`@skate.http`'s, for WebSockets and event
   streams) are in `skate-std` and `packages/skate/`. Their cases are
   `corpus/features/websocket` and `corpus/features/event_stream`, and
   the real-server tests are `crates/skate-serve/tests/websocket.rs` and
   `crates/skate-serve/tests/event_stream.rs`. If behaviour that a
   program can see changes, update those, and the pages under
   `docs/<minor>/std/http/`.

### Add a new kind of work for the workers

In most cases, use `Task`. The handler puts what it needs in the task's
`Box<dyn Any + Send>`, and gets it back in `Handler::run`. So a new kind
of background run needs no change here, as timers didn't. Add a `Work`
variant in `src/pool.rs` only if the work needs the I/O side to wait on
an answer, as requests and events do.

## Testing it

```sh
cargo nextest run -p skate-runtime
cargo nextest run -p skate-runtime --test websocket
```

- `tests/serve.rs`: an in-process server with a handler that answers
  after a pause. It covers concurrency, the queue's 503s, limits, Unix
  sockets, and shutdown.
- `tests/websocket.rs`: WebSockets held by the runtime, with a test
  handler that echoes on `/ws` and a raw frame-by-frame client.
- `tests/event_stream.rs`: event streams read byte by byte from a test
  handler's `/stream`.
- `tests/body_memory.rs`: the resident memory used while a large body
  arrives, read with `ps`. If the test fails, memory did pass the limit.
  If it passes, memory may still have passed the limit for a moment,
  because a sample can miss a peak.
- Unit tests in `src/head.rs`, `src/forwarded.rs`, `src/bodies.rs`,
  `src/open_files.rs`, `src/websocket.rs`, `src/event_stream.rs`, and
  `src/listen.rs`.

This crate's tests read no `corpus/` folder. The shared corpus tests the
runtime only through `skate-serve`'s tests. There are no snapshot tests
here, so `make bless` changes nothing in this crate. No test of this
crate is in `.config/nextest.toml`'s run-alone list. The fuzz target
`fuzz/fuzz_targets/websocket_handshake.rs` tests `skate_hub::handshake`
and `accept_key`, which this crate re-exports from `websocket`.
`fuzz/fuzz_targets/host.rs` covers the `Host` parsing that `check_head`
uses. There are no benches.

The tests bind real sockets and use real time for requests (only held
connections' timers use the `Clock`), so a test that waits on a deadline
should allow extra time.

## Invariants and gotchas

- **Of a request's values, only the request and the response cross
  threads** (`src/lib.rs`'s crate doc). The VM runs entirely on one
  worker; don't put VM values in `Held` or a `Task` for another thread
  to read.
- **A request runs on one handler from start to end.** A worker loads
  `Current`'s handler when it starts a request; `replace` only affects
  requests started afterwards. A held connection's events run on the
  handler that accepted it (`Reply::send` captures it), and a `Task` on
  the handler it was made with, so an old version stays alive until
  its last request, event, and task have finished.
- **`Settings::time` is the maximum, not the default.** A request may
  raise its own limit with `setLimits`, and the I/O threads can't see
  that. So they wait `queue.wait + time + GRACE`, then answer 500 and
  replace the worker (`respond` in `src/listen.rs`). The stuck worker
  keeps running until its native returns. When the number of stuck
  workers reaches the pool's maximum, `replace_stuck` replaces no more.
- **The worker stack is 16 MiB** (`STACK` in `src/pool.rs`), because
  the VM's interpreter loop nests when a native calls back into Skate.
- **Bind before threads.** `bind` starts no thread, so the daemon can
  fork afterwards. The socket starts to listen inside `serve_on`, after
  the shutdown future (the signal handlers) exists. Until then a
  connection is refused, because a signal would kill the process that
  accepted it.
- **Held connections give back their connection slot.**
  `server.connections.maximum` counts HTTP connections only; WebSockets
  and event streams have their own maxima, and `OpenFiles::need` adds
  all three. If you change how one is counted, change `need` too, or
  E0735's numbers will be wrong.
- **Response headers are checked twice**: the workers refuse a bad one
  when it's set. Before writing, `reply_to` checks again with
  `skate_hub::headers::check_name`/`check_value`, and omits
  `SERVER_OWNED` ones. Keep both sides in `skate-hub`.
- **`Counted` disconnects slow readers**, because hyper has no write
  timeout. Without it, a client that never reads would hold its
  connection forever.
- **The forwarding headers are security-sensitive.** `forwarded::sender`
  reads them only from a trusted peer, from the right, and never takes
  the scheme from a header. Read the module doc before changing it, and
  see `docs/<minor>/guides/behind-a-proxy.md`.
- **Refusals the server makes itself are always logged**, even when
  `log.requests` is off, because the app never saw the request.
- **`OpenFiles::raise` on macOS** asks for the number of files needed,
  because macOS refuses an unlimited soft limit.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-serve/README.md`](../skate-serve/README.md): the server
  that uses this crate.
- [`../skate-hub/README.md`](../skate-hub/README.md): held connections,
  groups, and header rules.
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
  `docs/<minor>/guides/behind-a-proxy.md`, and
  `docs/<minor>/std/http/websocket.md`.
