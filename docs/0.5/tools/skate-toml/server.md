# [server]

How `skate serve` listens and runs requests.

Each profile has its own, `[profiles.<name>.server]`: `[profiles.production.server]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[server]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`address`](#address) · [`workers`](#workers) · [`queue`](#queue) · [`connections`](#connections) · [`shutdown_timeout`](#shutdown_timeout)

## address {#address}

Where to listen: a TCP address (`'127.0.0.1:8080'`, `'0.0.0.0:80'`, `'[::1]:8080'`), or a Unix socket (`'unix:/run/app.sock'`). Run behind a reverse proxy that handles TLS.

A socket's path needs no [`[files]`](files.md) entry: the setting is the declaration.

- **Value:** Text: a TCP address, `'127.0.0.1:8080'`, `'0.0.0.0:80'`, or `'[::1]:8080'`, or a Unix socket, `'unix:/run/app.sock'`.
- **Default:** `'127.0.0.1:8080'`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
address = '127.0.0.1:8080'
```

## workers {#workers}

How many requests run at once, each on its own worker thread. Write a number, or `{ minimum = 2, maximum = 16 }` to start with the minimum and add workers while requests are waiting. The default is the number of CPU cores. Raise it when requests spend most of their time waiting on a database or another site.

**A worker runs one request at a time, and waits with it**: while the request waits on a database, Redis, or another site, its worker does nothing else. The default suits requests that spend their time computing.

When requests spend most of their time waiting, as they do with the database on another machine, set about **the cores × (a request's whole time ÷ its time computing)**. For example, on 24 cores, a request of 1ms of Skate and three queries of 1ms each takes 4ms, and computes for 1ms of it. It needs about 24 × 4 ÷ 1 = 96 workers. At the default of 24, all 24 are busy while only a quarter of the cores are. [*Choose how many workers to run*](../../guides/choose-the-workers.md) says how to measure the two times, and how many database connections the workers need.

**What a worker costs:**

- **When it's idle**, a worker costs its thread and its constants. The thread has a stack of 16MB of address space, of which only what it uses takes memory. The worker also has its own copy of each top-level constant it has read, made on the first request there to read it. It holds no request's values between requests.

  [`limits.shared`](limits.md#shared) counts those copies for every worker the server may have (`maximum`, for a range), and counts `bytes` (such as an embedded file's) once for them all. More workers can therefore take a server over that limit. It then refuses to start (E0720), and names the fixes.
- **When it runs a request**, a worker costs up to [`limits.memory`](limits.md#memory) more, for the request's Skate values. So the workers × `limits.memory` is the most that the requests can hold at once: 96 × 128MB is 12GB, though most requests use far less.
- **Open files**: 4 for each worker the server may have, for a SQLite file and the files beside it, or for a connection to a database server. The server counts them when it checks, as it starts, how many files it may open (E0735, beside [`connections.maximum`](#connections.maximum)).

Workers above `minimum` stop after 10 seconds with nothing to do.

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

How long a request may wait for a worker. The server answers a request that waited longer with 503, without running it. A timer that falls due and a channel's delivery to a subscriber wait in the same queue for as long as it takes. Neither is refused, because each has to run.

- **Value:** Text: a length of time with its unit, more than zero, in either form that a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'`, or `'PT1H'`.
- **Default:** `'10s'`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
queue.wait = '10s'
```

## connections {#connections}

The connections clients hold open.

A WebSocket or an event stream doesn't count here once the server holds it. Those have their own maximums, [`websockets.maximum`](websockets.md#maximum) and [`eventStreams.maximum`](event-streams.md#maximum). An event stream's connection closes when its stream ends.

`stall` is the only limit on how long the server waits to write. If a client stops reading a response, an event stream, or a WebSocket's messages for that long, the server closes its connection. TCP keepalive is on for every connection, so the server finds one whose client vanished without closing it.

- **Value:** A table of the settings below.
- **Default:** `{ maximum = 1024, stall = '30s' }`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
connections = { maximum = 1024, stall = '30s' }
```

### connections.maximum {#connections.maximum}

How many connections may be open at once. This counts idle connections, and those with a request waiting or running. At the maximum, the server accepts no more until one closes, and the system holds the rest unanswered. Each connection is an open file, so the server checks as it starts that the process may open enough (`ulimit -n`).

- **Value:** A whole number, at least 1: `256`.
- **Default:** `1024`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
connections.maximum = 1024
```

### connections.stall {#connections.stall}

How long the server waits for a client to read what it's sending. If the client reads nothing for this long, the server closes the connection.

- **Value:** Text: a length of time with its unit, more than zero, in either form that a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'`, or `'PT1H'`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
connections.stall = '30s'
```

## shutdown_timeout {#shutdown_timeout}

On shutdown, how long the server lets running and waiting requests finish before it stops anyway.

- **Value:** Text: a length of time with its unit, more than zero, in either form that a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'`, or `'PT1H'`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).

```toml
[profiles.production.server]
shutdown_timeout = '30s'
```
