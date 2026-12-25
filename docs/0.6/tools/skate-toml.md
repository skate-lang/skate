# skate.toml

A project is a folder that holds a `skate.toml`, a TOML file that you write by hand. It says what the program is, what it may reach, and how it runs in each deployment. Every setting but `[project] skate` is optional, so a `skate.toml` with only that line is a whole project:

```toml
[project]
skate = '0.6'
```

**`[project] skate` names the Skate that the project is written for**, the oldest version that runs it. Every command checks it before reading any code, and stops if it doesn't fit ([`skate`](skate-toml/project.md#skate)). The reference has a page for each table. It lists every setting, with what it does, the values it takes, its default, and where you write it.

## Its tables {#tables}

- **What the program is**, the same in every deployment:
  - [`[project]`](skate-toml/project.md), its code;
  - [`[package]`](skate-toml/package.md), for a library that others depend on;
  - [`[dependencies]`](skate-toml/dependencies.md), the packages it imports;
  - [`[packages]`](skate-toml/packages.md), how the project accepts those packages;
  - [`[scripts]`](skate-toml/scripts.md), the scripts that `skate run` knows by name.
- **What it may reach** ([*What a program may reach*](permissions.md)): [`[files]`](skate-toml/files.md), [`[network]`](skate-toml/network.md), [`[http]`](skate-toml/http.md), and [`[commands]`](skate-toml/commands.md). Write each at the top of the file for every profile. A profile can add its own entries, but never removes any.
- **How it runs**, set by each profile ([`[profiles]`](skate-toml/profiles.md)): [`[server]`](skate-toml/server.md), [`[limits]`](skate-toml/limits.md), [`[log]`](skate-toml/log.md), [`[websockets]`](skate-toml/websockets.md), [`[eventStreams]`](skate-toml/event-streams.md), [`[subscriptions]`](skate-toml/subscriptions.md), [`[timers]`](skate-toml/timers.md), [`[daemon]`](skate-toml/daemon.md), and the app's own values, [`[parameters]`](skate-toml/parameters.md).

`skate explain config` prints the annotated file: every setting, commented out, with what it does and its default. It comes from the same source as these pages. `skate check` reports an unknown or misspelt setting, and gives the closest name.

## Profiles {#profiles}

- **`skate.toml` says at the top what the program is, and in each profile how it runs.** `[project]` is the same everywhere, and so are the lists at the top that each profile adds to. Everything else belongs to a profile, one for each deployment: `[profiles.production.server] address = '0.0.0.0:8080'` changes the address that the server listens on in production. A `[server]`, `[limits]`, or `[log]` at the top is refused (E0704), because it would belong to no profile in particular.
- **`development` and `production` are built in**, with the defaults that the reference gives. (Development's log keeps `'debug'` and up, and an entry for every request.) So a `skate.toml` with only `[project] skate` works, and in a built-in profile you write only what you change. Profiles share nothing, so if both should have a setting, write it in both.
- **A profile you declare (`[profiles.qa.server]`) must set every setting** (E0705), so that you decide each one. The reference says, for each setting, whether a declared profile must write it. The lists are optional, because they add to the top-level ones. `[daemon]` and `[commands]` are optional too: a profile chooses to run in the background, or to run programs, by writing them.
- **`skate serve --profile <name>` picks a profile, and `production` is the default.** So if someone forgets the flag, the public never sees the development error pages: only the built-in `development` profile shows them, whatever a declared profile sets. `skate test` runs under `development` unless `--profile` names another ([*Profiles and profile parameters*](profiles.md)).

## Paths {#paths}

- **A path in `skate.toml` is relative to the folder that holds the file**, with `/` between folders: `[project] source`, or a dependency's `path`. The `entrypoint`s are relative to `source`.
- **A path that the program opens while it runs starts at the profile's [`workingDirectory`](skate-toml/profiles.md#workingDirectory)**: the file in `'sqlite:guestbook.sqlite'`, a `[files]` entry, or the [`[daemon]`](skate-toml/daemon.md) files. By default, that's the folder that holds `skate.toml`, or the folder that holds the `.sk8r` when you run one. It's never the directory that the server was started in. Under `skate test`, relative entries and paths start at the running test's own folder instead ([`skate test`](test.md)).
- **`embedFile` doesn't use `workingDirectory`.** It reads files when the program is compiled, from the folder that holds `skate.toml`.
- **A path that you write as a setting needs no [`[files]`](skate-toml/files.md) entry** (the server's socket, `workingDirectory`, the `[daemon]` files): the setting is the declaration.

## Which project a file belongs to {#which-project}

- **A project claims only the `.sk8` files under its `source` folder.** To find a file's project, Skate looks for a `skate.toml` in the file's folder and in each folder above it. If a `skate.toml`'s `source` doesn't hold the file, Skate ignores that `skate.toml` and continues the search above it.
- **A file outside every project's `source` belongs to no project**, like a file with no `skate.toml` above it. `skate check` and an editor check only its syntax, and `skate doc` has no import path to name its page by. So a repository can keep a `skate.toml` at its root for its scripts, with `source = 'tools'`, and the apps, examples, and test files beside `tools/` stay out of that project.
- **A folder that holds a `skate.toml` of its own is another project.** It's left out of the project above it, even inside that project's `source`. If its own `source` doesn't hold a file there, the file belongs to neither project. [`skate init`](init.md) can start a project anywhere except at another project's source folder itself, and says so when the new project is inside another project's `source`.
- **A source folder that holds a `skate.toml` of its own is refused** (E0777, which points at `source`), unless it's the project's own folder (`source = '.'`). The outer project would list every file there while the inner one claimed them, so the outer one would have no files of its own. Every command that loads the outer project stops on this error. The inner project loads as usual.
- **When you name a project, its `source` doesn't matter.** A folder that holds a `skate.toml`, or the file itself, names that project (`skate check .`, `skate serve ./shop`). `skate run <name>` and `skate package` name no project, so they use the nearest `skate.toml` above the folder you run them in, as git and cargo do. You can therefore run a root project's scripts by name from anywhere in the repository outside another project's folder.
