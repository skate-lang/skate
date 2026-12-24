# [websockets]

WebSocket connections, which the server holds open on its own threads between messages, with no worker waiting on them. Read once, as the server starts. At most they take `maximum` × (about 6KB + `state` + `buffer`): 278MB with these defaults, if every client were stalled at both limits, and about 6MB when they're idle.

Each profile has its own, `[profiles.<name>.websockets]`: `[profiles.production.websockets]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[websockets]` is refused (E0704), since it would belong to no profile in particular.

How the server speaks the protocol, and the check of open files it makes as it starts, are on [*Profiles and parameters*](../profiles.md). Accepting a connection and handling its messages is [*WebSockets*](../../std/http/websocket.md#websockets).

**On this page:** [`maximum`](#maximum) · [`message`](#message) · [`state`](#state) · [`buffer`](#buffer) · [`ping`](#ping)

## maximum {#maximum}

How many may be open at once. One more handshake is answered with 503 Service Unavailable. Each connection is an open file, so the server checks as it starts that the process may open enough (`ulimit -n`).

- **Value:** A whole number, at least 1: `256`.
- **Default:** `1024`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
maximum = 1024
```

## message {#message}

The largest message a client may send, its fragments joined. The connection is closed with 1009 (message too big) as soon as the fragment that passes it arrives, so it's never held whole.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'64KB'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
message = '64KB'
```

## state {#state}

The largest state a connection's handler may keep between messages, once handlers are written in Skate. Over it, the connection is closed with 1011 (internal error).

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'16KB'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
state = '16KB'
```

## buffer {#buffer}

How much may wait to be sent to one client that's reading slowly. Past it, the connection is closed with 1013 (try again later), rather than messages dropped: a client that reconnects reads the current state, and one that silently missed some would be wrong.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256KB'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
buffer = '256KB'
```

## ping {#ping}

How long a connection may be silent before the server pings it. With nothing from the client for as long again, it's taken to be gone and the connection is closed.

- **Value:** Text: a length of time with its unit, more than zero, in the two forms a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'` or `'PT1H'`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
ping = '30s'
```
