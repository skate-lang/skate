# Primitive types and numbers

The primitive types are:

- `boolean`;
- `string` (UTF-8; `.length` counts code points, `.byteLength` bytes);
- **`bytes`** (an immutable sequence of `u8`);
- `void` (return type only) and `never` (no values);
- the sized integers `s8`–`s64` and `u8`–`u64`, with the alias `integer` for `s64`;
- `f32` and `f64`, with the alias `float` for `f64`;
- the exact **`decimal`**.

Their rules:

- **Literals take the expected type.** Without one, a whole number is an `integer` and a fractional one is a `decimal` (**provisional**). For a float, write an annotation (`constant pi: float = 3.14159;`).
- `7 / 2` is `3.5`; `.divideWhole()` truncates. Overflow and division by zero panic. **No implicit conversions.**
- **A `decimal` keeps its decimal places** (the digits after its point). Every operator says how many decimal places the result has, from how many its operands had:
  - `+`, `-`, and `%` keep the larger number of decimal places (`1.50 + 1.5` is `3.00`).
  - `*` adds them (`1.50 * 2.00` is `3.0000`).
  - **A quotient keeps as few decimal places as show it exactly, and no fewer than the dividend's decimal places less the divisor's.** So `10.00 / 4` is `2.50` (an amount in cents divided by a count), `10.00 / 4.00` is `2.5`, and `7 / 2` is `3.5` (whole numbers have no decimal places).
  - A quotient that doesn't come out exactly fills every decimal place that a `decimal` holds (`10.00 / 3` is `3.3333333333333333333333333333`), and one too small to represent is `0`.

  These are IEEE 754-2008's preferred exponents, the same results C#'s `decimal` gives. Places don't affect comparison: `1.0 == 1.00`.
- **To take part of a `string`, use `slice(start, end)`, which counts in code points** as `.length` and `indexOf` do. So `'héllo wörld'.slice(1, 4)` is `'éll'` and `'a😀b'.slice(1, 2)` is `'😀'`.
  - It has the array's rules. `end` defaults to `.length`, and an `end` past the last character stops there. A `start` at or past `end` gives `''`. A negative index panics: there's no counting from the end, so write `text.length - 1`.
  - `slice` takes a position that `indexOf` returns: `text.slice(0, text.indexOf('=') ?? text.length)`.
  - A code point isn't always what a reader sees as one character. A slice can split a flag, a family emoji, or a letter from its combining accent.
  - There's no `text[i]`: one character is `text.slice(i, i + 1)`.
- **`bytes` holds binary data, as `string` holds text.** It is immutable and compared structurally, and `.length` counts bytes (`bytes(text).length` is `text.byteLength`).
  - **To and from text:** `bytes(text)` takes a string's UTF-8 bytes and never fails. `string(data)` reads bytes back and gives a `Result<string, InvalidUtf8>`, because bytes needn't be UTF-8.
  - **Reading:** you read it as you read an array of `u8`. `data[i]` is `u8 | null`, `data.lookup(i)` is a `Result<u8, IndexOutOfRange>`, and `slice(start, end)` has the array's rules. `+` joins two sequences.
  - **Hex and base64 are named conversions:** `bytes.fromHex('89 50 4e 47')` and `data.toHex()` (lowercase), `bytes.fromBase64(text)` and `data.toBase64()`. With `urlSafe = true`, the base64 pair uses **base64url** (RFC 4648's `-` and `_`, unpadded, as JWTs and URLs write it). When it reads base64url, `fromBase64` refuses padding, the standard alphabet, and trailing bits that aren't zero, so one token has one spelling.
  - **`fromHex` allows ASCII whitespace between bytes and nothing else.** Every digit of an IP address is also a hex digit, so a reader that took any separator would turn `'10.0.0.10'` into three bytes without complaining. A literal that can only fail is a lint (L0009), which points text that reads like an IP address at `IpAddress.parse` ([*IP addresses*](../std/network.md#ip-addresses)).
  - There is no byte literal, so **the only way to write a non-UTF-8 byte in source is `bytes.fromHex('ff') ?? panic(…)`**.
  - **`bytes` is not `Data`:** JSON has no byte type, so to put binary data in JSON, call `toBase64()`.
  - **A database does have a byte type.** `bytes` binds as a BLOB in a `sql` interpolation, and a BLOB column reads into a `bytes` field of a row type, byte for byte. A text column doesn't: only the app can say which encoding it holds.
- **Conversions between built-in types are written `TargetType(value)`.** Widening returns the type (`decimal(count)`). Narrowing returns a `Result` that fails with `OutOfRange` (`try u8(count)`).
  - A conversion widens only when every value of the source is exactly a value of the target. So `float(count)` from an `integer` is narrowing (a `float` holds whole numbers exactly only up to 2⁵³).
  - A number literal is written as the target type directly: `u8(200)` is a `u8`.
  - Conversions that involve your own types are named functions, usually associated functions on the target type: `Fahrenheit.fromCelsius(reading)`.
  - There are no variant arithmetic operations. The one rule is that **overflow panics, and lossy narrowing is `try u8(x)`**. There are no wrapping, saturating, or checked alternatives.
