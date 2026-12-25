# [package]

`[package]` makes the project a library that other projects can depend on: its name, its version, the files that other projects may import, and the permissions that its own code needs. Write it once, at the top of the file, never per profile. Skate refuses a mistake in it (E0712), and says what to write. For how Skate fetches, allows, and locks a library, read [*Packages*](../packages.md).

```toml
[package]
name = '@acme.billing'
version = '1.4.0'
exports = ['index', 'money']
capabilities = ['network']
```

**On this page:** [`name`](#name) · [`version`](#version) · [`exports`](#exports) · [`capabilities`](#capabilities)

## name {#name}

The library's name, `@scope.name`. Other projects import the library by this name, and list it in their [`[dependencies]`](dependencies.md). The scope `@skate` belongs to the standard library, so Skate refuses it. By convention, name code that you never publish `@local.<name>` ([*Path dependencies*](../packages.md#path-dependencies)).

- **Value:** Text: `@` and two parts joined by a `.`. Each part has lowercase letters, digits, and dashes, and starts with a letter: `'@acme.billing'`.
- **Required.**

## version {#version}

The library's exact version. Before `1.0`, a new minor version may break the code that uses the library. From `1.0` on, only a new major version may.

- **Value:** Text: three numbers without leading zeros, `MAJOR.MINOR.PATCH`: `'1.4.0'`.
- **Required.**

## exports {#exports}

The files that other projects may import. They can't import any other file. Write each file's path relative to `[project] source`, without `.sk8`, and with `.` between folders:

- `'index'` is the file that `import @acme.billing [total];` reads.
- `'money'` is the file that `import @acme.billing.money [Money];` reads.
- `'lib.money'` is the file `lib/money.sk8`.

- **Value:** A list of text, at least one: `['index', 'money']`.
- **Required.**

## capabilities {#capabilities}

The permissions that the library's own code needs. `skate check` and `skate package` compare this list with the code. For what each permission covers, read [*Packages*](../packages.md).

- **Value:** A list of text, each `'environment'`, `'network'`, `'files'`, `'commands'`, `'log'`, or `'crypto'`.
- **Default:** `[]`, for code that needs none of them.
