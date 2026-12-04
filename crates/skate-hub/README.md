# skate-hub

The connections the server holds open, and the rules for the headers it
sends: shared by the server's I/O threads and its workers.

## What it's for

A Skate server has two kinds of thread (see
[`skate-runtime`](../skate-runtime/README.md)): **I/O threads**, a Tokio
runtime where each connection's task reads frames and writes what's sent
to it, and **workers**, OS threads that run the program's code. A
WebSocket's or event stream's events run on a worker, and the worker
sends to connections that the I/O threads write. Neither side owns the
table of open connections, so it lives here, in a crate both
`skate-runtime` (the I/O side) and `skate-std` (the worker side's
natives) can depend on.

Four things live here, all of them needed by both sides:

- the **hub** of held connections (WebSockets and event streams), each
  with its outbound queue;
- **groups**, named sets of connections, for sending one message to many
  with no run per member;
- the **header rules** a response must keep (`headers`);
- the **host** reader for `Host` and forwarded hosts (`host`).

It is **not** responsible for: reading or writing WebSocket frames or
HTTP (that's `skate-runtime`'s `websocket.rs`, `event_stream.rs`,
`head.rs`, `listen.rs`); the Skate-facing API (`skate-std`'s
`websocket.rs`, `groups.rs`, `event_stream.rs`, `http.rs`); or the
settings (`websockets.*`, `eventStreams.*` in
[`skate-config`](../skate-config/README.md)).

## Place in the system

- **In:** connections opened by the runtime, messages sent by workers,
  header names and values from the program, `Host` text from clients.
- **Out:** queued `Outgoing` messages for the I/O threads to write,
  close requests, counts for `skate serve status`, and verdicts on
  headers and hosts.
- **Depends on:** `skate-log` only, for the `Reference` each connection's
  log entries carry. `tokio` (`sync` only) for `Notify`; `aws-lc-rs` for
  the handshake's SHA-1.
- **Called by:** `skate-runtime` (`lib.rs`, `listen.rs`, `head.rs`,
  `websocket.rs`, `event_stream.rs`), `skate-std` (`websocket.rs`,
  `groups.rs`, `event_stream.rs`, `http.rs`, `html.rs`), `skate-serve`
  (`src/main.rs`, which checks a response's headers against
  `headers::SERVER_OWNED`), and the fuzz targets `host` and
  `websocket_handshake`. No binary depends on it directly.

## Important pieces

