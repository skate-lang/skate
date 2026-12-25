# [scripts]

A script that `skate run` knows by name (`skate run prune`), built into the `.sk8r` with the app. Its permissions add to the program's for that script only, from its `main` on: its top level needs none. A script that isn't declared still runs from a checkout, by its path, with the program's grants.

Each script has its own table, `[scripts.<name>]`, named by what `skate run` is given: `[scripts.prune]` is `skate run prune`.

**On this page:** [`entrypoint`](#entrypoint) · [`files`](#files) · [`network`](#network) · [`commands`](#commands) · [`daemon`](#daemon)

## entrypoint {#entrypoint}

The script's file, relative to `[project] source`, as `entrypoint` is: a `.sk8` file that exports `main`. Required.

- **Value:** Text: a path, with `/` between folders.
- **Where:** `[scripts.<name>]`.

```toml
[scripts.prune]
entrypoint = 'scripts/prune.sk8'
```

## files {#files}

`[scripts.<name>.files]`: Files this script may also open, added to `[files]` and the profile's own when it runs.

Its settings are those of [`[files]`](files.md): [`read`](files.md#read) and [`write`](files.md#write).

## network {#network}

`[scripts.<name>.network]`: Where this script may also connect, added to `[network]` and the profile's own when it runs.

Its settings are those of [`[network]`](network.md): [`destinations`](network.md#destinations).

## commands {#commands}

`[scripts.<name>.commands]`: Programs this script may also run, added to `[commands]` and the profile's own when it runs.

Its settings are those of [`[commands]`](commands.md): [`run`](commands.md#run).

## daemon {#daemon}

`[scripts.<name>.daemon]`: Where `skate run -d` keeps this script's files, relative to the profile's `workingDirectory`. Without them, `-d` takes `--log` and `--pid-file`. With them, those flags are refused.

### daemon.logFile {#daemon.logFile}

Where the script writes its log and its standard output and error in the background, adding to the end. Its last line says how it ended.

- **Value:** Text: a file, absolute or relative to the profile's [`workingDirectory`](profiles.md#workingDirectory).
- **Where:** `[scripts.<name>.daemon]`.

```toml
[scripts.prune]
entrypoint = 'scripts/prune.sk8'

[scripts.prune.daemon]
logFile = '/var/log/app/prune.log'
```

### daemon.pidFile {#daemon.pidFile}

The file that holds the script's process id while it runs. It's locked, so a second launch is refused while the first runs.

- **Value:** Text: a file, absolute or relative to the profile's [`workingDirectory`](profiles.md#workingDirectory).
- **Where:** `[scripts.<name>.daemon]`.

```toml
[scripts.prune]
entrypoint = 'scripts/prune.sk8'

[scripts.prune.daemon]
pidFile = '/run/app/prune.pid'
```
