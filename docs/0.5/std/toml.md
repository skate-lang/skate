# @skate.toml

```sk8
import @skate.toml [Toml, InvalidToml];
```

Needs no [permissions](../tools/permissions.md).

TOML text read into values of a type: `Toml.decode(Settings, text)`
reads a `Settings`. TOML is for files people write, such as a site's
table of contents; a file a program writes is JSON
([`@skate.json.Json`](json.md#Json)). `import @skate.toml [Toml];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`InvalidToml`](#InvalidToml) · [`Toml`](#Toml) · [`Toml.decode`](#Toml.decode)

## Recipes {#recipes}

#### How TOML is read {#reading}

[`Toml.decode`](#Toml.decode) follows the rules that [`@skate.json.Json.decode`](json.md#Json.decode)
follows for JSON, so a type, its defaults, and its issues mean the
same in both:

- **A table is read into a record type.** Each field comes from the
  key of the same name, matched exactly. A key that the type has no
  field for is ignored. If a key is absent, the field takes its
  default. If the field has no default, that's an issue, even when
  the field allows `null`. TOML has no `null`, so a field that may
  be left out needs a default: `note: string | null = null`.
- **A table is read into a `Map<string, …>`** when its keys aren't
  known in advance. The `Map` keeps the order they were written in.
- **An array is read into an array**, and an array of tables
  (`[[pages]]`) into an array of records.
- **Strings, integers, floats, and booleans** are read into the
  matching types. An integer must be in the range of the field's
  integer type (`u8` takes 0 to 255), as in JSON. Unlike JSON, TOML
  tells an integer from a float, so **a float is never read into an
  integer type**, even a whole one: `count = 3.0` or `count = 1e3`
  is an issue that says to write `3` or `1000`. An integer can fill
  a `float`: `ratio = 3` is `3.0`. A `decimal` is read exactly as
  the number is written, from an integer or a float: `price = 19.90`
  is `19.90`. A `Duration` is read from a string: `timeout = '30s'`.
- **An offset date-time is read into a `Timestamp`**:
  `published = 2026-11-23T09:30:00+01:00`. So is a string in RFC
  3339 form, as in JSON.
- **A local date-time, a local date, or a local time is an issue**:
  none of them is an instant, and Skate has no type for them yet
  **(later)**. The issue says how to write one as an instant or as a
  string.

The text is TOML 1.1. Text that isn't TOML is an [`InvalidToml`](#InvalidToml). A
value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) with every issue. Each
issue has a JSON Pointer into the document (`/pages/1/title`), as
JSON's issues do, so a [`Validator`](errors.md#Validator)'s paths work for either format. A
`Json` field can't be read from TOML, because TOML has dates and
times that JSON can't hold.

Writing TOML (a `Toml.encode`) and a TOML value read without a type,
as `Json` is for JSON, are **(later)**. So far, only reading the
files that people write is needed.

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

Add the file to `skate.toml`'s `[files] read`. Then read it with a
record type for each table:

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

The name that [`Toml.decode`](#Toml.decode) belongs to. It holds no values: a TOML
value read without a type is **(later)**.

#### Toml.decode {#Toml.decode}

```sk8
constant Toml.decode = ($Value: type extends Data, text: string, maxIssues: integer | null = 100, rules: Validator<$Value> | null = null): Result<$Value, InvalidToml | DecodeError>
```

Reads the TOML in `text` as a `$Value`. A record type's fields come
from the keys of the same names, arrays from arrays, and a
`Timestamp` from an offset date-time (the documentation of
`@skate.toml` has every rule). Tables and arrays nest at most 128
deep, as in JSON. That counts every way that TOML nests: a table
header, a dotted key's parts, an inline table, and an array. Text
that nests deeper is an [`InvalidToml`](#InvalidToml) at the value that goes past
the limit.

A value that doesn't fit is a [`DecodeError`](errors.md#DecodeError) with every issue, up to
`maxIssues` (`null` for no limit). If you give `rules`, a value that
fits is then checked against them, and every broken rule is an
issue.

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
where it went wrong, and `reason` says how. It carries no HTTP
status, as an [`@skate.json.InvalidJson`](json.md#InvalidJson) doesn't, because text read
from a file didn't come from the client.

Source: `packages/skate/toml.sk8`
