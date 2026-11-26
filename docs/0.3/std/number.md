# @skate.number

Built in: never imported.

Numbers: the `self` functions of the number types, and reading one
from text: `integer.parse('42')`, `price.toFixed(2)`.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`decimal.compare`](#decimal.compare) · [`decimal.parse`](#decimal.parse) · [`decimal.round`](#decimal.round) · [`decimal.toFixed`](#decimal.toFixed) · [`float.compare`](#float.compare) · [`float.toFixed`](#float.toFixed) · [`integer.compare`](#integer.compare) · [`integer.divideWhole`](#integer.divideWhole) · [`integer.parse`](#integer.parse)

Needs no [grants](../tools/grants.md).

Arithmetic and comparison are built into the language, as are the
number types themselves and the conversions between them
([*Primitive types and numbers*](../language/primitive-types.md)).
Text is read on the type it becomes, as `Timestamp.parse` and
`bytes.fromHex` are.

## Functions and constants {#functions-and-constants}

### integer.parse {#integer.parse}

```sk8
constant integer.parse = (text: string): Result<integer, InvalidNumber>
```

A whole number written in decimal digits, with an optional `-`:
`integer.parse('42')`. Anything else is an [`InvalidNumber`](errors.md#InvalidNumber).

### decimal.parse {#decimal.parse}

```sk8
constant decimal.parse = (text: string): Result<decimal, InvalidNumber>
```

A decimal number such as `12.50`, with an optional `-`. Anything else
is an [`InvalidNumber`](errors.md#InvalidNumber).

### integer.divideWhole {#integer.divideWhole}

```sk8
constant divideWhole = (self: integer, divisor: integer): integer
```

Division rounded towards zero: `7.divideWhole(2)` is `3` (`7 / 2` is
the `decimal` `3.5`).

### decimal.round {#decimal.round}

```sk8
constant round = (self: decimal, places: integer): decimal
```

Rounded to `places` decimal places (halves away from zero).

### decimal.toFixed {#decimal.toFixed}

```sk8
constant toFixed = (self: decimal, places: integer): string
```

Written with exactly `places` decimal places: `12.5.toFixed(2)` is
`'12.50'`.

### float.toFixed {#float.toFixed}

```sk8
constant toFixed = (self: float, places: integer): string
```

Written with exactly `places` decimal places, from the `float`'s
exact value: `0.125.toFixed(2)` is `'0.13'`, but `1.005.toFixed(2)` is
`'1.00'`, as `1.005` is stored as a little less. Not a number or
infinite panics.

### integer.compare {#integer.compare}

```sk8
constant compare = (self: integer, other: integer): Ordering
```

Whether this number comes before `other`: `'less'`, `'equal'` or
`'greater'`, for `sort`: `(a, b) => a.count.compare(b.count)`.

### float.compare {#float.compare}

```sk8
constant compare = (self: float, other: float): Ordering
```

Whether this number comes before `other`, as an `integer`'s
`compare` says.

### decimal.compare {#decimal.compare}

```sk8
constant compare = (self: decimal, other: decimal): Ordering
```

Whether this number comes before `other`, for `sort`:
`(a, b) => a.price.compare(b.price)`.

Source: `packages/skate/number.sk8`
