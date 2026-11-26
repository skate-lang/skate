# @skate.typing

```sk8
import @skate.typing [opaque];
```

Type operations: things written in a type's place that the language
works out at compile time. `import @skate.typing [opaque];`

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`opaque`](#opaque)

Needs no [grants](../tools/grants.md).

These are called like functions and are not functions: each
occurrence of `opaque(B)` makes its own type, which no function can
do. They live in a file so that the names are ordinary imported
names: renaming on import keeps working, and your own `opaque` means
whatever you declare it to mean. What an opaque type is, is in
[*Opaque types*](../language/records.md#opaque-types).

## Functions and constants {#functions-and-constants}

### opaque {#opaque}

```sk8
constant opaque
```

A new type whose representation is hidden: `type Timestamp =
opaque(s64);`.

The new type is **not** `s64`, and `s64`'s operations don't come
along: outside the file that declares it, nothing can see what it
holds, build one (`Timestamp(0)` is refused) or take it apart. Inside
that file the representation is in plain view, so the associated
functions that make and read values are written there, as
`Timestamp.fromMilliseconds` and a `self` function that gives the
number back.

Two occurrences make two types, as two record declarations with the
same fields already do.

Source: `packages/skate/typing.sk8`
