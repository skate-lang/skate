# @skate.string

Built in: never imported.

Needs no [grants](../tools/grants.md).

Strings: the `self` functions of `string`, called on any text:
`name.trim()`, `'a=b'.split('=')`.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`string.byteLength`](#string.byteLength) · [`string.compare`](#string.compare) · [`string.contains`](#string.contains) · [`string.endsWith`](#string.endsWith) · [`string.fromCodePoints`](#string.fromCodePoints) · [`string.indexOf`](#string.indexOf) · [`string.lastIndexOf`](#string.lastIndexOf) · [`string.length`](#string.length) · [`string.padEnd`](#string.padEnd) · [`string.padStart`](#string.padStart) · [`string.replace`](#string.replace) · [`string.slice`](#string.slice) · [`string.split`](#string.split) · [`string.startsWith`](#string.startsWith) · [`string.toCodePoints`](#string.toCodePoints) · [`string.toLowerCase`](#string.toLowerCase) · [`string.toUpperCase`](#string.toUpperCase) · [`string.trim`](#string.trim)

A `string` is immutable Unicode text, and every function here gives
back new text rather than changing it. Lengths and positions count
characters, which are Unicode code points, never bytes:
[`byteLength`](#string.byteLength) is the one count in bytes. What a `string` is,
its literals and templates are in
[*Primitive types and numbers*](../language/primitive-types.md) and
[*Templates*](../language/templates.md); patterns are
`@skate.regex`'s.

## Functions and constants {#functions-and-constants}

### string.length {#string.length}

```sk8
property length = (self: string): integer
```

The number of characters (Unicode code points).

### string.byteLength {#string.byteLength}

```sk8
property byteLength = (self: string): integer
```

The number of bytes in UTF-8.

### string.trim {#string.trim}

```sk8
constant trim = (self: string): string
```

The text without whitespace at the start and end.

### string.toUpperCase {#string.toUpperCase}

```sk8
constant toUpperCase = (self: string): string
```

The text in capitals: `'Ann'.toUpperCase()` is `'ANN'`.

### string.toLowerCase {#string.toLowerCase}

```sk8
constant toLowerCase = (self: string): string
```

The text in small letters: `'Ann'.toLowerCase()` is `'ann'`.

### string.contains {#string.contains}

```sk8
constant contains = (self: string, part: string): boolean
```

Whether `part` appears anywhere in the text.

### string.startsWith {#string.startsWith}

```sk8
constant startsWith = (self: string, prefix: string): boolean
```

Whether the text begins with `prefix`.

### string.endsWith {#string.endsWith}

```sk8
constant endsWith = (self: string, suffix: string): boolean
```

Whether the text ends with `suffix`.

### string.slice {#string.slice}

```sk8
constant slice = (self: string, start: integer, end: integer = self.length): string
```

The characters from `start` up to (not including) `end`, as new
text. Counted in code points, as `length` and `indexOf` count, so a
cut can split what reads as one character (a flag, or a letter and
its combining accent). An `end` past the last character stops there;
a negative index panics.

### string.indexOf {#string.indexOf}

```sk8
constant indexOf = (self: string, part: string): integer | null
```

Where `part` first appears, counted in characters from 0, or `null`
if it doesn't: `'a=b=c'.indexOf('=')` is `1`.

### string.lastIndexOf {#string.lastIndexOf}

```sk8
constant lastIndexOf = (self: string, part: string): integer | null
```

Where `part` last appears, or `null` if it doesn't:
`'a=b=c'.lastIndexOf('=')` is `3`.

### string.split {#string.split}

```sk8
constant split = (self: string, separator: string, limit: integer | null = null): string[]
```

The parts between each `separator`. With a `limit`, at most that many
parts, the last holding the rest: `'a=b=c'.split('=', 2)` is
`['a', 'b=c']`.

### string.replace {#string.replace}

```sk8
constant replace = (self: string, from: string, to: string, limit: integer | null = null): string
```

Every occurrence of `from` replaced by `to`; with a `limit`, only the
first that many. `from` is text, never a pattern.

### string.padStart {#string.padStart}

```sk8
constant padStart = (self: string, length: integer, filler: string = ' '): string
```

Made `length` characters long by adding `filler` at the start,
repeated as needed: `'7'.padStart(3, '0')` is `'007'`. Text that long
already comes back unchanged.

### string.padEnd {#string.padEnd}

```sk8
constant padEnd = (self: string, length: integer, filler: string = ' '): string
```

Made `length` characters long by adding `filler` at the end, as
[`padStart`](#string.padStart) adds it at the start.

### string.toCodePoints {#string.toCodePoints}

```sk8
constant toCodePoints = (self: string): integer[]
```

The text's characters as numbers, their Unicode code points:
`'é!'.toCodePoints()` is `[233, 33]`.
[`string.fromCodePoints`](#string.fromCodePoints) turns them back.

### string.fromCodePoints {#string.fromCodePoints}

```sk8
constant string.fromCodePoints = (points: integer[]): Result<string, InvalidCodePoint>
```

Text made of the characters with these Unicode code points:
`string.fromCodePoints([0x48, 0x69])` is `'Hi'`. A number that isn't
a character, negative, past `0x10FFFF` or a surrogate (`0xD800` to
`0xDFFF`, which UTF-16 uses only in pairs), is an [`InvalidCodePoint`](errors.md#InvalidCodePoint)
naming the first one.

### string.compare {#string.compare}

```sk8
constant compare = (self: string, other: string): Ordering
```

Whether this text comes before `other` (by code point, so `'Z'`
comes before `'a'`): `'less'`, `'equal'` or `'greater'`, for `sort`.

Source: `packages/skate/string.sk8`
