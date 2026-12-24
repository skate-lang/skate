# @skate.toml

```sk8
import @skate.toml [Toml, InvalidToml];
```

Needs no [grants](../tools/grants.md).

TOML text read into values of a type: `Toml.decode(Settings, text)`
reads a `Settings`. TOML is for files people write, such as a site's
table of contents; a file a program writes is JSON
([`@skate.json.Json`](json.md#Json)). `import @skate.toml [Toml];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`InvalidToml`](#InvalidToml) · [`Toml`](#Toml) · [`Toml.decode`](#Toml.decode)

## Recipes {#recipes}

#### How TOML is read {#reading}

[`Toml.decode`](#Toml.decode) reads by the rules [`@skate.json.Json.decode`](json.md#Json.decode) reads JSON
with, so a type, its defaults and its issues mean the same in both:

- **A table is read into a record type**, each field from the key of
  the same name, matched exactly. A key the type has no field for is
  ignored. A key that's absent takes the field's default, and is an
  issue when the field has none, even a field that allows `null`.
  TOML has no `null`, so a field that may be left out needs a
  default: `note: string | null = null`.
- **A table is read into a `Map<string, …>`** when its keys aren't
  known in advance, in the order they were written.
- **An array is read into an array**, and an array of tables
  (`[[pages]]`) into an array of records.
- **Strings, integers, floats and booleans** are read into the
  matching types. An integer is range-checked into the field's
  integer type (`u8` takes 0 to 255), as JSON's are. Unlike JSON,
  TOML tells an integer from a float, so **a float is never read
  into an integer type**, even a whole one: `count = 3.0` or
  `count = 1e3` is an issue saying to write `3` or `1000`. An integer
  fills a `float`: `ratio = 3` is `3.0`. A `decimal` is read exactly
  as the number is written, from an integer or a float:
  `price = 19.90` is `19.90`. A `Duration` is
  read from a string, `timeout = '30s'`.
- **An offset date-time is read into a `Timestamp`**:
  `published = 2026-11-23T09:30:00+01:00`. A string in RFC 3339 is
  too, as JSON's is.
- **A local date-time, a local date or a local time is an issue**:
  none of them is an instant, and Skate has no type for them yet
  **(later)**. The issue says how to write one as an instant or as a
  string.

The text is TOML 1.1. Text that isn't TOML is an [`InvalidToml`](#InvalidToml);
a value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) with every issue, each at
a JSON Pointer into the document (`/pages/1/title`), as JSON's
issues are, so a [`Validator`](errors.md#Validator)'s paths work for either format. A
`Json` field isn't read from TOML, which has dates and times JSON
can't hold.

Writing TOML (a `Toml.encode`) and a TOML value read without a type,
as `Json` is for JSON, are **(later)**: reading the files people
write is what's needed so far.

#### Reading a file of settings {#settings}

A table of contents, written by hand:

```toml
title = 'The Skate manual'

[[pages]]
title = 'Getting started'
path = 'start'

[[pages]]
title = 'Templates'
path = 'templates'
```

read with a record type for each table, once the file is in
`skate.toml`'s `[files] read`:

```sk8
import @skate.io [FileReader];

type Page = { title: string, path: string };
type Contents = { title: string, pages: Page[] };

constant readContents = (): Result<Contents, Error> => {
    constant file = try FileReader.open('contents.toml');
    defer file.close();
    constant text = try string(try file.readAll());
    return Toml.decode(Contents, text);
};
```

## Types {#types}

### Toml {#Toml}

```sk8
type Toml = native
```

What [`Toml.decode`](#Toml.decode) belongs to. It holds no values: a TOML value read
without a type is **(later)**.

#### Toml.decode {#Toml.decode}

```sk8
constant Toml.decode = ($Value: type extends Data, text: string, maxIssues: integer | null = 100, rules: Validator<$Value> | null = null): Result<$Value, InvalidToml | DecodeError>
```

The TOML in `text` read as a `$Value`: a record type's fields from
the keys of the same names, arrays from arrays, and an offset
date-time into a `Timestamp` (the file's own documentation has every
rule). Tables and arrays nest at most 128 deep, counted across every
way TOML nests (a table header, a dotted key's parts, an inline
table, an array), as JSON's do, and text that nests deeper is an
[`InvalidToml`](#InvalidToml) at the value that goes past.

A value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) with every issue, up to
`maxIssues` (`null` for every one). Given `rules`, a value that fits
is then checked against them, and every broken rule is an issue.

## Errors {#errors}

### InvalidToml {#InvalidToml}

```sk8
type InvalidToml extends Error = {
    line: integer,
    column: integer,
    reason: string,
    getter message: string,
}
```

The text isn't TOML: `line` and `column` (from 1, in characters) say
where it went wrong, `reason` how. It carries no HTTP status, as an
[`@skate.json.InvalidJson`](json.md#InvalidJson) doesn't: text read from a file isn't the
client's.

Source: `packages/skate/toml.sk8`
