# Write a library's startup check

A library whose app fills in a table (routes, permissions, jobs) can check the whole table once, as the program loads, and refuse to start with an error that points at the app's own lines, the way Skate's router refuses two routes that conflict (E0692). This guide builds one: a permissions table checked against the app's roles. The worked example is `corpus/test/startup_check`, which `skate test` runs. The rules are in [`@skate.diagnostics`](../std/diagnostics.md).

## What you're building {#what-you-are-building}

The app writes its permissions where it declares them, in a top-level constant, and `check` ends the table:

<!-- example: corpus/test/startup_check/src/index.sk8 -->
```sk8
import lib.permissions [Permissions];

/// The app's permissions, checked as it loads.
export constant permissions = Permissions.create()
    .allow('editor', 'posts.write')
    .allow('admin', 'posts.delete')
    .check(['reader', 'editor', 'admin']);

export constant main = (): void => {};
```

A top-level constant is computed as the program loads ([Files and imports](../language/files-and-imports.md)), so a grant to a role that isn't one stops the program before it serves anything, and nothing has to check it at request time.

## Give the check a moment {#give-the-check-a-moment}

`check` returns the table the rest of the library takes, so a table nobody checked can't be used. In a real library make the checked type `opaque`, so it can be built only by `check`, as `@skate.http`'s `Routes` is finished into a `Router`, the only value with `dispatch` ([opaque types](../language/records.md#opaque-types)). The example keeps a plain record to stay short.

## Remember where each entry was written {#remember-where}

Call [`SourceLocation.readCaller()`](../std/diagnostics.md#SourceLocation.readCaller) in the exported function the app calls, here `allow`, and keep the location with the entry. It gives the line that called `allow`, at the name `allow`. Called one function deeper it would point into your own file instead, so a helper takes the location as a parameter rather than reading it again.

## Find every problem, then refuse {#find-then-refuse}

A *finder* returns every problem as a [`Diagnostic`](../std/diagnostics.md#Diagnostic), and raises nothing; `check` refuses with what it found, all at once:

<!-- example: corpus/test/startup_check/src/lib/permissions.sk8 -->
```sk8
//! Who may do what, written in the app's code and checked against its
//! roles as the program loads: a library's startup check, found by a
//! finder its tests call with `assertEqual`.

import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];

type Grant = { role: string, action: string, location: SourceLocation };

/// Grants added with `allow`, checked by `check`.
export type Permissions = { grants: Grant[] };

/// No grants yet.
export constant Permissions.create = (): Permissions => Permissions({ grants: [] });

/// A copy that allows `action` to `role`, remembering the line that
/// called `allow`.
export constant allow = (self: Permissions, role: string, action: string): Permissions => Permissions({
    grants: [...self.grants, Grant({ role, action, location: SourceLocation.readCaller() })],
});

/// Each grant to a role that isn't in `roles` (`unknownRole`).
export constant findUnknownRoles = (self: Permissions, roles: string[]): Diagnostic[] =>
    self.grants.filter((grant) => roles.has(grant.role) == false).map((grant) => Diagnostic({
        code: 'unknownRole',
        message: `{grant.action} is allowed to the role {grant.role}, which isn't a role`,
        primary: Label({ location: grant.location, message: `no role named {grant.role}` }),
        notes: [`The roles are {roles.join(', ')}.`],
        help: `use one of those roles, or add {grant.role} to the roles`,
    }));

/// The permissions, once every grant names a role in `roles`: refuses
/// the program with `unknownRole` otherwise.
export constant check = (self: Permissions, roles: string[]): Permissions => {
    constant found = self.findUnknownRoles(roles);
    refuse(found) if (found.length > 0);
    return self;
};
```

Finding and refusing apart is what lets a check report every problem at once, lets several finders share one `refuse` (concatenate their arrays), and lets a test compare what was found.

## Write the diagnostic for the person reading it {#write-the-diagnostic}

The reader is the app's developer, who knows their own names and not your library's insides. Hold each field to [Skate's own rules for a diagnostic](../about/principles.md):

- the `message` is one line saying what's wrong in their names: the action and the role, not "invalid grant";
- the `primary` label is on the line they'll change, and a `related` label on any line it clashes with (a route added twice points back at the first);
- a `note` gives the reason in a sentence;
- the `help` says what to do next, with their names, and any code in it compiles.

## Name the code and document it {#codes}

The `code` is one word that says what's wrong (`unknownRole`): a letter, then letters, digits, `-` and `_`, in lowerCamelCase by convention. Skate shows it after your package's name, `@acme.access/unknownRole`, or after `app` while the check is the app's own code, so you never write the prefix; a literal code that isn't one word is refused when the program is checked (E0778). Say what each code means in the doc comment of the function that refuses with it, as `findUnknownRoles` and `check` do: that's where [`skate explain`](../tools/check.md) sends a reader who looks your code up.

## Test it {#test-it}

Call the finder and compare what it found with `assertEqual`. Compare the codes, messages and lines you mean to promise, not whole `Diagnostic`s, so a reworded note doesn't break a test:

<!-- example: corpus/test/startup_check/src/lib/permissions.test.sk8 -->
```sk8
import @skate.test [test, assertEqual];
import lib.permissions [Permissions];

test('a grant to a role that is not one is found, at the line that granted it', () => {
    constant found = Permissions.create()
        .allow('editor', 'posts.write')
        .allow('edtor', 'posts.delete')
        .findUnknownRoles(['reader', 'editor']);
    assertEqual(found.map((diagnostic) => diagnostic.code), ['unknownRole']);
    assertEqual(
        found.map((diagnostic) => diagnostic.message),
        ['posts.delete is allowed to the role edtor, which isn\'t a role'],
    );
    assertEqual(found.map((diagnostic) => diagnostic.primary.location.line), [7]);
});

test('grants to known roles find nothing', () => {
    constant found = Permissions.create()
        .allow('editor', 'posts.write')
        .findUnknownRoles(['editor']);
    assertEqual(found.length, 0);
});
```

The codes in a test are your library's own names, `unknownRole`: the prefix is added only when `refuse` shows them. There's no need for a test that `check` refuses; it's one line over the finder.

## Which tool for which mistake {#which-tool}

`refuse` is for a mistake in the app's source that you can point at. A problem with the deployment (a missing setting, a service that's down) is a `Result`, and a state your own code shouldn't reach is a `panic`: [`@skate.diagnostics`](../std/diagnostics.md#startup-checks) has the three side by side.

## What the user of your library sees {#what-users-see}

Given `.allow('edtor', 'posts.delete')` on line 6, `skate test`, `skate serve`, a reload and `skate run` each stop with the diagnostic, as `skate check` shows an error:

```text
error[app/unknownRole]: posts.delete is allowed to the role edtor, which isn't a role
  ╭▸ src/index.sk8:6:6
  │
6 │     .allow('edtor', 'posts.delete')
  │      ━━━━━ no role named edtor
  │
  ├ note: The roles are reader, editor, admin.
  ╰ help: use one of those roles, or add edtor to the roles
```

`skate serve` then says `not starting: computing the top-level values stopped`, and a reload keeps the version that was serving ([Reloading](../tools/reloading.md)). A check in the application's `onStart` stops the start the same way. A table built inside a handler is checked on every request instead: a refusal there is a 500, and the log shows the diagnostic and says to keep the check in a top-level constant ([The request lifecycle](../tools/request-lifecycle.md)).

## A router's `finish` {#a-router}

The same shape makes a small router refuse a route added twice, with two labels, one on each `add`:

```sk8
import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];

