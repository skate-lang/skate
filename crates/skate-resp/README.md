# skate-resp

RESP3, Redis's protocol. This crate encodes commands and decodes
replies. It doesn't trust the replies, so it limits their size, depth,
and memory.

## What it's for

`@skate.redis`, `Channel`, and Redis-backed locks and rate limits use this
codec. A command goes out as an array of bulk strings (`encode`); a reply
comes back as one of RESP3's types (`Frame`), read by an incremental
`Decoder`. Neither direction knows about sockets. The caller gives the
decoder each piece that the connection reads, and the decoder remembers
its position between pieces.

The reply comes from a server that the program doesn't control, so the
decoder doesn't trust its bytes:

- it never allocates memory for a length that the bytes declare, only
  for data that has arrived;
- it stops a reply at a byte limit that the caller sets, and refuses a
  longer declared length before it reads any of that data;
- it nests at most `MAX_DEPTH` (64) aggregates, without recursion;
- before every allocation, it asks the caller whether the memory is
  available (the `room` callback);
- anything unexpected is a `Failure`, never a panic.

It is **not** responsible for:

- connections, TLS, pooling, deadlines, `HELLO`/`AUTH`/`SELECT`, pipelines,
  and transactions: `skate-std`'s `src/redis/connection.rs` and
  `src/redis.rs`;
- turning a `Frame` into a Skate value: `skate-std`'s `src/redis/reply.rs`;
- pub/sub subscriptions and locks: `skate-std`'s `src/channel/subscriber.rs`
  and `src/redis/lock.rs`;
- the Skate API and its docs: `packages/skate/redis.sk8`,
  `packages/skate/channel.sk8`.

## Place in the system

- **In (encode):** a slice of arguments, any bytes each. **Out:** bytes
  appended to a buffer; several commands in one buffer are a pipeline.
- **In (decode):** the bytes that arrived since the last call, and a
  `room` callback. **Out:** `Progress::NeedMore`, or
  `Progress::Frame { frame, consumed }`, or a `Failure`.
- **Depends on:** nothing, inside or outside the workspace.
- **Called by:**
  - `skate-std` (`src/redis.rs`, `src/redis/connection.rs`,
    `src/redis/lock.rs`, `src/redis/reply.rs`,
    `src/channel/subscriber.rs`), so it reaches `skate run`, `skate serve`,
    and `skate test` through `skate-std`;
  - tests only: `skate-serve`'s `tests/channels.rs` (publishing from
    outside the program) and `skate-test`'s `tests/redis.rs` (a scripted
    listener that reads the client's commands with this decoder);
  - the `resp_decode`, `resp_split`, and `resp_round_trip` fuzz targets.

## Important pieces

All in `src/lib.rs`, in reading order:

1. `encode` and `header`: the whole encoder, about twelve lines.
2. `Frame`: the reply types. Attributes (`|`) aren't a variant: the
   decoder reads them, applies every limit to them, and drops them.
   RESP2's nulls and RESP3's `_` are both `Frame::Null`. `Double` keeps
   its text with its value, so `-0` isn't `0`, and equality compares
   bits.
3. `Progress` and `Failure<E>`: `Protocol(reason)` (with the byte's
   offset), `TooLarge(limit)`, and `Room(E)`, the caller's own error from
   the `room` callback.
4. `Decoder` and its private state machine: `State` (waiting for a type
   byte, reading a number, a text line, a payload, the payload's CR LF),
   with `Open` as the explicit stack of aggregates being filled (`List`,
   `Map`, `Attribute`). Because of this stack, a reply's depth never
   uses Rust's call stack (`depth_doesnt_reach_the_stack`).
5. `Decoder::new(max_reply_bytes)`, `Decoder::together(on)` (count a
   pipeline's replies against one limit), and `Decoder::decode(input,
   room)`.
6. `reserve`: the only place where collections grow. It asks `room`
   first, then doubles the size, but never past what the declared count
   needs. `Aggregate::least_bytes` refuses a count whose smallest
   possible encoding couldn't fit the remaining limit.

## Change recipes

**Read a new reply type** (or a part of RESP3 now refused, such as
streamed strings):

1. Add the type byte's handling in `Decoder` (a `Texted`, `Payload`, or
   `Aggregate` variant with its `name`), and a `Frame` variant if it
   carries a value.
2. Add tests in `src/tests.rs`: reading it whole, and refusing its
   malformed forms. Add it to `samples()`, so that the tests also read
   it cut short at any point, and one byte at a time.
3. Map the new `Frame` in `skate-std`'s `src/redis/reply.rs` (and any
   other `match` on `Frame` there, in `src/redis/lock.rs` and
   `src/channel/subscriber.rs`); the compiler will list them.
4. Cover it in `corpus/features/redis_*` or `corpus/redis/client` if it
   reaches Skate values, and add a `CHANGELOG.md` line if users can see it.

**Change a limit's behaviour:** the limit belongs to the caller
(`maxReplyBytes` on a `Redis`, default 8 MiB, passed in by
`src/redis/connection.rs`); this crate only enforces it. Test the exact
limit, as in `a_reply_may_be_exactly_its_limit_and_no_longer`.

## Testing it

- Unit tests: `src/tests.rs`, included from `lib.rs`.
  `cargo nextest run -p skate-resp`.
- The tests that matter most for safety:
  `never_allocates_from_a_declared_length`,
  `asks_for_room_before_each_allocation_and_no_more_than_it_holds`,
  `nests_64_deep_and_no_deeper`, `a_reply_cut_short_anywhere_needs_more`,
  and `a_reply_a_byte_at_a_time_reads_as_it_does_whole`.
- Against a real server: `skate-test`'s `tests/redis.rs` runs
  `corpus/redis/client` and the Redis `corpus/features` cases on a
  throwaway `redis-server` (see that file's header for
  `SKATE_TEST_REDIS_BIN`, `SKATE_TEST_REDIS_URL`, and
  `SKATE_TEST_REDIS=required`); without a server, those tests are
  skipped and say so.
- Fuzzing: `fuzz/fuzz_targets/resp_decode.rs` (any bytes as a run of
  replies, room asked in proportion to bytes read), `resp_split.rs`
  (whole, in two pieces, and a byte at a time must give the same result),
  and `resp_round_trip.rs` (encode then decode under the exact limit).
  `make fuzz FUZZ=resp_decode`; `-malloc_limit_mb=64` in the Makefile
  catches an allocation that didn't ask `room`.

## Invariants and gotchas

- **After any `Failure` the decoder refuses everything**, because the
  stream is at an unknown point. The caller must drop the connection.
- **Pass only new bytes.** `decode` keeps partial state; if you give it
  bytes that it has already read, the stream is corrupted. Bytes after
  `consumed` belong to the next reply and must be passed again on the
  next call.
- **Every allocation goes through `reserve` and `room`.** The fuzzers
  and `skate-std`'s run limits rely on this memory accounting. A
  `Vec::push` that grows without asking breaks it.
- **No recursion:** keep nesting on the `open` stack.
- One decoder per connection; `together(true)` must be turned off again
  after a pipeline, or later replies share its limit.

## See also

- [`../skate-std/README.md`](../skate-std/README.md): the Redis client
  over this codec.
- [`../README.md`](../README.md): the crates overview.
- `docs/<minor>/std/redis.md` and
  `docs/<minor>/std/channel.md`.
