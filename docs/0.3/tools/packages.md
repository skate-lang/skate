# Packages

A project uses other people's code as **packages**: libraries listed in its `skate.toml` and fetched from git (a registry is **(later)**). A library is a project with a `[package]` table:

```toml
[package]
name = '@acme.billing'
version = '1.4.0'
exports = ['index', 'money']
capabilities = ['network']
```

- **Its name** is `@scope.name`; `@skate` is the standard library's. **Its version** is exact, `MAJOR.MINOR.PATCH`, and `0.x` is allowed: below `1.0` a minor change may break, above it only a major one may.
- **`exports`** lists the files dependents may import: `import @acme.billing [total];` reaches its `index.sk8`, `import @acme.billing.money [Money];` its `money.sk8`, and nothing else. An exported declaration can't show a type from a file that isn't exported (E0221). A package's own files import each other by their paths inside it.
- **`capabilities`** says what its code needs by itself, and `skate check` and `skate package` confirm it from the code: `environment` (reading environment variables, a profile's parameters or its name: `readProfileName()` lets code behave one way in production and another under `skate test`, so a package that does it needs `environment` and a project granting it sees that; a package that makes a `SessionStore` reads it for `secure`), `network` (making an HTTP client with `HttpClient.configure`) and `files` (opening a file with `FileReader.open` or `FileWriter.open`, or removing one with `File.remove`; opening a database with `Database.configure` needs both, since its URL decides which), `commands` (naming a program to run with `Command.configure`), `log`, `crypto`. Using a value the app hands it, such as a `Database` the app configured, needs nothing. Neither does writing to standard output or error (`print`, `stdout`, `stderr`), which reaches no file, network or secret. A package that needs none is **pure**. This is sound because only the standard library may declare a `native`: a package has no other way to reach the machine.

A project lists what it uses in `[dependencies]`, each with one exact version (the tag `v1.4.0`) or one full commit, and the capabilities granted:

```toml
[dependencies]
'@acme.billing' = { git = 'https://example.com/acme/billing.git', version = '1.4.0', allow = ['network'] }

[packages]
minimumReleaseAge = '7d'
```

- **A project imports only what it lists**, and a package only what its own `skate.toml` lists.
- **One version of each package** is chosen by minimal version selection: every requirement is a minimum, and each package gets the newest version anything requires. Two versions that aren't compatible are an error, never two copies.
- **A grant covers the dependency and everything it pulls in**: a package reached through it must need no more than it was allowed (through several dependencies, no more than each allows).
- **`skate.lock`** records exactly which code that is: each package's version, commit, tree hash and capabilities ([the lock file](lock-file.md)). It's JSON, since a program writes it rather than a person (Skate's files people write are TOML), laid out so the same lock is always the same bytes and a change is a small diff. It's committed, and written only by `skate package`. `skate check`, `test`, `serve` and `build` read packages from the per-user cache (`~/.skate/packages`, or `$SKATE_HOME/packages`), checking each against its hash, and never fetch.
- **No install scripts**: fetching a package only writes its files. Nothing it contains runs until the program does.

The commands:

- **`skate package add @acme.billing <git url> [1.4.0]`** adds a package or changes its version (the newest accepted version when none is given). It shows what the package needs, with the call that needs each capability, and asks to allow it; without a terminal, `--allow network,files` grants them.
- **`skate package remove @acme.billing`**.
- **`skate package fetch`** puts every locked package in the cache, writing the lock if it's missing.
- **`skate package upgrade`** reports newer versions and changes nothing; `--write` moves each dependency to its newest compatible version. A version that needs a capability it didn't is shown in a block that can't be missed, and isn't accepted until it's granted again.
- **`minimumReleaseAge`** refuses a version younger than it (7 days by default; `'0s'` turns it off), against releases hijacked and pulled within days. A git tag's date is set by its author, so every command says the age can't be trusted the way a registry's will. `skate package add … --skip-release-age` accepts one version early, for testing; the lock records it for that version only.
- **Checking a new version's exported API against its version number** (a breaking change needs a new major) is **(later)**.
