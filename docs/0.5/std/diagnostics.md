# @skate.diagnostics

```sk8
import @skate.diagnostics [SourceLocation, Label, Diagnostic, refuse];
```

Needs no [grants](../tools/grants.md).

Mistakes in a program's source, said as Skate's own errors are: a
[`SourceLocation`](#SourceLocation) names a file, a line and a column, and a library's
check that can only run as the program loads (a table the app fills
in, checked once it's whole) refuses the program with [`refuse`](#refuse) and
[`Diagnostic`](#Diagnostic)s that point at the app's lines. Most apps never import
it; a library with a startup check does.
`import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`@toString(SourceLocation)`](#@toString(SourceLocation)) · [`Diagnostic`](#Diagnostic) · [`Label`](#Label) · [`SourceLocation`](#SourceLocation) · [`SourceLocation.readCaller`](#SourceLocation.readCaller) · [`refuse`](#refuse)

## Recipes {#recipes}

#### A startup check {#startup-checks}

**Find, then refuse.** A library remembers where each entry was
written, with [`SourceLocation.readCaller`](#SourceLocation.readCaller) in the function the app
calls; a *finder* returns every problem as a `Diagnostic`, plain data
a test compares with `assertEqual`; and the function that ends the
table refuses with what was found, all at once:

```sk8
type Grant = { role: string, location: SourceLocation };
type Permissions = { grants: Grant[] };

constant allow = (self: Permissions, role: string): Permissions =>
    Permissions({ grants: [...self.grants, Grant({ role, location: SourceLocation.readCaller() })] });

constant findUnknownRoles = (self: Permissions, roles: string[]): Diagnostic[] =>
    self.grants.filter((grant) => roles.has(grant.role) == false).map((grant) => Diagnostic({
        code: 'unknownRole',
        message: `there's no role named {grant.role}`,
        primary: Label({ location: grant.location, message: 'granted here' }),
        notes: [`The roles are {roles.join(', ')}.`],
        help: `use one of those roles, or add {grant.role} to them`,
    }));

constant check = (self: Permissions, roles: string[]): Permissions => {
    constant found = self.findUnknownRoles(roles);
    refuse(found) if (found.length > 0);
    return self;
};
```

**Keep the checked value in a top-level constant**,
`constant permissions = Permissions({ grants: [] }).allow('editor').check(['editor']);`,
so the check runs as the program loads: a mistake stops the server
starting, a reload keeps the version serving, and `skate test` runs no
test, each showing the diagnostics with the app's lines
([Tools and the server](../tools/serve.md)). The guide
[Write a library's startup check](../guides/write-a-startup-check.md)
builds one end to end.

**A code is shown with who refused.** A diagnostic's `code` is a name
its author picks (`unknownRole`), and Skate puts the refusing
package's name in front of it, `@acme.access/unknownRole`, or `app`
for the app's own code, `app/unknownRole`: two packages' codes can't
collide, and none can pass for one of Skate's own (`E0692`). Document
each code in the doc comment of the function that refuses with it;
`skate explain` sends a reader there.

**Which tool for which mistake.**

- `refuse` when the program's source is wrong and you can say where
  (two routes conflict, a role is misspelt): the reader is whoever
  wrote the lines it points at.
- A `Result` when something outside the source is wrong (a missing
  setting, a database that's down): at the top level, `try` stops the
  load with it. See [`@skate.errors`](errors.md).
- `panic` when the library's own code reached a state it shouldn't:
  the reader is the library's author, with a stack.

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
program that called it, at the called name, as a stack trace points
at a call. In a library's `add`, called as `.add('alpha')` on line
15, it's that line, at `add`. **Call it in the function the app
calls**, and pass the location down to any helper: called one
function deeper, it points into the library's own source. Where
Skate's own code called that function (a handler the router runs),
it's a line of the standard library, `<@skate.http>:…`.

Panics in a function Skate itself called, with no line of the
program to give: a top-level constant's own expression, `main`, a
test.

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
shown under it there: `Label({ location, message: 'added again' })`.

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

One mistake in a program, said as Skate's own errors are:

- `code`, one word that says what's wrong: a letter, then letters,
  digits, `-` and `_`. Skate shows it after who refused
  (`@acme.table/duplicateRoute`). lowerCamelCase is the convention,
  but the casing is yours, so a code can match a column's
  `snake_case`; one written as a literal that isn't one word is E0778.
- `message`, the headline: one line saying what's wrong, with the
  reader's own names.
- `primary`, the line to change, and `related`, any lines that
  explain it (the one it clashes with).
- `notes`, the reason, a sentence each.
- `help`, what to do next: one is required, and any code in it must
  compile. A fix as edits a tool applies is **(later)**.

Text is shown as text: a line break in `message` or a label is a
space, and a control character is written as an escape.

## Functions and constants {#functions-and-constants}

### refuse {#refuse}

```sk8
constant refuse = (diagnostics: Diagnostic[]): never
```

Stops the program with `diagnostics`, every one of them at once. As
the program loads (a top-level constant, or the application's
`onStart`), it's refused, and each tool shows the diagnostics as a
checker error is, with the lines they point at. Anywhere else it's a
panic like any other: during a request, a 500, and the log shows the
diagnostics and says to keep the check in a top-level constant.

A call it can't say is a panic naming the mistake: no diagnostics, a
code that isn't a name, or an empty `message`, label or `help`.

Source: `packages/skate/diagnostics.sk8`
