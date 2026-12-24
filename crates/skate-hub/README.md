# skate-hub

The connections that the server holds open, and the rules for the
headers that it sends. The server's I/O threads and its workers share
this crate.

## What it's for

A Skate server has two kinds of thread (see
[`skate-runtime`](../skate-runtime/README.md)): **I/O threads**, a Tokio
runtime where each connection's task reads frames and writes what's sent
to it, and **workers**, OS threads that run the program's code. A worker
runs the events of a WebSocket or an event stream, and queues messages
that the I/O threads write to the connections. Both sides need the table
of open connections, so it's in this crate. Both `skate-runtime` (the
I/O side) and `skate-std` (the worker side's natives) can depend on it.

The crate holds four things that both sides need:

- the **hub** of held connections (WebSockets and event streams), each
  with its outbound queue;
- **groups**, named sets of connections, for sending one message to many
  connections, with no run for each member;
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
  close requests, counts for `skate serve status`, and whether a header
  or a host is valid.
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
     and returns a `ConnectionId`, or returns `Refused` (full, or
     shutting down). `Hub::remove` frees the place. `Connection` holds
     the `Outbound`, the log `Reference` and the program `version` that
     accepted it.
   - Reload and shutdown: `Hub::retire(version)` returns the connections
     that a replaced version accepted, and closes any that the version
     accepts later. Shutdown uses `Hub::close_all` and `Hub::emptied`.
     Close codes: `RESTART` (1012) for a reloaded version, `OVERFLOW`
     (1013) for a client that fell behind; `fell_behind()` counts the
     latter for `skate serve status`.
   - `Outbound`, a connection's queue. `send` appends and returns at
     once, and never waits for the client. If the queue passes its
     `limit` in bytes, the connection is closed with 1013, and no message
     is silently dropped. The I/O side uses `take` and `written`.
     `close`, `retire` (close when it's between events),
     `between_events`, and `end` control the connection's life.
   - `handshake(method, headers)` checks a WebSocket opening handshake
     (RFC 6455 §4.2.1) and `accept_key` makes `Sec-WebSocket-Accept`.
   - `Groups`, behind the `// ---- groups ----` line: names are divided
     by hash over `SHARDS` (32) locks. `send` appends to every member's
     queue while it holds the group's lock, so every member gets
     messages in the same order. `status` uses `tally` and `count`.
2. **`src/event_stream.rs`**: the `text/event-stream` format. `preamble`
   writes a per-stream `retry:` of 1 to 5 seconds (`retry(id)`), so that
   browsers don't all reconnect at the same moment after a reload;
   `event` writes a message as `data:` lines; `KEEP_ALIVE` is the comment
   line sent when a stream has been quiet. `Reader` reads it back, for
   `@skate.test`'s client.
3. **`src/headers.rs`**: `check_response_header`, `check_name`,
   `check_value`, and `Fault` (with `describe` for the message), and
   `SERVER_OWNED`, the framing headers only the server writes. The
   standard library refuses a bad header when the program sets it, and
   the I/O threads check again before they write it.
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
then apply it. A new server-owned header also goes in `SERVER_OWNED`, and
the user-facing list is in `docs/<minor>/std/http.md`. Add a `CHANGELOG.md`
line.

**Add a counter for `skate serve status`.** Count it here (as
`fell_behind` or `Groups::tally` do), read it in `skate-serve`'s
`src/status.rs` (`count`), and show it in `status::lines`.

## Testing it

- Unit tests: `src/lib.rs` (the queue, closing, retiring, groups),
  `src/headers.rs`, `src/host.rs`, and `src/event_stream.rs`. Some are
  `#[tokio::test]`. Run them with `cargo nextest run -p skate-hub`.
- Real servers: `skate-serve`'s `tests/websocket.rs`,
  `tests/event_stream.rs`, `tests/connection_groups.rs`,
  `tests/session_connections.rs`, and `tests/client_address.rs`. They use
  the raw client in `skate-serve/tests/client/mod.rs`.
- Without a server, under `@skate.test`'s client:
  `corpus/features/websocket`, `corpus/features/event_stream`,
  `corpus/features/connection_groups`.
- Fuzz: `make fuzz FUZZ=host` (`fuzz/fuzz_targets/host.rs`, round-trips
  `parse_authority`) and `make fuzz FUZZ=websocket_handshake` (checks
  `handshake` and `accept_key` against an independent reading of the
  RFC and a second SHA-1).

## Invariants and gotchas

- **Sending never blocks on a client.** Every send appends to a queue
  and returns. If a client reads too slowly, the hub closes its
  connection (1013). Don't add a send that waits for the I/O side,
  because a worker would then wait for a client's network.
- **Lock order:** an `Outbound`'s `groups` lock is taken after a group's
  shard lock, never before (the comment on `Outbound::groups`). In the
  other order, a send and a member that leaves at the same time can
  deadlock.
- **One id space** for both kinds: a `ConnectionId` names one connection
  whatever its kind.
- **Versions:** each connection runs its events on the code of the
  version that accepted it; a reload retires the old version's
  connections (over a period of time, for event streams) and doesn't
  move them.
- `fell_behind()` is a process-wide static: it counts since the process
  started, across reloads.
- `host` reads the client's `Host` before any other check. Keep it
  strict, and keep the fuzz target's round-trip property true.

## See also

- [`skate-runtime`](../skate-runtime/README.md),
  [`skate-std`](../skate-std/README.md),
  [`skate-serve`](../skate-serve/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/std/http/websocket.md`, `docs/<minor>/std/http/groups.md`,
  `docs/<minor>/std/http.md` (event streams, headers),
  `docs/<minor>/tools/request-lifecycle.md`, and the generated
  `docs/<minor>/tools/skate-toml/websockets.md` and `event-streams.md`.
