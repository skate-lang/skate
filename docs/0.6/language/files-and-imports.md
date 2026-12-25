# Files and imports

- A `.sk8` **file** is the unit of code. There are no module objects or re-exports. Directories are path segments.
- `export` lets other files import a top-level declaration. `import lib.users [User, loadUser as load];` names the file by its dotted path from the source root, then lists the names it uses in brackets. There are no relative imports, wildcards, or default exports.
- **Packages** are imported by namespace and name, both after a single `@`, then an optional path to a file inside the package: `import @acme.billing [Invoice];`, `import @acme.billing.stripe [StripeClient];`. A namespace is an identity, such as an organisation or a user. The path of your own files never starts with `@`, so a package can't collide with them.
- **The standard library is the `@skate` packages**, which ship with Skate and are always available: `import @skate.http [Request, Response];`, `@skate.sql`, `@skate.html`, `@skate.json`, `@skate.test`. Its files can be in folders, as a package's can: `import @skate.http.websocket [WebSocket];`.
  - Official packages that don't ship with Skate will live under `@skate` too. Database drivers aren't among them, because `@skate.sql` has SQLite and PostgreSQL built in ([*Databases*](../std/sql.md)).
  - You list other packages in `skate.toml` ([Packages](../tools/packages.md)). Where they're stored never affects imports.
- `import` and `export` appear only at the top level of a file.
- **Built-in names** need no import: `Result`, `Error`, `ok`, `failure`, `Map`, `Set`, `Iterator`, `Text`, `Data`, `never`, `panic`, and the built-in types. Every other bare name is declared in the file or imported.
- A name is declared once per file (`self` functions once per type). Circular imports are allowed. Unused imports are a lint warning.

## Test files {#test-files}

<!-- fragment: calls a function the surrounding prose introduces -->
```sk8
import @skate.test [describe, test, assertEqual];

describe('users', () => {
    test('normalizes email', () => {
        assertEqual(normalizeEmail(' Ann@Example.com '), 'ann@example.com');
    });
});
```

Test files end in `.test.sk8`. Their top level may contain calls as well as declarations, and runs top to bottom.

**`skate test`** runs every test file of a project, each `test(…)` under its own time and memory limits. It loads the test files, the entrypoint, and the files they reach by import, so a test can import a file the app doesn't. A file that none of them reaches isn't loaded, and `skate check` reports its errors.

A failed assertion panics and fails that test (the others still run), and the report shows its trace. `assert(condition)` fails when the condition is `false`, and says only that. To see what the values were, use `assertEqual(actual, expected)`, which shows both and, for records, the fields that differ. `assert` doesn't look inside its condition: evaluating the condition anywhere else would behave the same.

## Scripts {#scripts}

A **script** is an ordinary `.sk8` file that exports `main`. **`skate run`** runs it once. Use a script for migrations, scheduled jobs, admin commands, and the jobs you'd do with PHP's command line.
