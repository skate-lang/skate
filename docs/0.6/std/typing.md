# @skate.typing

```sk8
import @skate.typing [opaque];
```

Needs no [permissions](../tools/permissions.md).

Type operations: things that you write where a type goes, and that
the language works out at compile time.
`import @skate.typing [opaque];`

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`opaque`](#opaque)

You call these like functions, but they aren't functions: each
occurrence of `opaque(B)` makes its own type, which no function can
do. They're in a file so that their names are ordinary imported
names. You can rename one when you import it, and your own `opaque`
means whatever you declare it to mean.
[*Opaque types*](../language/records.md#opaque-types) says what an
opaque type is.

## Functions and constants {#functions-and-constants}

### opaque {#opaque}

```sk8
constant opaque
```

A new type whose representation is hidden: `type Timestamp =
opaque(s64);`.

The new type is **not** `s64`, and it doesn't have `s64`'s
operations. Outside the file that declares it, no code can see what
it holds, build one (`Timestamp(0)` is refused), or take it apart.
Inside that file, the representation is visible, so write the
functions that make and read values there: associated functions such
as `Timestamp.fromMilliseconds`, and a `self` function that gives
the number back.

Two occurrences make two types, as two record declarations with the
same fields already do.

Source: `packages/skate/typing.sk8`
