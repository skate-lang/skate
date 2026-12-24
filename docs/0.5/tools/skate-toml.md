# skate.toml

A project is a folder holding a `skate.toml`, written in TOML by hand: it says what the program is, what it may reach, and how it runs in each deployment. Every setting but `[project] skate` is optional, so a `skate.toml` holding only that line is a whole project:

```toml
[project]
skate = '0.5'
```

**`[project] skate` names the Skate the project is written for**, the oldest version that runs it, and every command stops on it before reading any code ([`skate`](skate-toml/project.md#skate)). The reference, a page for each table, lists every setting, with what it does, the values it takes, its default and where it's written.

## Its tables {#tables}

- **What the program is**, the same in every deployment: [`[project]`](skate-toml/project.md), its code; [`[package]`](skate-toml/package.md), for a library others depend on; [`[dependencies]`](skate-toml/dependencies.md), the packages it imports, and [`[packages]`](skate-toml/packages.md), how they're accepted; [`[scripts]`](skate-toml/scripts.md), the scripts `skate run` knows by name.
- **What it may reach** ([*What a program may reach*](grants.md)): [`[files]`](skate-toml/files.md), [`[network]`](skate-toml/network.md), [`[http]`](skate-toml/http.md) and [`[commands]`](skate-toml/commands.md). Each is written at the top for every profile, and a profile adds its own, never removes.
- **How it runs**, a profile's own ([`[profiles]`](skate-toml/profiles.md)): [`[server]`](skate-toml/server.md), [`[limits]`](skate-toml/limits.md), [`[log]`](skate-toml/log.md), [`[websockets]`](skate-toml/websockets.md), [`[eventStreams]`](skate-toml/event-streams.md), [`[subscriptions]`](skate-toml/subscriptions.md), [`[timers]`](skate-toml/timers.md), [`[daemon]`](skate-toml/daemon.md), and the app's own values, [`[parameters]`](skate-toml/parameters.md).

`skate explain config` prints the annotated file, every setting with what it does and its default, commented out, from the same source as these pages. `skate check` reports unknown or misspelt settings, with the closest name.

## Profiles {#profiles}

- **`skate.toml` says what the program is at the top, and how it runs per profile.** `[project]` is the same everywhere, and so are the lists at the top that each profile adds to; everything else belongs to a profile, one per deployment: `[profiles.production.server] address = '0.0.0.0:8080'` changes the port the server listens on in production. A `[server]`, `[limits]` or `[log]` at the top is refused (E0704), since it would belong to no profile in particular.
- **`development` and `production` are built in**, with the defaults the reference gives (development's log keeps `'debug'` and up, and an entry for every request), so a `skate.toml` holding only `[project] skate` works and a built-in profile writes only what it changes. Nothing is shared between profiles, so a setting both should have is written in both.
- **A profile you declare (`[profiles.qa.server]`) must set every setting** (E0705), so each is a decision its author made. The reference says, for each setting, whether a declared profile must write it: the lists, which add to the top-level ones, are optional, and so are `[daemon]` and `[commands]`, since running in the background or running programs is a choice a profile makes by writing them.
- **`skate serve --profile <name>` picks one, and `production` is the default**, so a forgotten flag can't put the development error pages in front of the public: only the built-in `development` profile shows them, whatever a declared profile sets. `skate test` runs under `development` unless `--profile` names another ([*Profiles and parameters*](profiles.md)).

## Paths {#paths}

- **A path in `skate.toml` is relative to the folder holding it**, with `/` between folders: `[project] source`, a dependency's `path`. The `entrypoint`s are relative to `source`.
- **A path the program opens while it runs starts at the profile's [`workingDirectory`](skate-toml/profiles.md#workingDirectory)**: the file in `'sqlite:guestbook.sqlite'`, a `[files]` entry, the [`[daemon]`](skate-toml/daemon.md) files. By default that's the folder holding `skate.toml`, or the `.sk8r` when running one, and never the directory the server was started in. Under `skate test`, relative entries and paths start at the running test's own folder instead ([`skate test`](test.md)).
- **`embedFile` doesn't use it**: it reads when the program is compiled, from the folder holding `skate.toml`.
- **A path written as a setting needs no [`[files]`](skate-toml/files.md) entry** (the server's socket, `workingDirectory`, the `[daemon]` files): the setting is the declaration.

## Which project a file belongs to {#which-project}

- **A project claims only the `.sk8` files under its `source` folder.** A file's project is found by looking for a `skate.toml` in its folder and each folder above it, and one whose `source` doesn't hold the file is passed over as if it weren't there: the search carries on above it. A file outside every project's `source` belongs to none, as a file with no `skate.toml` above it does: `skate check` reads only its syntax, `skate doc` has no import path to name its page by, and an editor checks only its syntax. So a repository can keep a `skate.toml` at its root for its scripts, with `source = 'tools'`, and the apps, examples and test files beside `tools/` stay out of it.
- **A folder holding a `skate.toml` of its own is another project**, left out of the one above it even inside that one's `source`, and a file there that its own `source` doesn't hold belongs to neither. [`skate init`](init.md) starts one anywhere but at another project's source folder itself, and says so when it's inside another project's `source`. **A source folder holding a `skate.toml` of its own is refused** (E0777, pointing at `source`), other than the project's own folder (`source = '.'`): the outer project would list every file there while the inner one claimed them, and have none of its own. Every command that loads the outer project stops on it; the inner one loads as usual.
- **Naming a project is another matter.** A folder holding a `skate.toml`, or the file itself, names that project whatever its `source` holds (`skate check .`, `skate serve ./shop`). A command run in a folder that names no project, `skate run <name>` or `skate package`, means the nearest `skate.toml` above the folder, as git and cargo find theirs, so a root project's scripts run by name from anywhere in the repository outside another project's folder.
