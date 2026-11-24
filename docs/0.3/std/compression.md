# @skate.compression

## Compression {#compression}

<!-- fragment: lines from a function that returns a `Result<…, Error>` -->
```sk8
import @skate.compression [compress, decompress];

constant packed = compress(bytes(report), 'zstd');                   // store it, send it
constant again = try string(try decompress(packed, 'zstd'));
```

`@skate.compression` makes bytes smaller and reads them back: two functions, with the format named at every call.

- **`compress(data, format, level = 'balanced')`** gives `data` complete in `format`: **`'gzip'`**, which everything reads (browsers, `gunzip`, every HTTP client), or **`'zstd'`**, smaller and several times faster, the one to choose when Skate reads the bytes back itself. The format never defaults, as `hash`'s algorithm doesn't: compressed bytes are read by someone else, so the format is a contract. The **level** is `'fastest'`, `'balanced'` or `'smallest'`, not a number, since a number means something different in each format; `'smallest'` can be a hundred times slower, so it's for bytes made once and read many times. `compress` can't fail. gzip is written with no file name and a zero time, so equal input gives equal output within a release; a later release may write different bytes, so compare what's decompressed, never what's compressed.
- **`decompress(data, format, maxBytes = 8_388_608)`** gives the data back, as a `Result`. **It always has a limit**, 8 MiB unless the call says otherwise, because a few kilobytes can decompress to gigabytes: past `maxBytes` is a failure, and nothing is cut short. There's no "unlimited"; data larger than the request's memory stops the request as any other value would, and a negative `maxBytes` panics. Several gzip members or zstd frames one after another are read as one, as `gunzip` and `zstd -d` read them. A zstd frame that asks for a window past 8 MiB (made with `zstd --long` or `--ultra`) is refused before the memory is taken.
- **A failure is a `DecompressError`** with `problem: 'damaged' | 'tooLarge'` and a `reason`: the wrong format (named, with what to pass instead), data cut short, a checksum that doesn't match, bytes after the end, no bytes at all. It holds none of the data and carries no HTTP status: a damaged upload is the client's mistake, a damaged row is the server's.
- **The format is never guessed** from the bytes. It arrives beside them (a header, a file name, a column), and the first bytes are used only to say what went wrong.
- **Compression needs no capability**: a package that uses it stays pure.
- **(later):** streaming, with `@skate.io`; `'brotli'`, with pre-compressed static files; compressing a response for the client that asked (`Accept-Encoding`); `'zlib'` and raw deflate; zstd in the HTTP client.
