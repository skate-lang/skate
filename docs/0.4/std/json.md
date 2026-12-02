# @skate.json

```sk8
import @skate.json [Json, InvalidJson];
```

Needs no [grants](../tools/grants.md).

JSON text to values and back: `Json.decode(Order, text)` reads JSON
text as an `Order` and `Json.encode(Order, order)` writes it.
`import @skate.json [Json];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`InvalidJson`](#InvalidJson) · [`Json`](#Json) · [`Json.decode`](#Json.decode) · [`Json.encode`](#Json.encode) · [`Json.fromData`](#Json.fromData) · [`isNull`](#Json.isNull) · [`keys`](#Json.keys) · [`readAs`](#Json.readAs)

## Recipes {#recipes}

#### How JSON is read {#reading}

Decoding is strict, and a type, its defaults and its issues mean the
same here as in every other decoder:

- **Field names match exactly**, and members the type has no field
  for are ignored.
- **A missing member takes its field's default**, and is an issue
  when the field has none, even a field that allows `null`
  ([*Field defaults*](../language/records.md#field-defaults)).
- **A `decimal` is read exactly from the number's text**, and an
  integer must be whole and in range.
- **An object whose member names aren't known in advance is read as
  a `Map`**: `type Prices = Map<string, decimal>;`, then
  `Json.decode(Prices, text)`, with the members in the order they
  were written and each value decoded as the `Map`'s value type (an
  issue's path names the member, `/pear`).
- **Arrays and objects nest at most 128 deep**, and text that nests
  deeper is an [`InvalidJson`](#InvalidJson).

A value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) listing **every issue**,
each a JSON Pointer to where it is and a reason (`/lines/0/price`
should be `decimal`, but it's the string "2"), up to `maxIssues` (100
by default, `null` for every one; `truncated` says more were cut
off). Text that isn't JSON is an [`InvalidJson`](#InvalidJson), with a line, column
and reason; a request's body that isn't JSON is an
[`@skate.http.InvalidJsonBody`](http.md#InvalidJsonBody), which answers 400.

#### How JSON is written {#writing}

[`Json.encode`](#Json.encode) writes records as objects, fields in declared order,
arrays as arrays, and a `decimal` with its places (`1.50`). A `Map`
is written as an object, in its own order, and only `string` keys
are accepted (E0416).

**A value is written only as deep as it can be read**: one whose
arrays, records and maps nest more than 128 deep (a linked list 129
nodes long) is a panic, from [`Json.encode`](#Json.encode) and [`Json.fromData`](#Json.fromData) alike.
Write a long chain as an array instead.

#### JSON whose shape isn't known {#any-json}

**[`Json`](#Json) is also a value**, for JSON whose shape isn't known:
`Json.decode(Json, text)`, or a field `payload: Json`.

**A member is looked up with `[ ]`**, by name with a `string` and by
position with an `integer`: `event['user']` and `event['tags']?.[0]`
give `Json | null`, `null` when the member or item isn't there (or
the value isn't an object or an array), and any `string` or `integer`
value works as the key, as for a `Map`. Brackets rather than dots,
because a dot is a member the compiler knows and a bracket a lookup
that may miss, and because JSON keys such as `content-type` aren't
names.

**[`Json.readAs`](#Json.readAs) reads a value as any plain-data type**, giving `null`
when it isn't one:

```sk8
constant event = Json.decode(Json, '{"user": {"name": "Ada"}, "price": 2.5}') ?? panic('JSON');
constant name = event['user']?.['name']?.readAs(string) ?? 'anonymous';
constant price = event['price']?.readAs(decimal) ?? 0;
```

**[`Json.keys`](#Json.keys)** gives an object's member names in the order they were
written, and [`Json.isNull`](#Json.isNull) says whether a value is JSON's `null`, which a
member that is there can be. **[`Json.fromData`](#Json.fromData)** turns any `Data`
value into the `Json` that [`Json.encode`](#Json.encode) would write, to put typed
data where any JSON fits (a JWT's claims, a session's stored value).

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

The JSON in `text` read as a `$Value`: a record type's fields from
the members of the same names (other members are ignored; a missing
one takes its field's default, and is an issue when there's none),
arrays from arrays, an object into a `Map`, and a `decimal` exactly
as the number is written (the file's own documentation has every
rule).

A value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) with every issue, up to
`maxIssues` (`null` for every one). Given `rules`, a value that fits
is then checked against them, and every broken rule is an issue.

#### Json.encode {#Json.encode}

```sk8
constant Json.encode = ($Value: type extends Data, value: $Value): string
```

`value` written as a `$Value`, as JSON text: records as objects
(fields in declared order), arrays as arrays, a `decimal` with its
places (`1.50`). A record is written with the fields `$Value` lists
and no others, so `Json.encode(Public, user)` leaves out a field only
a `User extends Public` has: the type at the call is what leaves the
program.

#### Json.fromData {#Json.fromData}

```sk8
constant Json.fromData = ($Value: type extends Data, value: $Value): Json
```

`value` written as a `$Value`, as a [`Json`](#Json): the tree [`Json.encode`](#Json.encode)
would write, for keeping typed data where any JSON fits (a JWT's
claims, a session's data, a payload) and reading it back with
[`Json.readAs`](#Json.readAs).

#### readAs {#Json.readAs}

```sk8
constant readAs = (self: Json, $Value: type extends Data): $Value | null
```

The value read as a `$Value`, or `null` if it isn't one:
`payload['price']?.readAs(decimal) ?? 0`, or
`payload.readAs(type { id: integer })`. It reads as [`Json.decode`](#Json.decode)
does, but says nothing of why a value didn't fit; to know that,
decode the whole document as the type you expect.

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

Whether the value is JSON's `null`: `json['key']` gives `null` for a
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
where it went wrong, `reason` how. It carries no HTTP status: text
read from a file, a column or another service isn't the client's.
A request's body that isn't JSON is an [`@skate.http.InvalidJsonBody`](http.md#InvalidJsonBody)
(400).

Source: `packages/skate/json.sk8`
