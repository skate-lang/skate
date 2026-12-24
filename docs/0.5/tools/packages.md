# Packages

A project uses other people's code as **packages**: libraries listed in its `skate.toml`. Skate fetches a package from git (a registry is **(later)**), or reads it in place from a folder beside the project ([*Path dependencies*](#path-dependencies)). A library is a project with a `[package]` table:

```toml
[package]
name = '@acme.billing'
version = '1.4.0'
exports = ['index', 'money']
capabilities = ['network']
```

- **Its name** is `@scope.name`. `@skate` is the standard library's, and `@local` is for code that's never published.
- **Its version** is exact, `MAJOR.MINOR.PATCH`, and `0.x` is allowed. Below `1.0`, a minor change may break the code that uses it. Above `1.0`, only a major change may.
- **`exports`** lists the files that dependents may import. Here, `import @acme.billing [total];` reaches its `index.sk8`, `import @acme.billing.money [Money];` reaches its `money.sk8`, and dependents can import nothing else. An exported declaration can't show a type from a file that isn't exported (E0221). A package's own files import each other by their paths inside the package.
- **`capabilities`** says what the package's code needs by itself. `skate check` and `skate package` confirm the list from the code. The capabilities are:
  - `environment`: reading environment variables, a profile's parameters, or the profile's name. `readProfileName()` lets code behave one way in production and another under `skate test`, so a package that calls it needs `environment`, and a project that grants it sees that. A package that makes a `SessionStore` needs it too, because the store reads the profile's name for `secure`.
  - `network`: making an HTTP client with `HttpClient.configure`.
  - `files`: opening a file with `FileReader.open` or `FileWriter.open`, reading one with `File.read`, removing one with `File.remove`, or listing a folder with `File.list`.
  - `commands`: naming a program to run with `Command.configure`.
  - `log` and `crypto`.

  Opening a database with `Database.configure` needs both `network` and `files`, because its URL decides which one it uses.

  A package needs no capability to use a value that the app gives it, such as a `Database` that the app configured. It also needs none to write to standard output or error (`print`, `stdout`, `stderr`), which reaches no file, network, or secret. A package that needs no capability is **pure**. This is sound because only the standard library may declare a `native`: a package has no other way to reach the machine.

A project lists what it uses in `[dependencies]`. Each entry has one exact version (the tag `v1.4.0`) or one full commit, and the capabilities that the project grants:

```toml
[dependencies]
'@acme.billing' = { git = 'https://example.com/acme/billing.git', version = '1.4.0', allow = ['network'] }

[packages]
minimumReleaseAge = '7d'
```

- **A project imports only what it lists**, and a package only what its own `skate.toml` lists.
- **A program has one version of each package**, chosen by minimal version selection. Every requirement is a minimum, and each package gets the newest version that anything requires. If two versions aren't compatible, it's an error: a program never has two copies.
- **A grant covers the dependency and everything it depends on in turn.** A package reached through a dependency must need no more than that dependency was allowed. If the package is reached through several dependencies, it must need no more than each one allows.
- **`skate.lock` records exactly which code the project uses**: each package's version, commit, tree hash, and capabilities ([the lock file](lock-file.md)). Only `skate package` writes it, and you commit it. It's JSON, because a program writes it (the Skate files that people write are TOML). The same lock is always the same bytes, so a change is a small diff.
- **`skate check`, `test`, `serve`, and `build` never fetch a package.** They read packages from the per-user cache (`~/.skate/packages`, or `$SKATE_HOME/packages`), and check each one against its hash. They read a path dependency from its folder.
- **There are no install scripts.** When Skate fetches a package, it only writes the package's files. Nothing in the package runs until the program does.

The commands:

