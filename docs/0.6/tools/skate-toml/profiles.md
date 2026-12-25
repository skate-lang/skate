# [profiles]

How the program runs differs by deployment, so you set the rest per profile. `skate serve --profile <name>` picks one, and `production` is the default. `development` adds detailed error pages. You may declare more (`[profiles.qa.server]` and so on). A profile you declare must set every setting itself, because only these two have defaults.

A profile's sections are `[profiles.<name>.<section>]`, each on its own page: [`server`](server.md) · [`limits`](limits.md) · [`websockets`](websockets.md) · [`eventStreams`](event-streams.md) · [`log`](log.md) · [`timers`](timers.md) · [`subscriptions`](subscriptions.md) · [`daemon`](daemon.md) · [`network`](network.md) · [`files`](files.md) · [`http`](http.md) · [`html`](html.md) · [`commands`](commands.md) · [`parameters`](parameters.md). Its own settings, outside any section, are below, under `[profiles.<name>]`.

**On this page:** [`workingDirectory`](#workingDirectory)

## workingDirectory {#workingDirectory}

The folder where relative paths start when the program opens them while it runs, such as the file in `'sqlite:guestbook.sqlite'`. It's absolute, or relative to the default. The default is the folder that holds this file, or the folder that holds the `.sk8r` when you run one that `skate build` wrote. It's never the directory the server was started in. `~` isn't expanded, so it's refused. If the folder isn't there, `skate serve` and `skate test` don't start. Paths in `embedFile` don't use it: they're read when the program is compiled, from the folder that holds this file.

Relative [`[files]`](files.md) entries start at this folder too. Naming a folder here doesn't let the program open the files in it, and the path you write here needs no entry.

- **Value:** Text: a folder, absolute or relative, with `/` between folders.
- **Where:** `[profiles.<name>]`. Optional in a profile you declare.

```toml
[profiles.production]
workingDirectory = '/var/lib/app'
```
