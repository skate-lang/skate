# @skate.diagnostics

```sk8
import @skate.diagnostics [SourceLocation, Label, Diagnostic, refuse];
```

Needs no [grants](../tools/grants.md).

Locating mistakes in a program's source: a [`SourceLocation`](#SourceLocation) names a
file, a line and a column, as an error from `skate check` points at
one. `import @skate.diagnostics [SourceLocation];`

**On this page:** [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`@toString(SourceLocation)`](#@toString(SourceLocation)) · [`Diagnostic`](#Diagnostic) · [`Label`](#Label) · [`SourceLocation`](#SourceLocation) · [`SourceLocation.readCaller`](#SourceLocation.readCaller) · [`refuse`](#refuse)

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

#### SourceLocation.readCaller {#SourceLocation.readCaller}

```sk8
constant SourceLocation.readCaller = (): SourceLocation
```

Where the function that calls this was called from: the line of the
program that called it, at the called name. Call it in the function
the app calls, a library's own `add`, and pass the location down to
any helper.

#### @toString(SourceLocation) {#@toString(SourceLocation)}

```sk8
constant @toString = (self: SourceLocation): string
```

`{location}` in a template writes `file:line:column`.

### Label {#Label}

```sk8
type Label = {
    location: SourceLocation,
    message: string,
}
```

A line of the program a [`Diagnostic`](#Diagnostic) points at, and a few words
shown under it there.

### Diagnostic {#Diagnostic}

```sk8
type Diagnostic = {
    code: string,
    message: string,
    primary: Label,
    related: Label[] = [],
    notes: string[] = [],
    help: string,
}
```

One mistake in a program, said as Skate's own errors are.

## Functions and constants {#functions-and-constants}

### refuse {#refuse}

```sk8
constant refuse = (diagnostics: Diagnostic[]): never
```

Stops the program with `diagnostics`.

Source: `packages/skate/diagnostics.sk8`
