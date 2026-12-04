# skate-log

The log: one entry per line on standard error, shared by the app's `log`
and the runtime.

## What it's for

The app's `log(level, message)` and the runtime's own lines (a server
starting, a request answered, a failure and its trace) all go through a
`Log`, so they share one format, one minimum level and one lock:

```text
2026-11-09T14:02:59.004Z info    -            listening on 127.0.0.1:8080 (4 workers, production)
2026-11-09T14:03:00.123Z debug   7f3a9c04e1b2 read 3 entries (src/index.sk8:98)
```

Every column but the message has a fixed width, so the message always
starts at column 47 (`cut -c47-` gives the messages alone): the time
(RFC 3339, UTC, milliseconds), the level padded to 7, the request's
reference (12 hex digits, or `-`), then the escaped message and, for the
app's entries, where it was written. A multi-line entry (a trace) repeats
the prefix on every line and indents the rest by two spaces, so `grep
<reference>`, journald, Docker and level filters never separate a trace
from its entry.

It is **not** responsible for:

- deciding what to log or when: the VM (`skate-vm`'s `Vm::log` and its
  `Logging`), the server (`skate-runtime`, `skate-serve`) and `skate run`;
- the `@skate.log` native: `skate-std`'s `src/log.rs`;
- reading `log.minimum_level` and `log.requests` from `skate.toml`:
  `skate-config` (which re-exports `Level`);
- rotating log files: `skate-serve`'s `src/rotate.rs`.

## Place in the system

- **In:** an `Entry` (level, optional `Reference`, message, optional
  position, detail lines).
- **Out:** lines on standard error, or on any writer given to `Log::to`.
- **Depends on:** no workspace crate; `jiff` for the timestamp. It sits at
  the bottom of the graph so anything can log.
- **Called by:** `skate-vm` (`Vm::log`, the `Logging` enum, a fallback
  `stderr_log` from `info` up), `skate-std` (`Level` throughout, `lines`
  in `src/io.rs`, `Entry`/`Log`/`Reference` in `src/postgres.rs`),
  `skate-runtime`, `skate-hub` (`Reference`), `skate-config` (`Level`),
  and the binaries `skate-serve` (`format`, `Reference`), `skate-run`
  and `skate-test` (`escape`, for captured entries). So every program
  that runs Skate code writes through it.

## Important pieces

All in `src/lib.rs`, in order:

1. The crate doc comment: the format, column by column.
2. `Level` (`Debug` < `Info` < `Warning` < `Error`, ordered) and
   `Level::name`, the spelling the log and `skate.toml` share.
3. `Reference`: 12 random hex digits made when a request starts and shown
   on every entry it makes and on a production 500 page. Its comment
   explains the width (collision odds). It isn't a secret.
4. `MESSAGE_BYTES` (8 KiB): a message is cut there, ending
   `…(cut: N bytes)`, so one logged body can't fill the disk.
5. `Entry` with `Entry::new`, `reference` and `detail` builders.
   `position` has no builder: `skate-vm` sets it with struct update
   syntax.
6. `format(time, entry)`: the pure formatter, used directly where a line
   is built for somewhere other than a `Log` (`skate-serve`).
7. `escape`: newline, CR, tab, backslash, C0/C1 controls, bidi controls
   and line separators are escaped, so a message can't forge or hide an
   entry or drive a terminal (CWE-117, CWE-150). Everything else passes
   through, so any script stays readable.
8. `lines()`: the process-wide lock a whole line is written under, shared
   with `@skate.io`'s standard output and error streams.
9. `Log`: `stderr`, `to`, `enabled` (skip building an entry nobody will
   see), `set_minimum` (a reload changes the level while workers write),
   `write` and `line`.

## Change recipes

**Change the line format:** edit `format` and the crate doc comment, then
the unit tests that pin it with hand-written lines. The format is
user-facing: update `docs/0.4/tools/log.md`, which shows it, and add a
`CHANGELOG.md` line. Grep `skate-runtime`'s and `skate-serve`'s tests for
assertions on log lines (`tests/serve.rs` captures a `Log::to` buffer).

**Escape another character:** add it to `escape`'s match and to
`every_character_that_could_break_a_line_or_a_terminal_is_escaped`, and
list it in `escape`'s doc comment.

**Add a level:** add the variant in order, its `name` and `LEVEL_WIDTH` if
it's longer than `warning`; then `skate-std`'s `src/log.rs` mapping,
`Level` in `packages/skate/log.sk8`, `skate-config`'s parsing of
`minimum_level`, the generated `skate.toml` reference (`make docs`) and
`CHANGELOG.md`.

## Testing it

- Unit tests in `src/lib.rs`: `cargo nextest run -p skate-log`. They cover
  the dash for no reference, three-digit milliseconds, the position, trace
  prefixes, escaping, cutting at the limit, a forged line staying inside
  its entry, the minimum level and changing it live, and references.
- The log as a server writes it: `skate-runtime`'s `tests/serve.rs` and
  `skate-serve`'s tests; the app's `log` in `corpus/features/logging`.
- No fuzz target or bench.

## Invariants and gotchas

- **One write per entry, under `lines()` and then the `Log`'s own lock**,
  so entries from different workers and `@skate.io` writes never
  interleave. `Log::write` takes `lines()` first and then its own lock;
  code that needs both should take them in that order.
- **Write at once, never buffer to the request's end:** a request that
  hangs or is killed has still left its lines.
- **A failed write is dropped**, deliberately: a request shouldn't fail
  because the log can't be written. Both mutexes recover from poisoning
  for the same reason.
- **Fixed columns are a contract** (column 47, the reference width); tools
  and users cut on them.
- **Every user-supplied string goes through `escape`**, the position
  included.

## See also

- [`../skate-vm/README.md`](../skate-vm/README.md): `Vm::log` and where a
  run's entries go.
- [`../skate-runtime/README.md`](../skate-runtime/README.md) and
  [`../skate-serve/README.md`](../skate-serve/README.md): the server's
  lines.
- [`../skate-std/README.md`](../skate-std/README.md): the `@skate.log`
  native.
- [`../README.md`](../README.md): the crates map.
- [`docs/0.4/tools/log.md`](../../docs/0.4/tools/log.md),
  [`docs/0.4/tools/skate-toml/log.md`](../../docs/0.4/tools/skate-toml/log.md)
  and [`docs/0.4/std/log.md`](../../docs/0.4/std/log.md).