1. **`src/lib.rs`, the hub.**
   - `Hub::new(websockets, event_streams)`: one table, with a maximum for
     each `Kind` (`WebSocket`, `EventStream`). `Hub::open` takes a place
     or returns `Refused` (full, or shutting down) and hands back a
     `ConnectionId`; `Hub::remove` gives it up. `Connection` holds the
     `Outbound`, the log `Reference` and the program `version` that
     accepted it.
   - Reload and shutdown: `Hub::retire(version)` returns the connections
     a replaced version accepted, and makes it close any it accepts from
     then on; `Hub::close_all` and `Hub::emptied` drive shutdown. Close
     codes: `RESTART` (1012) for a reloaded version, `OVERFLOW` (1013)
     for a client that fell behind; `fell_behind()` counts the latter
     for `skate serve status`.
   - `Outbound`, a connection's queue. `send` appends and returns at
     once, never waiting for the client; past the queue's `limit` in
     bytes the connection is closed with 1013 rather than dropping
     messages. `take` and `written` are the I/O side's; `close`, `retire`
     (close once it's between events), `between_events` and `end` are the
     lifecycle.
   - `handshake(method, headers)` checks a WebSocket opening handshake
     (RFC 6455 §4.2.1) and `accept_key` makes `Sec-WebSocket-Accept`.
   - `Groups`, behind the `// ---- groups ----` line: names split over
     `SHARDS` (32) locks by hash. `send` appends to every member's queue
     under the group's lock, so every member sees one order; `tally` and
     `count` feed `status`.
2. **`src/event_stream.rs`**: the `text/event-stream` format. `preamble`
   writes a per-stream `retry:` of 1 to 5 seconds (`retry(id)`), so
   browsers don't all reconnect in the same instant after a reload;
   `event` writes a message as `data:` lines; `KEEP_ALIVE` is the comment
   line sent when a stream has been quiet. `Reader` reads it back, for
   `@skate.test`'s client.
3. **`src/headers.rs`**: `check_response_header`, `check_name`,
   `check_value` and `Fault` (with `describe` for the message), and
   `SERVER_OWNED`, the framing headers only the server writes. The
   worker's standard library refuses a bad header when it's set; the
   I/O threads check again before writing.
4. **`src/host.rs`**: `parse_authority` reads `host[:port]` strictly
   (RFC 3986): letters, digits, `-`, `.`, `_`, or a bracketed IPv6
   address, and a port of 1 to 65535 with no sign or leading zero. The
   I/O threads answer 400 for a `Host` that isn't one; the workers check
   the host against `[http] hosts` (421) and build `request.url` from it.

## Change recipes

**Change what a held connection carries** (a new field on
`Connection`): add it in `src/lib.rs`, set it in `Hub::open`'s callers in
`skate-runtime`, and read it where the worker needs it in `skate-std`.
Cover it in `skate-serve/tests/websocket.rs` or `event_stream.rs` (a
real server), and in the corpus case the test file names
(`corpus/features/websocket`, `corpus/features/event_stream`).

**Add a header rule.** Change `src/headers.rs` and its unit tests, which
check the rules against the `http` crate's response builder. Both sides
pick it up. A new server-owned header also goes in `SERVER_OWNED`, and
the user-facing list is in `docs/<minor>/std/http.md`. Add a `CHANGELOG.md`
line.

**Add a counter for `skate serve status`.** Count it here (as
`fell_behind` or `Groups::tally` do), read it in `skate-serve`'s
`src/status.rs` (`count`), and show it in `status::lines`.

## Testing it

- Unit tests: `src/lib.rs` (the queue, closing, retiring, groups),
  `src/headers.rs`, `src/host.rs` and `src/event_stream.rs`. Some are
  `#[tokio::test]`. Run them with `cargo nextest run -p skate-hub`.
- Real servers: `skate-serve`'s `tests/websocket.rs`,
  `tests/event_stream.rs`, `tests/connection_groups.rs`,
  `tests/session_connections.rs` and `tests/client_address.rs`, spoken to
  by the raw client in `skate-serve/tests/client/mod.rs`.
- Without a server, under `@skate.test`'s client:
  `corpus/features/websocket`, `corpus/features/event_stream`,
  `corpus/features/connection_groups`.
- Fuzz: `make fuzz FUZZ=host` (`fuzz/fuzz_targets/host.rs`, round-trips
  `parse_authority`) and `make fuzz FUZZ=websocket_handshake` (checks
  `handshake` and `accept_key` against an independent reading of the
  RFC and a second SHA-1).

## Invariants and gotchas

- **Sending never blocks on a client.** Every send path appends to a
  queue and returns; the only remedy for a slow reader is closing it
  (1013). Don't add a send that waits for the I/O side: a worker would
  wait on a stranger's network.
- **Lock order:** an `Outbound`'s `groups` lock is taken after a group's
  shard lock, never before (the comment on `Outbound::groups`). Taking
  them the other way round can deadlock a send against a member
  leaving.
- **One id space** for both kinds: a `ConnectionId` names one connection
  whatever its kind.
- **Versions:** each connection runs its events on the code of the
  version that accepted it; a reload retires the old version's
  connections (spread out, for event streams) rather than moving them.
- `fell_behind()` is a process-wide static: it counts since the process
  started, across reloads.
- `host` is the first thing that reads a stranger's `Host`, before any
  other check: keep it strict, and keep the fuzz target's round-trip
  property true.

## See also

- [`skate-runtime`](../skate-runtime/README.md),
  [`skate-std`](../skate-std/README.md),
  [`skate-serve`](../skate-serve/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/std/http/websocket.md`, `docs/<minor>/std/http/groups.md`,
  `docs/<minor>/std/http.md` (event streams, headers),
  `docs/<minor>/tools/request-lifecycle.md`, and the generated
  `docs/<minor>/tools/skate-toml/websockets.md` and `event-streams.md`.
