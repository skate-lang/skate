# Profiles and profile parameters

- **`[profiles.<name>.websockets]` limits the WebSocket connections that the server holds.** The server keeps the connections on its own threads between messages, and no worker waits on them. The settings, with their defaults, are:
  - `maximum = 1024`: how many connections may be open at once. One more handshake is answered 503.
  - `message = '64KB'`: the largest message a client may send, its fragments joined. The server checks the size as each fragment arrives, so it never holds an oversize message whole. Over the limit, it closes the connection with 1009.
  - `state = '16KB'`: the largest state a handler may keep between messages. Over the limit, the server closes the connection with 1011.
  - `buffer = '256KB'`: how much may wait to be sent to one client that reads slowly. Past it, the server closes the connection with 1013, and doesn't drop messages.
  - `ping = '30s'`: how long a connection may be silent before the server pings it. If it stays silent for as long again, the server closes it.

  The server reads all five only as it starts, like `server.address`. A declared profile sets them as it sets the rest.

  **The server speaks the protocol itself.** It answers pings. It closes with 1002 for a frame that the protocol forbids, and with 1007 for text that isn't UTF-8. It offers no compression (`permessage-deflate`). On shutdown, it sends every connection 1001, and waits for the clients' replies within `shutdown_timeout`.

  **Each connection is an open file.** As the server starts, it checks that the process may open enough files for `maximum`, the connections that `server.connections.maximum` allows, the event streams, and the workers' own files. It raises its own limit as far as the system allows, and logs this. If that's still too few, the server refuses to start (E0735). The error names both numbers and the `ulimit -n` or systemd `LimitNOFILE=` line that fixes it.

  The startup log gives the most memory that the connections could take, `websockets: up to 1024, at most 278MB (6MB when idle)`. That's `maximum` × (about 6KB + `state` + `buffer`). To accept a connection and handle its messages, read [*WebSockets*](../std/http/websocket.md#websockets).
- **A profile's `parameters` table is the app's own** ([`ProfileParameters`](../std/process.md#ProfileParameters)). `skate serve` gives the program the parameters of the profile that it runs under. **`skate test` runs under `development`** unless `--profile <name>` names another, so tests never use production's parameters because someone left the flag out.
