# @skate.diagnostics

```sk8
import @skate.diagnostics [SourceLocation, Label, Diagnostic, refuse];
```

Needs no [permissions](../tools/permissions.md).

Mistakes in a program's source, reported as Skate's own errors are.
A [`SourceLocation`](#SourceLocation) names a file, a line, and a column. Some of a
library's checks can run only as the program loads, such as a check
of a table that the app fills in. Such a check refuses the program
with [`refuse`](#refuse) and [`Diagnostic`](#Diagnostic)s that point at the app's lines. Most
apps never import this file; a library with a startup check does.
`import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`@toString(SourceLocation)`](#@toString(SourceLocation)) · [`Diagnostic`](#Diagnostic) · [`Label`](#Label) · [`SourceLocation`](#SourceLocation) · [`SourceLocation.readCaller`](#SourceLocation.readCaller) · [`refuse`](#refuse)

## Recipes {#recipes}

#### A startup check {#startup-checks}

**Find, then refuse.** A startup check has three parts:

- The function that the app calls records where each entry was
  written, with [`SourceLocation.readCaller`](#SourceLocation.readCaller).
- A *finder* is a function that returns every problem as a
  `Diagnostic`, which is plain data that a test compares with
  `assertEqual`.
- The function that ends the table refuses with everything the
  finder found, all at once.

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

**Keep the checked value in a top-level constant**, so that the
check runs as the program loads:
`constant permissions = Permissions({ grants: [] }).allow('editor').check(['editor']);`.
A mistake then stops the server from starting, a reload keeps the
version that's serving, and `skate test` runs no test. Each one
shows the diagnostics with the app's lines
([Tools and the server](../tools/serve.md)). The guide
[Write a library's startup check](../guides/write-a-startup-check.md)
builds one from start to finish.

**Skate shows a code with the name of who refused.** A diagnostic's
`code` is a name that its author chooses (`unknownRole`). Skate puts
the refusing package's name in front of it,
`@acme.access/unknownRole`, or `app` for the app's own code,
`app/unknownRole`. So two packages' codes can't collide, and no code
can look like one of Skate's own (`E0692`). Document each code in
the doc comment of the function that refuses with it, because
`skate explain` sends a reader there.

**Which tool for which mistake.**

- Use `refuse` when the program's source is wrong and you can say
  where (two routes conflict, or a role is misspelt). The reader is
  whoever wrote the lines it points at.
- Use a `Result` when something outside the source is wrong (a
  missing setting, or a database that's down). At the top level,
  `try` stops the load with it. See [`@skate.errors`](errors.md).
- Use `panic` when the library's own code reached a state that it
  shouldn't. The reader is the library's author, who gets a stack.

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
(`src/index.sk8`), and the line and column there, each counted from 1.
In a template, `{location}` writes `src/index.sk8:15:6`, as an error
points at a line. `@skate.http`'s `router.routes` uses one to say
where each route was added.

#### SourceLocation.readCaller {#SourceLocation.readCaller}

```sk8
constant SourceLocation.readCaller = (): SourceLocation
```

Where the function that calls this was called from: the line of the
program that called it, at the called name, as a stack trace points
at a call. In a library's `add`, called as `.add('alpha')` on line
15, it's that line, at `add`. **Call this in the function that the
app calls**, and pass the location to any helper. If a helper calls
it instead, the location points into the library's own source. If
the standard library's own code called the function (a handler that
the router runs), the location is a line of the standard library,
`<@skate.http>:…`.

Panics in a function that Skate itself called, because there's no
line of the program to give: a top-level constant's own expression,
`main`, or a test.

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

A line of the program that a [`Diagnostic`](#Diagnostic) points at, and a few words
to show under it: `Label({ location, message: 'added again' })`.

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

One mistake in a program, reported as Skate's own errors are:

- `code`, one word that says what's wrong: a letter, then letters,
  digits, `-`, and `_`. Skate shows it after the name of who refused
  (`@acme.table/duplicateRoute`). The convention is lowerCamelCase,
  but the casing is yours to choose, so a code can match a column's
  `snake_case`. A code written as a literal that isn't one word is
  E0778.
- `message`, the headline: one line that says what's wrong, with the
  reader's own names.
- `primary`, the line to change, and `related`, any lines that
  explain it (such as the one it conflicts with).
- `notes`, the reason, with one sentence in each.
- `help`, what to do next. It's required, and any code in it must
  compile. A fix as edits that a tool applies is **(later)**.

Text is shown as text: a line break in `message` or a label becomes
a space, and a control character is written as an escape.

## Functions and constants {#functions-and-constants}

### refuse {#refuse}

```sk8
constant refuse = (diagnostics: Diagnostic[]): never
```

Stops the program with all of `diagnostics` at once. If the program
is still loading (in a top-level constant, or the application's
`onStart`), Skate refuses it, and each tool shows the diagnostics as
it shows a checker error, with the lines they point at. Anywhere
else, it's a panic like any other. During a request, that's a 500,
and the log shows the diagnostics and says to keep the check in a
top-level constant.

A call that Skate can't report is a panic that names the mistake: no
diagnostics, a code that isn't a name, or an empty `message`, label,
or `help`.

Source: `packages/skate/diagnostics.sk8`
