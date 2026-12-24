# @skate.json

```sk8
import @skate.json [Json, InvalidJson];
```

Needs no [permissions](../tools/permissions.md).

JSON text to values and back: `Json.decode(Order, text)` reads JSON
text as an `Order` and `Json.encode(Order, order)` writes it.
`import @skate.json [Json];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`InvalidJson`](#InvalidJson) · [`Json`](#Json) · [`Json.decode`](#Json.decode) · [`Json.encode`](#Json.encode) · [`Json.fromData`](#Json.fromData) · [`isNull`](#Json.isNull) · [`keys`](#Json.keys) · [`readAs`](#Json.readAs)

## Recipes {#recipes}

#### How JSON is read {#reading}

Decoding is strict. A type, its defaults, and its issues mean the
same here as in every other decoder:

- **Field names match exactly**, and members the type has no field
  for are ignored.
- **A missing member takes its field's default.** If the field has
  no default, that's an issue, even when the field allows `null`
  ([*Field defaults*](../language/records.md#field-defaults)).
- **A `decimal` is read exactly from the number's text**, and an
  integer must be whole and in range.
- **An object whose member names aren't known in advance is read as
  a `Map`**: `type Prices = Map<string, decimal>;`, then
  `Json.decode(Prices, text)`. The members keep the order they were
  written in, and each value is decoded as the `Map`'s value type.
  An issue's path names the member (`/pear`).
- **Arrays and objects nest at most 128 deep.** Text that nests
  deeper is an [`InvalidJson`](#InvalidJson).

A value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) that lists **every
issue**. Each issue is a JSON Pointer to where it is, and a reason
(`/lines/0/price` should be `decimal`, but it's the string "2"). The
list stops at `maxIssues` (100 by default, `null` for no limit), and
`truncated` says that there were more. Text that isn't JSON is an
[`InvalidJson`](#InvalidJson), with a line, a column, and a reason. A request's body
that isn't JSON is an [`@skate.http.InvalidJsonBody`](http.md#InvalidJsonBody), which answers 400.

#### How JSON is written {#writing}

[`Json.encode`](#Json.encode) writes a record as an object, with its fields in
declared order, an array as an array, and a `decimal` with its
places (`1.50`). It writes a `Map` as an object, in the `Map`'s own
order, and accepts only `string` keys (E0416).

**A value is written only as deep as it can be read.** If its
arrays, records, and maps nest more than 128 deep (a linked list 129
nodes long), [`Json.encode`](#Json.encode) and [`Json.fromData`](#Json.fromData) both panic. Write a
long chain as an array instead.

#### JSON whose shape isn't known {#any-json}

**[`Json`](#Json) is also a value**, for JSON whose shape isn't known:
`Json.decode(Json, text)`, or a field `payload: Json`.

**A member is looked up with `[ ]`**, by name with a `string` and by
position with an `integer`. `event['user']` and `event['tags']?.[0]`
give `Json | null`: `null` when the member or item isn't there, or
when the value isn't an object or an array. Any `string` or
`integer` value works as the key, as for a `Map`. There are two
reasons for brackets rather than dots. A dot is for a member that
the compiler knows, and a bracket is for a lookup that may find
nothing. Also, JSON keys such as `content-type` aren't names.

**[`Json.readAs`](#Json.readAs) reads a value as any plain-data type**, giving `null`
when it isn't one:

```sk8
constant event = Json.decode(Json, '{"user": {"name": "Ada"}, "price": 2.5}') ?? panic('JSON');
constant name = event['user']?.['name']?.readAs(string) ?? 'anonymous';
constant price = event['price']?.readAs(decimal) ?? 0;
```

**[`Json.keys`](#Json.keys)** gives an object's member names in the order they
were written. [`Json.isNull`](#Json.isNull) says whether a value is JSON's `null`,
which a member that's there can be. **[`Json.fromData`](#Json.fromData)** turns any
`Data` value into the `Json` that [`Json.encode`](#Json.encode) would write. Use it
to put typed data where any JSON fits (a JWT's claims, or a
session's stored value).

## Types {#types}

### Json {#Json}

```sk8
type Json = native
```

Any JSON value, for JSON whose shape isn't known in advance:
`Json.decode(Json, text)`, or a field such as `payload: Json`. Look
members up with `payload['user']` and items with `payload[0]`, and
read a value with [`Json.readAs`](#Json.readAs). It's plain data, so it can be encoded
again.

#### Json.decode {#Json.decode}

```sk8
constant Json.decode = ($Value: type extends Data, text: string, maxIssues: integer | null = 100, rules: Validator<$Value> | null = null): Result<$Value, InvalidJson | DecodeError>
```

Reads the JSON in `text` as a `$Value`. A record type's fields come
from the members of the same names. Other members are ignored, and a
missing one takes its field's default, or is an issue when there's
none. Arrays come from arrays, a `Map` from an object, and a
`decimal` exactly as the number is written (the documentation of
`@skate.json` has every rule).

A value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) with every issue, up to
`maxIssues` (`null` for no limit). If you give `rules`, a value that
fits is then checked against them, and every broken rule is an
issue.

#### Json.encode {#Json.encode}

```sk8
constant Json.encode = ($Value: type extends Data, value: $Value): string
```

`value` written as a `$Value`, as JSON text: a record as an object
(fields in declared order), an array as an array, and a `decimal`
with its decimal places (`1.50`). A record is written with the fields that
`$Value` lists and no others, so `Json.encode(Public, user)` leaves
out a field that only a `User extends Public` has. The type in the
call decides what leaves the program.

#### Json.fromData {#Json.fromData}

```sk8
constant Json.fromData = ($Value: type extends Data, value: $Value): Json
```

`value` written as a `$Value`, as a [`Json`](#Json): the tree that
[`Json.encode`](#Json.encode) would write. Use it to keep typed data where any JSON
fits (a JWT's claims, a session's data, or a payload), and read the
data back with [`Json.readAs`](#Json.readAs).

#### readAs {#Json.readAs}

```sk8
constant readAs = (self: Json, $Value: type extends Data): $Value | null
```

The value read as a `$Value`, or `null` if it isn't one:
`payload['price']?.readAs(decimal) ?? 0`, or
`payload.readAs(type { id: integer })`. It reads as [`Json.decode`](#Json.decode)
does, but doesn't say why a value didn't fit. To know why, decode
the whole document as the type you expect.

#### keys {#Json.keys}

```sk8
property keys = (self: Json): string[] | null
```

The names of an object's members, in the order they were written, or
`null` if this isn't an object.

#### isNull {#Json.isNull}

```sk8
property isNull = (self: Json): boolean
```

Whether the value is JSON's `null`. `json['key']` gives `null` for a
member that isn't there, and a `Json` for one that is `null`.

## Errors {#errors}

### InvalidJson {#InvalidJson}

```sk8
type InvalidJson extends Error = {
    line: integer,
    column: integer,
    reason: string,
    getter message: string,
}
```

The text isn't JSON: `line` and `column` (from 1, in characters) say
where it went wrong, and `reason` says how. It carries no HTTP
status, because text read from a file, a column, or another service
didn't come from the client. A request's body that isn't JSON is an
[`@skate.http.InvalidJsonBody`](http.md#InvalidJsonBody) (400).

Source: `packages/skate/json.sk8`
