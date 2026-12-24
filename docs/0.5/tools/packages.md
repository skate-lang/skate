# Packages

A project uses other people's code as **packages**: libraries listed in its `skate.toml` and fetched from git (a registry is **(later)**), or read in place from a folder beside it ([*Path dependencies*](#path-dependencies)). A library is a project with a `[package]` table:

```toml
[package]
name = '@acme.billing'
version = '1.4.0'
exports = ['index', 'money']
capabilities = ['network']
```

- **Its name** is `@scope.name`; `@skate` is the standard library's, and `@local` is for code that's never published. **Its version** is exact, `MAJOR.MINOR.PATCH`, and `0.x` is allowed: below `1.0` a minor change may break, above it only a major one may.
- **`exports`** lists the files dependents may import: `import @acme.billing [total];` reaches its `index.sk8`, `import @acme.billing.money [Money];` its `money.sk8`, and nothing else. An exported declaration can't show a type from a file that isn't exported (E0221). A package's own files import each other by their paths inside it.
- **`capabilities`** says what its code needs by itself, and `skate check` and `skate package` confirm it from the code: `environment` (reading environment variables, a profile's parameters or its name: `readProfileName()` lets code behave one way in production and another under `skate test`, so a package that does it needs `environment` and a project granting it sees that; a package that makes a `SessionStore` reads it for `secure`), `network` (making an HTTP client with `HttpClient.configure`) and `files` (opening a file with `FileReader.open` or `FileWriter.open`, reading one with `File.read`, removing one with `File.remove`, or listing a folder with `File.list`; opening a database with `Database.configure` needs both, since its URL decides which), `commands` (naming a program to run with `Command.configure`), `log`, `crypto`. Using a value the app hands it, such as a `Database` the app configured, needs nothing. Neither does writing to standard output or error (`print`, `stdout`, `stderr`), which reaches no file, network or secret. A package that needs none is **pure**. This is sound because only the standard library may declare a `native`: a package has no other way to reach the machine.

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
- **`skate.lock`** records exactly which code that is: each package's version, commit, tree hash and capabilities ([the lock file](lock-file.md)). It's JSON, since a program writes it rather than a person (Skate's files people write are TOML), laid out so the same lock is always the same bytes and a change is a small diff. It's committed, and written only by `skate package`. `skate check`, `test`, `serve` and `build` read packages from the per-user cache (`~/.skate/packages`, or `$SKATE_HOME/packages`), checking each against its hash, and never fetch; a path dependency is read from its folder.
- **No install scripts**: fetching a package only writes its files. Nothing it contains runs until the program does.

The commands:

- **`skate package add @acme.billing <git url> [1.4.0]`** adds a package or changes its version (the newest accepted version when none is given). It shows what the package needs, with the call and line that need each capability, and asks to allow it; without a terminal, `--allow network,files` grants them. **`skate package add @local.shared --path ../shared`** adds a library from its folder instead.
- **`skate package remove @acme.billing`**.
- **`skate package fetch`** puts every locked package in the cache, writing the lock if it's missing.
- **`skate package upgrade`** reports newer versions and changes nothing; `--write` moves each dependency to its newest compatible version. A version that needs a capability it didn't is shown in a block that can't be missed, and isn't accepted until it's granted again.
- **`minimumReleaseAge`** refuses a version younger than it (7 days by default; `'0s'` turns it off), against releases hijacked and pulled within days. A git tag's date is set by its author, so every command says the age can't be trusted the way a registry's will. `skate package add … --skip-release-age` accepts one version early, for testing; the lock records it for that version only.
- **Checking a new version's exported API against its version number** (a breaking change needs a new major) is **(later)**.

## Path dependencies {#path-dependencies}

A **path dependency** is a library read in place from a folder, for code that several apps in one repository share, or a library developed beside its app. It's listed with `path` where a package from git has `git` and a version, and imported, granted and checked like any package, with three differences:

- **No version.** It's read from its folder as it is now, by every command: an edit there is what the dependent's next `skate check`, `test`, `serve` or `build` reads, with nothing to fetch first. There's nothing to upgrade, and `skate package upgrade` says so.
- **No hash.** `skate.lock` records it by its name and folder alone ([the lock file](lock-file.md#path-dependencies)), since its files change with every edit, and it never goes through the package cache.
- **A capability change is caught by `skate check`, not by `upgrade`.** A package from git changes only when its version does, so `upgrade` is where a version that needs more stops. A library read in place can start needing a capability at any edit, so every `skate check` of each project that depends on it compares what its code needs, with everything it pulls in, against the dependency's `allow`, and fails until the dependent grants it, naming the call and the dependent's line to change (E0776). `skate check --write` never adds a grant.

```toml
# shared/skate.toml: the library.
[project]
skate = '0.5'

[package]
name = '@local.shared'
version = '0.0.0'
exports = ['index']
```

```toml
# app/skate.toml: an app that uses it.
[project]
skate = '0.5'

[dependencies]
'@local.shared' = { path = '../shared', allow = ['files'] }
```

- **The folder holds a library project**: a `skate.toml` with `[package]`, which gives the name it's imported by (`import @local.shared [slugify];`) and the files a dependent may import (E0775). The path is relative to the folder holding the dependent's `skate.toml` ([`path`](skate-toml/dependencies.md#path)).
- **The dependency's key is the library's own `[package] name`** (E0773), so every project and every import writes it the same way. Any name but `@skate` works. **Name code that's never published `@local.<name>`**, by convention; a library you mean to publish can carry its own namespace from the start, so that publishing it changes `path = …` to `git = …` and a version, and no import. An `@local` name can't come from git, and no published package may use one.
- **Both name the same Skate**: the library's `[project] skate` equals its dependent's (E0774), since it's compiled with it. This loosens once packages can name the oldest Skate they run on **(later)**.
- **Any project may have path dependencies**, an app or a library, and a library's own are found from its folder. **A project with one can't be published**: a package fetched from git whose `skate.toml` has a `path` dependency is refused, naming the line, and the registry will refuse one too **(later)**.
- **Its own dependencies join the dependent's**: the packages it lists from git are chosen with the dependent's, one version of each in the program, and locked in the dependent's `skate.lock`. One name has one source, so a name read from a folder can't also be asked for from git.
- **It stays its own project.** It embeds files from its own folder; its tests are its own, run by `skate test` in its folder and never by its dependents'; and its files belong to it, even inside a dependent's source folder ([*Which project a file belongs to*](skate-toml.md#which-project)). `skate check` of a dependent reports the library's errors as well, named by where the file is (`../shared/index.sk8`), since they stop the dependent too.
- **A built program holds its code**: `skate build` compiles it in, so the `.sk8r` runs without the folder, and records it with no hash and the capabilities its code needs.
- **`skate package add @local.shared --path ../shared`** reads the library's `skate.toml`, shows each capability its code needs with the call and line, asks to allow them or takes `--allow`, and writes the line; `skate package remove` removes it as any package.

[*Sharing code between apps in one repository*](../guides/share-code-between-apps.md) works through an example.
