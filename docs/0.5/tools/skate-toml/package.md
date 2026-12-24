# [package]

`[package]` makes the project a library that other projects can depend on: its name, its version, the files a dependent may import, and the capabilities its own code needs. It's written once, at the top of the file, never per profile. How a library is fetched, granted and locked is on [*Packages*](../packages.md). A mistake in it is refused (E0712), saying what to write.

```toml
[package]
name = '@acme.billing'
version = '1.4.0'
exports = ['index', 'money']
capabilities = ['network']
```

**On this page:** [`name`](#name) · [`version`](#version) · [`exports`](#exports) · [`capabilities`](#capabilities)

## name {#name}

The name dependents import the library by, and list it under in their [`[dependencies]`](dependencies.md): `@scope.name`. `@skate` is the standard library's, so it's refused. Name code that's never published `@local.<name>`, by convention ([*Path dependencies*](../packages.md#path-dependencies)).

- **Value:** Text: `@` and two parts joined by a `.`, each lowercase letters, digits and dashes with a letter first: `'@acme.billing'`.
- **Required.**

## version {#version}

The library's version, one exact version. `0.x` is allowed: below `1.0` a minor change may break, above it only a major one may.

- **Value:** Text: three numbers without leading zeros, `MAJOR.MINOR.PATCH`: `'1.4.0'`.
- **Required.**

## exports {#exports}

The files a dependent may import, by their paths relative to `[project] source`, without `.sk8` and with `.` between folders: `'index'` is what `import @acme.billing [total];` reaches, `'money'` is `import @acme.billing.money [Money];`, and `'lib.money'` is the file `lib/money.sk8`. Nothing else can be imported.

- **Value:** A list of text, at least one: `['index', 'money']`.
- **Required.**

## capabilities {#capabilities}

What the library's own code needs, which `skate check` and `skate package` confirm from the code: what each one covers is on [*Packages*](../packages.md).

- **Value:** A list of text, each `'environment'`, `'network'`, `'files'`, `'commands'`, `'log'` or `'crypto'`.
- **Default:** `[]`, for code that needs none of them.
