# [commands]

- **`[commands]`**: The programs that this program may run with `Command`, for every profile. With none, it runs no program at all. Once a listed program starts, it's outside every check that Skate makes: it reads any file its user can, and connects anywhere. This list says which programs may run, not what they do.
- **`[profiles.<name>.commands]`**: The programs this profile may also run, added to the top-level `[commands] run`, and how many may run at once.
- **`[scripts.<name>.commands]`**: Programs this script may also run, added to `[commands]` and the profile's own when it runs.

**On this page:** [`run`](#run) · [`maximum`](#maximum)

## run {#run}

Programs that this program may run. Each is a bare name (`'git'`), which the server finds on `PATH` once as it starts and never looks up again, or an absolute path (`'/usr/bin/convert'`). `Command.configure` must be given exactly an entry. No patterns, `~`, or `..`. If a listed program isn't found, the server refuses to start. A profile's list adds to this one.

[*Commands*](../permissions.md#commands) says what a listed program may then do, and what this program sees when one isn't listed.

- **Value:** A list of text, each a program's bare name or its absolute path: `['git', '/usr/bin/convert']`.
- **Default:** `[]`
- **Where:** `[commands]`, `[profiles.<name>.commands]`, and `[scripts.<name>.commands]`. Optional in a profile you declare.

```toml
[commands]
run = ['git']
```

## maximum {#maximum}

How many programs may run at once in this process. Starting one more is a `StartError` at once, without waiting.

- **Value:** A whole number, at least 1: `256`.
- **Default:** `4`
- **Where:** `[profiles.<name>.commands]`. Optional in a profile you declare.

```toml
[profiles.production.commands]
maximum = 4
```
