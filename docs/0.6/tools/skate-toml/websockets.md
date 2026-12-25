# [websockets]

WebSocket connections. The server holds them open on its own threads between messages, with no worker waiting on them. Read once, as the server starts. At most they take `maximum` × (about 6KB + `state` + `buffer`). With these defaults, that's 278MB if every client were stalled at both limits, and about 6MB when they're idle.

Each profile has its own, `[profiles.<name>.websockets]`: `[profiles.production.websockets]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[websockets]` is refused (E0704), since it would belong to no profile in particular.

**The server speaks the protocol itself.** It answers pings. It closes with 1002 for a frame that the protocol forbids, and with 1007 for text that isn't UTF-8. It offers no compression (`permessage-deflate`). On shutdown, it sends every connection 1001, and waits for the clients' replies within `shutdownTimeout`.

**Each connection is an open file.** As the server starts, it checks that the process may open enough files for `maximum`, the connections that `server.connections.maximum` allows, the event streams, and the workers' own files. It raises its own limit as far as the system allows, and logs this. If that's still too few, the server refuses to start (E0735). The error names both numbers and the `ulimit -n` or systemd `LimitNOFILE=` line that fixes it. The startup log gives the most memory that the connections could take: `websockets: up to 1024, at most 278MB (6MB when idle)`.

To accept a connection and handle its messages, read [*WebSockets*](../../std/http/websocket.md#websockets).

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

The largest message a client may send, its fragments joined. As soon as a fragment takes the message past this size, the server closes the connection with 1009 (message too big), so it never holds the whole message.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'64KB'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
message = '64KB'
```

## state {#state}

The largest state a connection's handler may keep between messages. Over it, the server closes the connection with 1011 (internal error).

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'16KB'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
state = '16KB'
```

## buffer {#buffer}

How much may wait to be sent to one client that reads slowly. Past it, the server closes the connection with 1013 (try again later), and doesn't drop messages. A client that reconnects reads the current state, but one that missed some messages without knowing would be wrong.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256KB'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
buffer = '256KB'
```

## ping {#ping}

How long a connection may be silent before the server pings it. If nothing comes from the client for as long again, the server takes the client to be gone and closes the connection.

- **Value:** Text: a duration with its unit, more than zero, in either form that a `Duration` is read in ([*A duration as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'`, or `'PT1H'`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.websockets]`. A profile you declare must set it (E0705).

```toml
[profiles.production.websockets]
ping = '30s'
```
