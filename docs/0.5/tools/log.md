# The log

- **What the log holds.** The log has the server's own lines, an entry for every request when `log.requests` is on, and the app's own entries. All of them have the format below, one entry per line, and all go to standard error. Each profile's `log.minimum_level` drops the entries below it: development keeps `'debug'` and up, and production keeps `'info'` and up.
- **To write an entry, call `log(level, message)`**, the one function that `import @skate.log [log, Log];` gives. `Level` is `'debug' | 'info' | 'warning' | 'error'`, and the message is a `string`: `` log('debug', `read {entries.length} entries`) ``. Its type `Log` is an ordinary function type. By convention, pass it down in the app's context like the database (`type Context = { db: Database, log: Log }`, then `context.log(…)`), though a file may also import it.
- **The format:**

  ```
  2026-11-09T14:02:59.004Z info    -            listening on http://127.0.0.1:8080 (4 workers, production; version 1, code 0b44e1d97a2c)
  2026-11-09T14:03:00.123Z debug   7f3a9c04e1b2 read 3 entries (src/index.sk8:98)
  2026-11-09T14:03:00.124Z info    7f3a9c04e1b2 GET /entries 200 3ms
  2026-11-09T14:03:05.310Z error   0b44e1d97a2c POST /sign 500 41ms: `Json.decode` failed: …
  2026-11-09T14:03:05.310Z error   0b44e1d97a2c   at respond (src/index.sk8:40:5)
  ```

  The columns are fixed, so the message always starts at column 47 (`cut -c47-`):
  - **The time** is RFC 3339, always UTC (`Z`), to the millisecond.
  - **The level** is padded to seven characters.
  - **The reference** is the request's, or `-` outside a request. The server makes it when the request starts, and every entry of the request carries it, so `grep 7f3a9c04e1b2` finds all of them.
  - **The message** of an app's entry ends with where the entry was written.

  The server writes one entry as each request finishes, with its method, path, status, and duration, but not its query string. If the profile's `log.requests` is on, the entry is at `info`. It's on by default in development, and off in production, where a proxy usually keeps the access log. For a status of 500 or above, the server always writes the entry, at `error`.

  Every line of a trace carries the full prefix, so `grep` and `cut` never lose one. (journald files every line at `info`, so `journalctl -p` can't filter by Skate's levels. Filter with `grep`, or with `skate logs` **(later)**.)

  **A message is escaped**, so one entry is always one line, and a logged value can't forge an entry or hide one:
  - A newline, a carriage return, and a tab are written `\n`, `\r`, and `\t`.
  - These are written `\u{…}`: other control characters (including the ESC that starts a terminal colour code), the bidirectional overrides and marks that can reorder how a line displays, and the line and paragraph separators U+2028 and U+2029, where some viewers break a line.
  - A backslash is doubled, so a `\n` that the app wrote can't be mistaken for an escaped newline.

  Everything else, including text in any script, is written as it is. The rules follow Apache httpd's.

  **A message is cut at 8KB** (8,192 bytes as written, escapes included), and so is each line of a trace. The line then ends `…(cut: 1048576 bytes)`, which gives the whole message's length. A value logged by mistake (a body, a file) therefore can't fill the disk.

  **The server always logs what it answers itself**, whatever `log.requests` says, because the app never sees those requests. Each entry names the setting or the rule behind it: `POST /upload 413 12ms: the body is over limits.body (8MB)`, `GET /a%FFb 400 0ms: its path decodes to bytes that aren't UTF-8` ([*Before `onRequest`*](request-lifecycle.md#before-on-request)).

  These get a `warning`:
  - a body over `limits.body` (413), one that arrives slower than `limits.minimumUploadPerSecond` (408), or one that can't be read (400);
  - a malformed request (400);
  - a request past a limit of its head (414);
  - a request for a host that `[http] hosts` doesn't list (421);
  - a request that the server couldn't read at all: a malformed request line or headers (400), or a head over 64KB or with more than 100 headers (431), each named;
  - headers that didn't arrive within 10 seconds (the server closes the connection);
  - a connection that the server closed because its client hadn't read what it was sent for `server.connections.stall`.

  These get an `error`, all answered with 503:
  - a full queue;
  - a request that waited longer than `server.queue.wait`;
  - a body that doesn't fit in `limits.bodies`.

  The server doesn't log a client that closes its connection.

  **A WebSocket has one reference**, its handshake's. Every entry that its handler's functions write carries it, so `grep` on it finds all of the connection's entries, as for a request.

  When `log.requests` is on, the server writes two lines of its own for a WebSocket:
  - the handshake, as for any request: `GET /chat/lobby 101 2ms`;
  - the end, with the code it closed with, how long it was open, and how many messages went each way: `GET /chat/lobby closed 1000 after 12m31s: 48 received, 310 sent`.

  The server never logs the messages' text, and writes no line per message. If you need that, log at `debug` from the app.

  Sometimes the server closes a connection for a reason that the app can't see. It always logs that close as it happens, whatever `log.requests` says, and names the setting or the reason: `GET /chat/lobby closed 1009 after 4s: a message was over websockets.message (64KB)`. The entry is a `warning` (1002, 1003, 1007, 1009, 1013) or an `error` (1011, and 1013 for a full queue). The server also always logs a handshake that it refuses because `websockets.maximum` are open (503, `error`).

## Rotating the log {#rotating}

- **To have the server rotate its log, set `rotateLog` and `keepLogs` in the profile:** `[profiles.production.daemon] rotateLog = '1d'` and `keepLogs = 14`. A server started with `-d` then rotates `logFile` itself. Rotation is by time only, never by size.
- **`rotateLog` says how often.** It's a number of hours that divides a day, `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'`, or `'12h'`, or a whole number of days (`'1d'`, `'7d'`). Anything else is refused, with a list of those (E0723). If you write whole days in hours (`'48h'`), the fix changes them to days.

  **Boundaries are counted in UTC**, never from when the server started. Hours count from midnight, so `'6h'` rotates at 00:00, 06:00, 12:00, and 18:00 UTC every day. Days count from 1 January 1970, so `'1d'` rotates at midnight UTC, and `'7d'` rotates every seven days at midnight UTC, counted from that date (on Thursdays).
- **At a boundary, the server does this:**
  1. It renames the file for the period that the file holds, in UTC: `guestbook.log.2026-11-16`, or `guestbook.log.2026-11-16T09`, with the hour, for an interval in hours. If that name is taken, because a reload changed the interval, the server adds a number: `guestbook.log.2026-11-16T09.1`.
  2. It opens a new `logFile`, as SIGUSR1 does, and says so in the first line.
  3. On a thread of its own, it compresses the renamed file with gzip to `guestbook.log.2026-11-16.gz`, which its owner and group can read, as they could the log. It then removes the renamed file.
- **`keepLogs` is required with `rotateLog`.** Without it, `rotateLog` is refused, with the line to add (E0724). After each rotation, and as the server starts, the server deletes the compressed logs beyond the newest `keepLogs`. It counts and deletes only names that the rotation writes: the log's name, a dot, a date, optionally the hour, a number, and `.gz`. It leaves anything else in the folder alone. `keepLogs` without `rotateLog`, and `rotateLog` without a `logFile`, are refused too (E0724).
- **As the server starts, it finishes an earlier run's work.** If a stopped server left a renamed file uncompressed, the server compresses it. If an earlier run left a `logFile` with entries from an earlier period, the server first renames that file for its period, so each file holds only its own period.
- **A reload applies a changed `rotateLog` or `keepLogs` from the next boundary.** The file being written keeps the start of its period for its name. A changed `logFile` needs a restart.
- **The foreground doesn't rotate.** There, the server logs to standard error, for the supervisor to keep. If a profile has `rotateLog` and runs in the foreground, the server says as it starts that it isn't rotating. It doesn't refuse to start, because one profile may run either way.
- **Use the built-in rotation or logrotate, not both**: each would move the file that the other expects.
- **To rotate the log with logrotate instead**, leave `rotateLog` out. Have logrotate move the file and then send SIGUSR1, which makes the server open `logFile` again. `delaycompress` leaves the moved file alone until the next rotation, when the server no longer has it open:

  ```
  /var/log/guestbook/guestbook.log {
      daily
      rotate 14
      compress
      delaycompress
      missingok
      notifempty
      postrotate
          kill -USR1 "$(cat /run/guestbook/guestbook.pid)" 2>/dev/null || true
      endscript
  }
  ```