- **`skate package add @acme.billing <git url> [1.4.0]`** adds a package or changes its version. If you give no version, it takes the newest accepted one. It shows what the package needs, with the call and line that need each capability, and asks you to allow it. Without a terminal, `--allow network,files` grants them. **`skate package add @local.shared --path ../shared`** adds a library from its folder instead.
- **`skate package remove @acme.billing`** removes a package.
- **`skate package fetch`** puts every locked package in the cache, and writes the lock if it's missing.
- **`skate package upgrade`** reports newer versions and changes nothing. `--write` moves each dependency to its newest compatible version. If a version needs a capability that the old one didn't, the command shows it in a prominent block, and doesn't accept it until you grant the capability again.
- **`minimumReleaseAge`** refuses a version younger than the age you set (7 days by default; `'0s'` turns it off). It protects against releases that are hijacked and then withdrawn within days. A git tag's author sets its date, so every command says that the age can't be trusted the way a registry's will be. To accept one version early, for testing, use `skate package add … --skip-release-age`. The lock records this for that version only.
- **Checking a new version's exported API against its version number** (a breaking change needs a new major) is **(later)**.

## Path dependencies {#path-dependencies}

A **path dependency** is a library read in place from a folder. Use it for code that several apps in one repository share, or for a library that you develop beside its app. In `[dependencies]`, write `path` where a package from git has `git` and a version. You import and grant a path dependency like any package, and Skate checks it in the same way, with three differences:

- **It has no version.** Every command reads the library from its folder as it is now. After you edit it, the dependent's next `skate check`, `test`, `serve`, or `build` reads the edit, with nothing to fetch first. There's nothing to upgrade, and `skate package upgrade` says so.
- **It has no hash.** `skate.lock` records it by its name and folder alone ([the lock file](lock-file.md#path-dependencies)), because its files change with every edit. It never goes through the package cache.
- **`skate check` catches a capability change, not `upgrade`.** A package from git changes only when its version does, so `upgrade` stops on a version that needs more. A library read in place can start to need a capability at any edit. So every `skate check` of each project that depends on the library compares what its code needs, with everything it depends on in turn, against the dependency's `allow`. The check fails until the dependent grants the capability, and the error names the call and the line to change in the dependent (E0776). `skate check --write` never adds a grant.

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

- **The folder holds a library project**: a `skate.toml` with `[package]`. The table gives the name that you import the library by (`import @local.shared [slugify];`), and the files that a dependent may import (E0775). The path is relative to the folder that holds the dependent's `skate.toml` ([`path`](skate-toml/dependencies.md#path)).
- **The dependency's key is the library's own `[package] name`** (E0773), so every project and every import writes it the same way. Any name but `@skate` works. **By convention, name code that's never published `@local.<name>`.** An `@local` name can't come from git, and no published package may use one. If you mean to publish a library, give it your own namespace from the start. When you publish it, you then change `path = …` to `git = …` and a version, and no import.
- **Both name the same Skate**: the library's `[project] skate` must equal its dependent's (E0774), because the two are compiled together. This rule loosens once packages can name the oldest Skate they run on **(later)**.
- **Any project may have path dependencies**, an app or a library. A library's own path dependencies are found from its folder. **You can't publish a project that has one.** Skate refuses a package fetched from git whose `skate.toml` has a `path` dependency, and names the line. The registry will refuse one too **(later)**.
- **Its own dependencies join the dependent's.** Skate chooses the packages that the library lists from git together with the dependent's, one version of each in the program, and locks them in the dependent's `skate.lock`. One name has one source, so if a name is read from a folder, nothing can also ask for it from git.
- **It stays its own project:**
  - It embeds files from its own folder.
  - Its tests are its own. `skate test` runs them in its folder, and never in a dependent's.
  - Its files belong to it, even inside a dependent's source folder ([*Which project a file belongs to*](skate-toml.md#which-project)).
  - `skate check` of a dependent reports the library's errors as well, because they stop the dependent too. It names each file by where it is (`../shared/index.sk8`).
- **A built program holds its code.** `skate build` compiles the library in, so the `.sk8r` runs without the folder. The `.sk8r` records the library with no hash, and with the capabilities that its code needs.
- **`skate package add @local.shared --path ../shared`** reads the library's `skate.toml`, and shows each capability that its code needs, with the call and line. It asks you to allow them, or takes `--allow`, and then writes the line. `skate package remove` removes the library like any package.

For an example, read [*Sharing code between apps in one repository*](../guides/share-code-between-apps.md).
