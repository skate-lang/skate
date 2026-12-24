# @skate.bytes

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

Bytes: the `self` functions of `bytes`, an immutable sequence of
`u8` beside `string`, and functions that read bytes from
hexadecimal, base64, and base32 text.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`bytes.fromBase32`](#bytes.fromBase32) · [`bytes.fromBase64`](#bytes.fromBase64) · [`bytes.fromHex`](#bytes.fromHex) · [`bytes.generateRandom`](#bytes.generateRandom) · [`bytes.length`](#bytes.length) · [`bytes.slice`](#bytes.slice) · [`bytes.toBase32`](#bytes.toBase32) · [`bytes.toBase64`](#bytes.toBase64) · [`bytes.toHex`](#bytes.toHex)

`bytes(text)` and `string(data)` are conversions, built into the
language. `string(data)` gives a `Result`, because bytes may not be
UTF-8. A request's body, a file, and an upload are `bytes`.

Text that doesn't decode is an `InvalidHex`, `InvalidBase64`, or
`InvalidBase32`. Each says where and why, but never holds the text,
because what's decoded is often a secret.

## Functions and constants {#functions-and-constants}

### bytes.length {#bytes.length}

```sk8
property length = (self: bytes): integer
```

How many bytes there are. `bytes(text).length` is `text.byteLength`.

### bytes.slice {#bytes.slice}

```sk8
constant slice = (self: bytes, start: integer, end: integer = self.length): bytes
```

The bytes from `start` up to (not including) `end`, as new bytes.
An `end` past the last byte stops there; a negative index panics.

### bytes.fromHex {#bytes.fromHex}

```sk8
constant bytes.fromHex = (hex: string): Result<bytes, InvalidHex>
```

Reads bytes from pairs of hexadecimal digits:
`bytes.fromHex('89 50 4e 47')`. ASCII whitespace may separate the
bytes, and nothing else may. Every digit of an IP address is also a
hexadecimal digit, so a looser reader would turn `10.0.0.10` into
three bytes without an error.

### bytes.toHex {#bytes.toHex}

```sk8
constant toHex = (self: bytes): string
```

The bytes as pairs of lowercase hexadecimal digits, with nothing
between them.

### bytes.fromBase64 {#bytes.fromBase64}

```sk8
constant bytes.fromBase64 = (text: string, urlSafe: boolean = false): Result<bytes, InvalidBase64>
```

Reads bytes from base64: the standard alphabet, padded with `=`, and
nothing else, not even a line break. With `urlSafe`, it reads
base64url (RFC 4648, section 5): `-` and `_` in place of `+` and
`/`, and no padding, as a JWT or a token in a URL writes it.

### bytes.toBase64 {#bytes.toBase64}

```sk8
constant toBase64 = (self: bytes, urlSafe: boolean = false): string
```

The bytes as base64: the standard alphabet, padded with `=`. With
`urlSafe`, base64url without padding:
`bytes.generateRandom(32).toBase64(urlSafe = true)` is a token safe
in a URL or a cookie.

### bytes.fromBase32 {#bytes.fromBase32}

```sk8
constant bytes.fromBase32 = (text: string): Result<bytes, InvalidBase32>
```

Reads bytes from base32 (RFC 4648): `A`-`Z` and `2`-`7`, padded with
`=`, and nothing else. Lowercase is refused.

### bytes.toBase32 {#bytes.toBase32}

```sk8
constant toBase32 = (self: bytes): string
```

The bytes as base32: uppercase, padded with `=`.

### bytes.generateRandom {#bytes.generateRandom}

```sk8
constant bytes.generateRandom = (length: integer): bytes
```

`length` unpredictable bytes, for tokens, keys, and salts. They come
from the secure generator, the only one there is. A negative length
panics.

Source: `packages/skate/bytes.sk8`
