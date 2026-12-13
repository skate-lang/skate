# [daemon]

Running in the background, with `skate serve -d`. Optional, in a profile you declare too: without `pidFile` and `logFile`, `-d` is refused. Relative paths start at the profile's `workingDirectory`.

Each profile has its own, `[profiles.<name>.daemon]`: `[profiles.production.daemon]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[daemon]` is refused (E0704), since it would belong to no profile in particular.

[`skate serve -d`](../serve.md) runs the server in the background with these files. A path written here needs no [`[files]`](files.md) entry: the setting is the declaration.

**On this page:** [`pidFile`](#pidFile) · [`logFile`](#logFile) · [`rotateLog`](#rotateLog) · [`keepLogs`](#keepLogs)

## pidFile {#pidFile}

The file holding the server's process id while it runs, written whenever this is set, in the foreground too. The server keeps it locked, so a second one with the same file refuses to start, and removes it when it stops. `skate serve stop` and `skate serve status` find the server through it.

- **Value:** Text: a file, absolute or relative to the profile's [`workingDirectory`](profiles.md#workingDirectory).
- **Where:** `[profiles.<name>.daemon]`. Optional in a profile you declare.

```toml
[profiles.production.daemon]
pidFile = '/run/app/app.pid'
```

## logFile {#logFile}

Where a server started with `-d` writes its log, and anything else on its standard output and error, adding to the end. Made readable by its owner and group only. SIGUSR1 makes the server open it again, after log rotation has moved it away. In the foreground the log stays on standard error.

- **Value:** Text: a file, absolute or relative to the profile's [`workingDirectory`](profiles.md#workingDirectory).
- **Where:** `[profiles.<name>.daemon]`. Optional in a profile you declare.

```toml
[profiles.production.daemon]
logFile = '/var/log/app/app.log'
```

## rotateLog {#rotateLog}

How often a server started with `-d` starts a new `logFile`: `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'` or `'12h'`, or a whole number of days (`'1d'`, `'7d'`). Boundaries are in UTC, counted from midnight: `'6h'` rotates at 00:00, 06:00, 12:00 and 18:00, `'1d'` at 00:00, and `'7d'` every seven days counted from 1 January 1970. The old file is renamed for the period it holds, `app.log.2026-11-16` (hourly, `app.log.2026-11-16T09`), then compressed to `app.log.2026-11-16.gz`. Needs `keepLogs`. Use this or logrotate, not both. Not set: the server never rotates its log.

- **Value:** Text: hours that divide a day, `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'` or `'12h'`, or a whole number of days, `'1d'` or `'7d'`.
- **Where:** `[profiles.<name>.daemon]`. Optional in a profile you declare.

```toml
[profiles.production.daemon]
logFile = '/var/log/app/app.log'
rotateLog = '1d'
keepLogs = 14
```

## keepLogs {#keepLogs}

How many compressed logs `rotateLog` keeps beside `logFile`: older ones are deleted after each rotation, and as the server starts. Required with `rotateLog`.

- **Value:** A whole number, at least 1: `256`.
- **Where:** `[profiles.<name>.daemon]`. Optional in a profile you declare.

```toml
[profiles.production.daemon]
logFile = '/var/log/app/app.log'
rotateLog = '1d'
keepLogs = 14
```
