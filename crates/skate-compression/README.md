# skate-compression

gzip and zstd for the standard library's `@skate.compression`. This crate
compresses, and decompresses under a size limit, with Skate's own error
messages.

## What it's for

The crate has one function for each direction, `compress` and `decompress`.
Both work on whole byte slices. The input of `decompress` can't be trusted,
so there's always a limit on the size of its output. Skate describes every
failure in its own words, not the libraries' (`the zstd data is cut short:
it ends partway through a frame`). The crate's doc comment names `skate
build` (pre-compressed static files) and the HTTP client as later users.

It is **not** responsible for:

- the Skate-facing natives, argument reading, and traps: `skate-std`'s
  `src/compression.rs`;
- the `@skate.compression` declarations and their docs:
  `packages/skate/compression.sk8`;
- compressing rotated server logs: `skate-serve`'s `src/rotate.rs` calls
  `flate2` directly;
- the HTTP client's `content-encoding`: `ureq`'s own `gzip` feature, in
  `skate-std`'s `src/client.rs`.

## Place in the system

- **In:** bytes, a `Format`, a `Level` or a byte limit, and `Limits` (the
  memory the run may still use, and its deadline).
- **Out:** bytes, or a `Failure` / `Stopped` that says why not.
- **Depends on:** no workspace crate. It knows nothing about the VM, so
  the caller passes the limits in. External crates are `flate2` (on
  `miniz_oxide`, no `unsafe`) and `zstd` (the reference C libzstd, no
  legacy formats or threads).
- **Called by:** `skate-std` (`src/compression.rs`, the natives
  `@skate.compression.compress` and `@skate.compression.decompress`), and
  the `decompress` and `round_trip` fuzz targets in `fuzz/`. No binary
  uses it directly: `skate run`, `skate serve`, and `skate test` use it
  through `skate-std`.

## Important pieces

Everything is in `src/lib.rs`; read it top to bottom.

1. `Format` and `Level`, with `from_name`: the values Skate code writes
   (`'gzip'`, `'zstd'`; `'fastest'`, `'balanced'`, `'smallest'`). `Level`
   maps to gzip 1/6/9 and zstd 1/3/19.
2. `Limits` (`room`, `deadline`) and `Limits::none()`, for callers whose
   input is trusted.
3. `compress_room` and `decompress_room`: estimates of the memory needed
   beyond the input and output. The caller asks the VM for it *before*
   the call, because the run's allocator doesn't count libzstd's working
   memory.
4. `compress`: deterministic output (gzip with no file name, zero time,
   OS 255; zstd with checksum and content size), fed in `CHUNK`s, so
   that the deadline is checked between them. If an in-memory encoder
   fails, `compress` panics (`unexpected`), because that would be a
   library bug.
5. `decompress`: checks the magic bytes first (`not_this_format` names the
   other format when the bytes are in it), then `gunzip` (every member) or
   `unzstd` (finds every frame first, so it can report data after the last
   frame), both through `Output::read_from`, which checks the deadline,
   the `max_bytes` limit and the room before every chunk.
6. `Failure`: `Damaged` and `TooLarge` are the Skate `DecompressError`
   values `'damaged'` and `'tooLarge'`; `NoRoom` and `OutOfTime` make the
   caller trap.
7. `damaged`: turns a decoder's `io::Error` into a sentence. It matches on
   the library's message text (`checksum`, `too much memory`), so a library
   upgrade can change which sentence appears. The tests check each one.

## Change recipes

**Add a format** (say, brotli):

1. Add the variant to `Format`, with `from_name`, `name`, and `magic`, and
   a branch in `compress`, `decompress`, `compress_room`, and
   `decompress_room`; keep reading under `Output::read_from`.
2. Add tests in `src/tests.rs` beside the existing ones (round trip, the
   exact limit, a decompression bomb that stops at the limit, data cut
   short, the wrong format).
3. Extend `CompressionFormat` in `packages/skate/compression.sk8` and its
   doc comment; `skate-std`'s `src/compression.rs` needs no change unless
   the format takes new arguments.
4. Add the case to `corpus/features/compression` (with a hand-written
   `expect:`), and a reject under its `rejects/` if a name is refused.
5. Add the format to the `decompress` and `round_trip` fuzz targets.
6. Regenerate the std page with `make docs`
   (`docs/<minor>/std/compression.md` is written from the `.sk8` file's doc
   comments) and add a `CHANGELOG.md` line.

**Change a failure message:** edit `damaged`, `not_this_format`,
`trailing`, or the `TooLarge` text, then the assertion in `src/tests.rs`
that checks it, and any `expect:` in `corpus/features/compression` or
`corpus/features/compressed_bodies` that shows it.

## Testing it

- Unit tests: `src/tests.rs` (included from `lib.rs`). They read data
  written by the `gzip` and `zstd` command-line tools as hex fixtures, so
  they don't need the tools installed.
- `cargo nextest run -p skate-compression`.
- End to end: `corpus/features/compression` (with `rejects/`) and
  `corpus/features/compressed_bodies`, run by `skate-conformance` at every
  stage.
- Fuzzing: `fuzz/fuzz_targets/decompress.rs` (any bytes, both formats, which
  must never panic or produce more than the limit) and
  `fuzz/fuzz_targets/round_trip.rs`. `make fuzz FUZZ=decompress` runs one;
  the Makefile's comment explains why libzstd is built with the fuzzer's
  `CFLAGS` and why `-malloc_limit_mb=64` catches a decompression bomb.

## Invariants and gotchas

- **A native isn't interrupted.** The deadline and the memory limit are
  checked only between 64 KiB chunks (`CHUNK`). If you add a loop, split
  its work into chunks in the same way.
- **zstd's window is capped at 8 MiB** (`ZSTD_WINDOW_LOG`, the RFC 9659
  figure). A frame header can ask for a very large window before the
  frame produces any output. The cap refuses such a frame before any
  memory is allocated. `compress` limits `'smallest'` to the same
  window, so that `decompress` can read what it writes.
- **`NoRoom` is not `TooLarge`.** Output over `max_bytes`, the caller's
  limit, is a `DecompressError`. Output over the memory the run has left
  is a trap.
- **Deterministic output** matters: callers rely on it
  (`equal_input_gives_equal_output`). Don't add timestamps or names to the
  gzip header.

## See also

- [`../skate-std/README.md`](../skate-std/README.md): the natives over this
  crate.
- [`../README.md`](../README.md): the crates overview.
- `docs/<minor>/std/compression.md`: what
  `@skate.compression` promises users.
