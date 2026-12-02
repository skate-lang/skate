# [profiles]

How the program runs differs by deployment, so the rest is set per profile. `skate serve --profile <name>` picks one, and `production` is the default; `development` adds detailed error pages. You may declare more (`[profiles.qa.server]` and so on), and a profile you declare must set every setting itself: only these two have defaults.

A profile's sections are `[profiles.<name>.<section>]`, each on its own page: [`server`](server.md) · [`limits`](limits.md) · [`websockets`](websockets.md) · [`eventStreams`](event-streams.md) · [`log`](log.md) · [`timers`](timers.md) · [`subscriptions`](subscriptions.md) · [`daemon`](daemon.md) · [`network`](network.md) · [`files`](files.md) · [`http`](http.md) · [`html`](html.md) · [`commands`](commands.md) · [`parameters`](parameters.md). Its own settings, outside any section, are below, under `[profiles.<name>]`.

**On this page:** [`workingDirectory`](#workingDirectory)

## workingDirectory {#workingDirectory}

The folder that relative paths the program opens while it runs start from, such as the file in `'sqlite:guestbook.sqlite'`: absolute, or relative to the default. The default is the folder holding this file, or the folder holding the `.sk8r` when running one that `skate build` wrote; never the directory the server was started in. `~` isn't expanded, so it's refused. A folder that isn't there stops `skate serve` and `skate test` from starting. Paths in `embedFile` don't use it: they're read when the program is compiled, from the folder holding this file.

Relative [`[files]`](files.md) entries start at it too, but it isn't granted by being it, and a path written here needs no entry.

- **Value:** Text: a folder, absolute or relative, with `/` between folders.
- **Where:** `[profiles.<name>]`. Optional in a profile you declare.

```toml
[profiles.production]
workingDirectory = '/var/lib/app'
```
