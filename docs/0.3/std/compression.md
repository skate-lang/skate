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

Compression: making bytes smaller, and reading them back, with two
functions and the format named at every call.
`import @skate.compression [compress, decompress];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`CompressionFormat`](#CompressionFormat) · [`CompressionLevel`](#CompressionLevel) · [`DecompressError`](#DecompressError) · [`compress`](#compress) · [`decompress`](#decompress)

Needs no [grants](../tools/grants.md).

What it can't do: read or write archives (zip, tar), work on data too
large to hold in memory, or tell which format some bytes are in.

## Recipes {#recipes}

#### Compression {#compression}

```sk8
constant pack = (report: string): Result<string, Error> => {
    constant packed = compress(bytes(report), 'zstd'); // store it, send it
    return ok(try string(try decompress(packed, 'zstd')));
};
```

- **The format never defaults**, as `hash`'s algorithm doesn't:
  compressed bytes are read by someone else, so the format is a
  contract. **It's never guessed from the bytes either.** It arrives
  beside them (a header, a file name, a column), and the first bytes
  are used only to say what went wrong.
- **The level is a word, not a number**, since a number means
  something different in each format.
- **[`decompress`](#decompress) always has a limit**, 8 MiB unless the call says
  otherwise, because a few kilobytes can decompress to gigabytes.
  There's no "unlimited": data larger than the request's memory stops
  the request as any other value would.
- **Compression needs no capability**: a package that uses it stays
  pure.
- **(later):** streaming, with `@skate.io`; `'brotli'`, with
  pre-compressed static files; compressing a response for the client
  that asked (`Accept-Encoding`); `'zlib'` and raw deflate; zstd in
  the HTTP client.

## Types {#types}

### CompressionFormat {#CompressionFormat}

```sk8
type CompressionFormat = 'gzip' | 'zstd'
```

The formats. `'gzip'` is what everything reads: browsers, `gunzip`,
every HTTP client. `'zstd'` is smaller and several times faster, and
is the one to choose when Skate reads the bytes back itself.

### CompressionLevel {#CompressionLevel}

```sk8
type CompressionLevel = 'fastest' | 'balanced' | 'smallest'
```

What [`compress`](#compress) trades. `'fastest'` and `'balanced'` suit work done
per request. `'smallest'` is for bytes made once and read many times:
it can be a hundred times slower than `'fastest'`.

## Functions and constants {#functions-and-constants}

### compress {#compress}

```sk8
constant compress = (data: bytes, format: CompressionFormat, level: CompressionLevel = 'balanced'): bytes
```

`data` in `format`, complete: a gzip file as `gzip` writes one, or a
zstd frame with a checksum. It can't fail.

gzip is written with no file name and a zero time, so equal input
gives equal output within a release; another release of Skate may
write different bytes for the same call, so compare what's
decompressed, never what's compressed.

### decompress {#decompress}

```sk8
constant decompress = (data: bytes, format: CompressionFormat, maxBytes: integer = 8_388_608): Result<bytes, DecompressError>
```

The data that was compressed into `data`, which must be `format` from
its first byte to its last. A few kilobytes can decompress to
gigabytes, so it stops at `maxBytes` (8 MiB unless the call says
otherwise): past that is a `'tooLarge'` failure, and nothing is cut
short. Pass a larger `maxBytes` where larger data is expected; a
negative one panics.

Several gzip members or zstd frames one after another are read as
one, as `gunzip` and `zstd -d` read them. A zstd frame that asks for
a window past 8 MiB (made with `zstd --long` or `--ultra`) is refused
before the memory is taken.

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
which kind of trouble, for code that answers each differently;
`reason` says it for a person: the wrong format (named, with what to
pass instead), data cut short, a checksum that doesn't match, bytes
after the end, no bytes at all, or more than `maxBytes`. It doesn't
hold the bytes, and carries no HTTP status: where they came from
decides whose mistake it is (a damaged upload is the client's, a
damaged row is the server's).

Source: `packages/skate/compression.sk8`
