# [eventStreams]

Event streams (server-sent events, which a browser's `EventSource` reads). The server holds them open on its own threads, with no worker waiting on them, as it holds WebSockets. `websockets.state` limits a stream's state. Read once, as the server starts. At most they take `maximum` × (about 6KB + `websockets.state` + `buffer`).

Each profile has its own, `[profiles.<name>.eventStreams]`: `[profiles.production.eventStreams]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[eventStreams]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`maximum`](#maximum) · [`buffer`](#buffer) · [`ping`](#ping)

## maximum {#maximum}

How many may be open at once. One more is answered with 503 Service Unavailable. Each is an open file. As the server starts, it counts them with `websockets.maximum` when it checks that the process may open enough (`ulimit -n`).

- **Value:** A whole number, at least 1: `256`.
- **Default:** `1024`
- **Where:** `[profiles.<name>.eventStreams]`. A profile you declare must set it (E0705).

```toml
[profiles.production.eventStreams]
maximum = 1024
```

## buffer {#buffer}

How much may wait to be sent to one client that reads slowly. Past it, the server ends the stream, and doesn't drop messages. The browser reconnects by itself and reads the current state.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256KB'`
- **Where:** `[profiles.<name>.eventStreams]`. A profile you declare must set it (E0705).

```toml
[profiles.production.eventStreams]
buffer = '256KB'
```

## ping {#ping}

How long a stream may go with nothing sent before the server sends a comment line, which the browser ignores. This stops a proxy from closing the stream as idle, and finds a client that has gone.

- **Value:** Text: a length of time with its unit, more than zero, in either form that a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'`, or `'PT1H'`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.eventStreams]`. A profile you declare must set it (E0705).

```toml
[profiles.production.eventStreams]
ping = '30s'
```
