# [server]

How `skate serve` listens and runs requests.

Each profile has its own, `[profiles.<name>.server]`: `[profiles.production.server]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[server]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`address`](#address) · [`workers`](#workers) · [`queue`](#queue) · [`shutdown_timeout`](#shutdown_timeout)

## address {#address}

Where to listen: a TCP address (`'127.0.0.1:8080'`, `'0.0.0.0:80'`, `'[::1]:8080'`), or a Unix socket (`'unix:/run/app.sock'`). Run behind a reverse proxy that handles TLS.

A socket's path needs no [`[files]`](files.md) entry: the setting is the declaration.

- **Value:** Text: a TCP address, `'127.0.0.1:8080'`, `'0.0.0.0:80'` or `'[::1]:8080'`, or a Unix socket, `'unix:/run/app.sock'`.
- **Default:** `'127.0.0.1:8080'`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
address = '127.0.0.1:8080'
```

## workers {#workers}

How many requests run at once, each on its own worker thread: a number, or `{ minimum = 2, maximum = 16 }` to start with the minimum and add workers while requests are waiting. The default is the number of CPU cores.

- **Value:** A whole number, at least 1, or a table, `{ minimum = 2, maximum = 16 }`.
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
workers = 4
```

## queue {#queue}

Requests waiting for a worker.

- **Value:** A table of the settings below.
- **Default:** `{ capacity = 256, wait = '10s' }`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
queue = { capacity = 256, wait = '10s' }
```

### queue.capacity {#queue.capacity}

How many requests may wait for a worker. When the queue is full, a new request is answered at once with 503 Service Unavailable.

- **Value:** A whole number, at least 1: `256`.
- **Default:** `256`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
queue.capacity = 256
```

### queue.wait {#queue.wait}

How long a request may wait for a worker. One that waited longer is answered with 503 without running.

- **Value:** Text: a length of time with its unit, more than zero, in the two forms a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'` or `'PT1H'`.
- **Default:** `'10s'`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
queue.wait = '10s'
```

## shutdown_timeout {#shutdown_timeout}

On shutdown, how long to let running and waiting requests finish before stopping anyway.

- **Value:** Text: a length of time with its unit, more than zero, in the two forms a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'` or `'PT1H'`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
shutdown_timeout = '30s'
```
