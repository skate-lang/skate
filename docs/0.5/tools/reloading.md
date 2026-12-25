# Reloading and stopping

- **SIGTERM (or Ctrl-C) stops the server.** The server stops accepting connections, and lets running and waiting requests finish. It sends 1001 (going away) to each WebSocket it holds, and runs its `onClose`. All of this must end within `shutdownTimeout`, and then the server exits. It drops any connection that is still open, and the log counts them (`closing 12 connections still open after shutdownTimeout`).
- **SIGUSR1 makes the server open `logFile` again**, as in nginx and Gunicorn. Log rotation can therefore move the file away and then send the signal.
- **SIGHUP reloads** (below), in the foreground too. There, a supervisor sends it to reload (systemd's `ExecReload`), not to say that a terminal has gone.
- **The server accepts connections only once it handles signals.** Until then, while it compiles and computes the top-level constants, it refuses connections. So if a program waits until the server's port accepts a connection, it can then signal the server safely.
- **SIGHUP, or `skate serve reload`, reloads everything.** The server reads `skate.toml` again, compiles every file that the entrypoint reaches, computes the top-level constants, and runs the new version's `onStart`. For a `.sk8r`, it reads the file from the disk again, and compiles the source in it, under the `skate.toml` built into it. It does this on a thread of its own, and serves requests meanwhile.
- **Each request runs on one version from start to end.** A version is the program as one start or reload loaded it: its code, its constants, and what its profile lets it open and connect to. Requests that are running finish on the old version. New requests run on the new version once it has loaded.
- **The server releases the old version when its last request has ended.** It then closes the connections that the old version's handles kept pooled (SQLite, Postgres, Redis), and drops its top-level constants. Each worker, idle or not, drops its copies of the old constants then too. The new version opens connections of its own. The old version's timers keep running while the version is kept, and stop with it (see [*Timers and shared values*](../std/process.md#timers-and-shared-values)).
- **If a reload fails, the old version keeps serving**, and the log gives the full reason:
  - an error in the code or in `skate.toml`;
  - a top-level constant that fails, such as a `try` on a profile parameter that the new code wants and the profile doesn't give, or a route table whose `finish()` finds two routes that conflict (E0692);
  - constants over `[limits] shared` (E0720);
  - an `onStart` that fails.

  If a check refuses the program ([`refuse`](../std/diagnostics.md#refuse), or the router's E0692), the log shows it with the lines it's about, both in a top-level constant and in `onStart`.
- **What the new `skate.toml` changes applies with the reload**: the profile's `parameters`, `limits.memory` and `limits.shared`, `log.minimumLevel` and `log.requests`, `[daemon]`'s `rotateLog` and `keepLogs` (from the next boundary), `[files]`, `[network] destinations`, `[http]`'s `hosts`, `trustedOrigins`, `trustedProxies`, `forwardedHeader`, `scheme`, and `blockedCidrs`, and `[html] resourceOrigins`.
- **The server reads a few settings only as it starts:**
  - `server.address`, `server.workers`, `server.queue`, `server.connections`, and `server.shutdownTimeout`;
  - `limits.time`, `limits.body`, `limits.bodies`, and `limits.minimumUploadPerSecond`, which the I/O threads apply before a request reaches a worker;
  - `timers.maximum`, `[websockets]`'s five, `[eventStreams]`'s three, and `[subscriptions]`'s three;
  - `commands.run` and `commands.maximum`;
  - `workingDirectory`, and `[daemon]`'s `pidFile` and `logFile`.

  If a new `skate.toml` changes one of these, the server refuses the reload, names each setting with its old and new values, and keeps serving the old version. Restart the server to change those settings, or change them back to reload the rest.
- **A WebSocket belongs to the version that accepted it.** That version's code, constants, and permissions handle its events, and a reload doesn't move it. After a reload succeeds, new handshakes go to the new version at once, and **the server closes the old version's connections with 1012** (service restart, which a client takes as "reconnect").

  **The server spreads these closes evenly over 10 seconds**, or over `shutdownTimeout` if that's shorter. For 10,000 connections, that's one every millisecond. Every client reconnects at once, and 10,000 handshakes in one instant would overflow the queue and get 503s.

  The server closes each connection once the event it's running has ended, so what that event sends still arrives. The connection's `onClose` runs on the old version. The server releases the old version only when its last connection has closed and its last request has ended. A reload that fails closes nothing.
- **The log says each step**, at `info` unless it's an error:

  ```
  reloading (SIGHUP): reading /srv/guestbook/skate.toml and compiling the project
  shared memory: 3.1MB per worker × 8 workers + 0B of bytes kept once = 25MB of 256MB
  reloaded: version 2 (code 4e1f09a2c7b3) serves new requests, and requests already running finish on version 1; closing 3,412 connections of version 1 over 10s (code 1012); changed: the code, parameters
  version 1 has finished its last request: its top-level constants and connections are released
  ```

  The `closing` part appears only when the old version holds WebSockets. The last line comes after the `onClose` of the last one.

  If the reload fails, the log says one of these instead:
  - `reload failed, so version 1 keeps serving: the project has errors`, with the errors on the lines after it;
  - `reload refused, so version 1 keeps serving: … changes a setting the server reads only as it starts, …`, with each setting (`server.address: 127.0.0.1:8080 → 127.0.0.1:9090`).

  The startup line names the first version's code too (`listening on http://127.0.0.1:8080 (8 workers, production; version 1, code 0b44e1d97a2c)`). The code is a short hash of the compiled program, so a reload shows whether the code changed.
- **If a SIGHUP arrives while a reload is loading, the server starts one more reload when that one has finished.** It never runs two at once, however many signals arrive. The files may have changed again since the first reload began, and the server ends with the files as they were at the last signal.
- **Under the development profile, the server also reloads itself** whenever a file changes ([*Development mode*](serve.md#development)).
- **`skate serve reload` checks first.** With the same `--profile` and project, it reads `skate.toml` and compiles the project exactly as the server would. It also compares the settings that are read only at start with the ones the server started with. The server records those beside its pid file (`<pidFile>.settings`), and removes the record when it stops.
  - If there's an error, or a setting that needs a restart, the command shows it in the terminal, sends nothing, and exits with 1.
  - If the project is clean, the command sends SIGHUP. It says so, and says that the log reports when the new version serves.
  - If there's no server to reload, the command exits with 3.

  Without running the project, the command can't check for a top-level constant that fails, or for constants over `[limits] shared`. Only the log reports those. Reporting the outcome back to the command, through a control socket, is **(later)**.
- **`skate serve stop`** sends SIGTERM and waits until the server has gone, for up to `shutdownTimeout` and ten seconds. It succeeds when no server was running.
- **`skate serve status`** says whether the server is running, its process id, since when (the time it wrote the pid file), and the profile and the address that `skate.toml` gives. It then says **what the server is doing**. With `--format json`, it writes the same as a `server` object beside the empty `diagnostics`. It exits with 0 when the server is running, with 3 when it isn't, as LSB init scripts do, and with 1 when it can't tell.

  The command can't ask the server anything. Instead, **the server writes its counts beside the pid file every 5 seconds**, as `<pidFile>.status`, and `status` prints the last ones. The server writes the file under another name and then renames it over the last one, so a reader never finds half a file. It removes the file when it stops:

  ```
  running        process 4127, since 2026-11-16T09:12:44Z
  profile        production
  address        127.0.0.1:8080
  pid file       /run/chat/chat.pid
  workers        8 (3 busy), 0 requests waiting
  connections    3412 open of 10000 (3398 WebSocket, 14 event streams)
  groups         212 (3398 members), 9 connections closed since start because their buffer was full
  timers         14 waiting
  subscriptions  2
  counted        3s ago, at 2026-11-16T09:13:04Z
  ```

  The counts are:
  - **`workers`**: the workers running and busy, and the requests that wait for one. The runs of connections, timers, and channels count as requests here.
  - **`connections`**: the WebSockets and event streams open, each counted, of `websockets.maximum` and `eventStreams.maximum` together.
  - **`groups`**: the groups with members, across every `ConnectionGroups`, and their members. A connection in two groups counts in each. This line also counts the connections that the server closed since it started because they fell more than their buffer (`websockets.buffer`, `eventStreams.buffer`) behind.
  - **`timers`** and **`subscriptions`**: the timers waiting, and the subscriptions.

  While the server is releasing a reload's old version, a line says what that version still holds (`version 1      being released, with 2 WebSockets, 1 event stream, 1 timer, and 0 subscriptions`).

  In the JSON, the counts are the `server` object's `counts` (`connections`, with `webSockets` and `eventStreams`, `groups`, `timers`, `subscriptions`, and the same `versions` one by one). `counts` is `null` when the server isn't running or hasn't counted yet. It's an addition to the document, which still has `schemaVersion` 1.

  **The pid file's lock still shows whether the server runs.** A server that was killed leaves its last counts behind, but `status` says that it isn't running and shows none of them. A control socket that answers live **(later)** would serve the same counts.
- **`skate serve reload`** checks the project and sends SIGHUP (above).
- **Each of these commands finds the server through the profile's `pidFile`.** Give it the same `--profile` and project as the `skate serve` that started the server (`skate serve stop --profile qa path/to/skate.toml`). If a profile has no `pidFile`, the command refuses, with the line to add.
- **The names `stop`, `status`, and `reload` are reserved.** To serve a project in a folder called `stop`, write `skate serve ./stop`. In a folder that holds a project called `stop`, a bare `skate serve stop` is refused as ambiguous. After any of these names, write the project as a path too (`skate serve stop ./guestbook`), as [`skate serve`](serve.md) takes it.
