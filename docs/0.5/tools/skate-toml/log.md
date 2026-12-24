# [log]

The log: one entry per line on standard error.

Each profile has its own, `[profiles.<name>.log]`: `[profiles.production.log]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[log]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`minimum_level`](#minimum_level) · [`requests`](#requests)

## minimum_level {#minimum_level}

The lowest level of entry that the log keeps: `'debug'`, `'info'`, `'warning'`, or `'error'`. The development profile keeps everything.

- **Value:** Text: `'debug'`, `'info'`, `'warning'`, or `'error'`.
- **Default:** `'info'` in `production`, `'debug'` in `development`
- **Where:** `[profiles.<name>.log]`. A profile you declare must set it (E0705).

```toml
[profiles.production.log]
minimum_level = 'info'
```

## requests {#requests}

Whether every request gets an entry when it's answered (`GET /entries 200 3ms`), and every WebSocket gets one as it opens and one as it ends. A request answered with 500 or above always gets one. Off in production, where a reverse proxy usually keeps the access log.

- **Value:** `true` or `false`.
- **Default:** `false` in `production`, `true` in `development`
- **Where:** `[profiles.<name>.log]`. A profile you declare must set it (E0705).

```toml
[profiles.production.log]
requests = false
```
