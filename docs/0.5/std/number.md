# @skate.number

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

Numbers: the `self` functions of the number types, and reading one
from text: `integer.parse('42')`, `price.toFixed(2)`,
`integer.fromHex('ff')`.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`decimal.clamp`](#decimal.clamp) · [`decimal.compare`](#decimal.compare) · [`decimal.parse`](#decimal.parse) · [`decimal.round`](#decimal.round) · [`decimal.toFixed`](#decimal.toFixed) · [`float.clamp`](#float.clamp) · [`float.compare`](#float.compare) · [`float.toFixed`](#float.toFixed) · [`integer.clamp`](#integer.clamp) · [`integer.compare`](#integer.compare) · [`integer.divideWhole`](#integer.divideWhole) · [`integer.fromHex`](#integer.fromHex) · [`integer.parse`](#integer.parse) · [`integer.toHex`](#integer.toHex)

Arithmetic and comparison are built into the language. So are the
number types themselves and the conversions between them
([*Primitive types and numbers*](../language/primitive-types.md)).
To read text, call a function on the type it becomes, as with
`Timestamp.parse` and `bytes.fromHex`.

## Functions and constants {#functions-and-constants}

### integer.parse {#integer.parse}

```sk8
constant integer.parse = (text: string): Result<integer, InvalidNumber>
```

Reads a whole number written in decimal digits, with an optional
`-`: `integer.parse('42')`. Anything else is an [`InvalidNumber`](errors.md#InvalidNumber).

### integer.fromHex {#integer.fromHex}

```sk8
constant integer.fromHex = (text: string): Result<integer, InvalidNumber>
```

Reads a whole number written in hexadecimal digits, in either case,
with an optional `-`: `integer.fromHex('200B')` is `8203`, as is
`integer.fromHex('200b')`. `0x` and whitespace aren't allowed.
Anything else, or a number too big for an `integer`, is an
[`InvalidNumber`](errors.md#InvalidNumber). [`toHex`](#integer.toHex) writes one.

### decimal.parse {#decimal.parse}

```sk8
constant decimal.parse = (text: string): Result<decimal, InvalidNumber>
```

Reads a decimal number such as `12.50`, with an optional `-`.
Anything else is an [`InvalidNumber`](errors.md#InvalidNumber).

### integer.divideWhole {#integer.divideWhole}

```sk8
constant divideWhole = (self: integer, divisor: integer): integer
```

Division rounded towards zero: `7.divideWhole(2)` is `3` (`7 / 2` is
the `decimal` `3.5`).

### integer.toHex {#integer.toHex}

```sk8
constant toHex = (self: integer): string
```

The number in hexadecimal, in lowercase, with no `0x` and no leading
zeros: `8203.toHex()` is `'200b'`, `(-255).toHex()` is `'-ff'`, and
`0.toHex()` is `'0'`. A code point is usually written as
`point.toHex().toUpperCase().padStart(4, '0')`, `200B`.

### decimal.round {#decimal.round}

```sk8
constant round = (self: decimal, places: integer): decimal
```

The number rounded to `places` decimal places (halves away from
zero).

### decimal.toFixed {#decimal.toFixed}

```sk8
constant toFixed = (self: decimal, places: integer): string
```

The number as text with exactly `places` decimal places:
`12.5.toFixed(2)` is `'12.50'`.

### float.toFixed {#float.toFixed}

```sk8
constant toFixed = (self: float, places: integer): string
```

The number as text with exactly `places` decimal places, from the
`float`'s exact value. `0.125.toFixed(2)` is `'0.13'`, but
`1.005.toFixed(2)` is `'1.00'`, because `1.005` is stored as a
little less. Not a number or infinite panics.

### integer.clamp {#integer.clamp}

```sk8
constant clamp = (self: integer, minimum: integer, maximum: integer): integer
```

This number held between `minimum` and `maximum`. It's `minimum`
when the number is below that, `maximum` when it's above that, and
the number itself otherwise. So `(start - window).clamp(0, start)`
never goes below `0`. A `minimum` above the `maximum` panics.

### float.clamp {#float.clamp}

```sk8
constant clamp = (self: float, minimum: float, maximum: float): float
```

This number held between `minimum` and `maximum`, as an `integer`'s
`clamp` holds it: `ratio.clamp(0.0, 1.0)`. A `minimum` above the
`maximum` panics. So does a NaN (not a number) in any of the three,
because it has no place between two numbers.

### decimal.clamp {#decimal.clamp}

```sk8
constant clamp = (self: decimal, minimum: decimal, maximum: decimal): decimal
```

This number held between `minimum` and `maximum`, as an `integer`'s
`clamp` holds it. The result has the decimal places of whichever number it
gives: `12.345.clamp(0.00, 9.99)` is `9.99`. A `minimum` above the
`maximum` panics.

### integer.compare {#integer.compare}

```sk8
constant compare = (self: integer, other: integer): Ordering
```

Compares this number with `other`: `'less'`, `'equal'`, or
`'greater'`, for `sort`: `(a, b) => a.count.compare(b.count)`.

### float.compare {#float.compare}

```sk8
constant compare = (self: float, other: float): Ordering
```

Compares this number with `other`, as an `integer`'s `compare` does.

### decimal.compare {#decimal.compare}

```sk8
constant compare = (self: decimal, other: decimal): Ordering
```

Compares this number with `other`, for `sort`:
`(a, b) => a.price.compare(b.price)`.

Source: `packages/skate/number.sk8`
