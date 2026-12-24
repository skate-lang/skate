# @skate.compression

```sk8
import @skate.compression [
    CompressionFormat,
    CompressionLevel,
    compress,
    DecompressError,
    decompress,
];
```

Needs no [permissions](../tools/permissions.md).

Compression: make bytes smaller and read them back, with two
functions. Every call names the format.
`import @skate.compression [compress, decompress];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`CompressionFormat`](#CompressionFormat) · [`CompressionLevel`](#CompressionLevel) · [`DecompressError`](#DecompressError) · [`compress`](#compress) · [`decompress`](#decompress)

It can't read or write archives (zip, tar), work on data too large
to hold in memory, or tell which format some bytes are in.

## Recipes {#recipes}

#### Compression {#compression}

```sk8
constant pack = (report: string): Result<string, Error> => {
    constant packed = compress(bytes(report), 'zstd'); // store it, send it
    return ok(try string(try decompress(packed, 'zstd')));
};
```

- **The format has no default**, as `hash`'s algorithm has none:
  someone else reads the compressed bytes, so the format is a
  contract. **Skate never guesses it from the bytes either.** The
  format arrives beside them (in a header, a file name, or a
  column). Skate uses the first bytes only to say what went wrong.
- **The level is a word, not a number**, because a number means
  something different in each format.
- **[`decompress`](#decompress) always has a limit**, 8 MiB unless the call sets
  another, because a few kilobytes can decompress to gigabytes.
  There's no "unlimited". Data larger than the request's memory
  stops the request, as any other value would.
- **Compression needs no permission**: a package that uses it stays
  pure.
- **(later):** streaming, with `@skate.io`; `'brotli'`, with
  pre-compressed static files; compressing a response for the client
  that asked (`Accept-Encoding`); `'zlib'` and raw deflate; and zstd
  in the HTTP client.

## Types {#types}

### CompressionFormat {#CompressionFormat}

```sk8
type CompressionFormat = 'gzip' | 'zstd'
```

The formats. Everything reads `'gzip'`: browsers, `gunzip`, and
every HTTP client. `'zstd'` is smaller and several times faster.
Choose it when Skate reads the bytes back itself.

### CompressionLevel {#CompressionLevel}

```sk8
type CompressionLevel = 'fastest' | 'balanced' | 'smallest'
```

The balance that [`compress`](#compress) makes between speed and size.
`'fastest'` and `'balanced'` suit work done for each request.
`'smallest'` is for bytes made once and read many times: it can be a
hundred times slower than `'fastest'`.

## Functions and constants {#functions-and-constants}

### compress {#compress}

```sk8
constant compress = (data: bytes, format: CompressionFormat, level: CompressionLevel = 'balanced'): bytes
```

`data` compressed in `format`, complete: a gzip file as `gzip`
writes one, or a zstd frame with a checksum. It can't fail.

gzip is written with no file name and a zero time, so equal input
gives equal output within a release. Another release of Skate may
write different bytes for the same call, so compare the decompressed
data, never the compressed bytes.

### decompress {#decompress}

```sk8
constant decompress = (data: bytes, format: CompressionFormat, maxBytes: integer = 8_388_608): Result<bytes, DecompressError>
```

The original data, from the compressed bytes in `data`, which must
be `format` from the first byte to the last. A few kilobytes can
decompress to gigabytes, so this stops at `maxBytes` (8 MiB unless
the call sets another). More than that is a `'tooLarge'` failure,
and nothing is cut short. If you expect larger data, pass a larger
`maxBytes`. A negative one panics.

Several gzip members or zstd frames, one after another, are read as
one, as `gunzip` and `zstd -d` read them. A zstd frame that asks for
a window past 8 MiB (made with `zstd --long` or `--ultra`) is
refused before the memory is taken.

## Errors {#errors}

### DecompressError {#DecompressError}

```sk8
type DecompressError extends Error = {
    problem: 'damaged' | 'tooLarge',
    reason: string,
    getter message: string,
}
```

Bytes that [`decompress`](#decompress) couldn't turn back into data. `problem` says
which kind of problem it is, for code that handles each one
differently. `reason` explains it to a person: the wrong format
(named, with what to pass instead), data cut short, a checksum that
doesn't match, bytes after the end, no bytes at all, or more than
`maxBytes`. The error doesn't hold the bytes. It carries no HTTP
status, because where the bytes came from decides whose mistake it
is (a damaged upload is the client's, and a damaged row is the
server's).

Source: `packages/skate/compression.sk8`