type Route = {
    method: string,
    path: string,
    handler: (request: Request, response: Response) => Result<Response, Error>,
    location: SourceLocation,
};

/// Routes as they're added, with `add`; `finish` checks them.
export type Table = { routes: Route[] };

/// A table `finish` checked: the only one the rest of the library takes.
export type Router = { routes: Route[] };

/// A copy with one more route, remembering the app's line that added it.
export constant add = (
    self: Table,
    method: string,
    path: string,
    handler: (request: Request, response: Response) => Result<Response, Error>,
): Table => {
    constant location = SourceLocation.readCaller();
    return Table({ routes: [...self.routes, Route({ method, path, handler, location })] });
};

/// Every route added twice (`duplicateRoute`): at the `add` that added
/// it again, pointing back at the one that added it first.
export constant findDuplicates = (self: Table): Diagnostic[] => {
    mutable first: Map<string, SourceLocation> = Map();
    mutable found: Diagnostic[] = [];
    for (constant route in self.routes) {
        constant key = `{route.method} {route.path}`;
        constant earlier = first[key];
        if (earlier == null) {
            first.set(key, route.location);
            continue;
        }
        found.push(
            Diagnostic({
                code: 'duplicateRoute',
                message: `the route \`{key}\` is added twice`,
                primary: Label({ location: route.location, message: `adds \`{key}\` again` }),
                related: [Label({ location: earlier, message: 'first added here' })],
                notes: [
                    'A request goes to the first route that matches it, so the second could never run.',
                ],
                help: 'remove one of the two, or change its path',
            }),
        );
    }
    return found;
};

/// The router for this table, once no route is in it twice: refuses the
/// program with `duplicateRoute` otherwise.
export constant finish = (self: Table): Router => {
    constant found = self.findDuplicates();
    refuse(found) if (found.length > 0);
    return Router({ routes: self.routes });
};
```

An app that adds `GET /entries` on lines 10 and 12 sees:

```text
error[app/duplicateRoute]: the route `GET /entries` is added twice
   ╭▸ src/index.sk8:12:6
   │
10 │     .add('GET', '/entries', handleEntry)
   │      ─── first added here
11 │     .add('GET', '/about', handleAbout)
12 │     .add('GET', '/entries', handleAbout)
   │      ━━━ adds `GET /entries` again
   │
   ├ note: A request goes to the first route that matches it, so the second could never run.
   ╰ help: remove one of the two, or change its path
```
