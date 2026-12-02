# @skate.diagnostics

```sk8
import @skate.diagnostics [SourceLocation];
```

Needs no [grants](../tools/grants.md).

Locating mistakes in a program's source: a [`SourceLocation`](#SourceLocation) names a
file, a line and a column, as an error from `skate check` points at
one. `import @skate.diagnostics [SourceLocation];`

**On this page:** [Types](#types)

**All names:** [`@toString(SourceLocation)`](#@toString(SourceLocation)) · [`SourceLocation`](#SourceLocation)

This file is about the code as written. A failure of the deployment
it runs in (a service that can't be reached, a setting that's wrong)
is an error from [`@skate.errors`](errors.md) instead.

## Types {#types}

### SourceLocation {#SourceLocation}

```sk8
type SourceLocation = {
    file: string,
    line: integer,
    column: integer,
}
```

A place in a program's source: the file, as its project names it
(`src/index.sk8`), and the line and column there, each counted from
1. Its text, `{location}` in a template, is `src/index.sk8:15:6`, as
an error points at a line. `@skate.http`'s `router.routes` says
where each route was added with one.

#### @toString(SourceLocation) {#@toString(SourceLocation)}

```sk8
constant @toString = (self: SourceLocation): string
```

`{location}` in a template writes `file:line:column`.

Source: `packages/skate/diagnostics.sk8`
