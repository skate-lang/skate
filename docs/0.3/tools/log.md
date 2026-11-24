# The log

- **The log.** The server writes its own lines in the format below, at the profile's `log.minimum_level`, with an entry for every request when `log.requests` is on, and the app's own entries beside them. `import @skate.log [log, Log];` gives one function, `log(level, message)`, with `Level` being `'debug' | 'info' | 'warning' | 'error'` and the message a `string`: `` log('debug', `read {entries.length} entries`) ``. Its type `Log` is an ordinary function type, so by convention it's passed down in the app's context like the database (`type Context = { db: Database, log: Log }`, then `context.log(…)`), though nothing stops a file importing it. Each profile's `log.minimum_level` drops the entries below it (`'debug'` and up in development, `'info'` and up in production), and entries go to standard error, the app's and the server's alike, one entry per line:

  ```
  2026-11-09T14:02:59.004Z info    -            listening on 127.0.0.1:8080 (4 workers, production)
  2026-11-09T14:03:00.123Z debug   7f3a9c04e1b2 read 3 entries (src/index.sk8:98)
  2026-11-09T14:03:00.124Z info    7f3a9c04e1b2 GET /entries 200 3ms
  2026-11-09T14:03:05.310Z error   0b44e1d97a2c POST /sign 500 41ms: `json.decode` failed: …
  2026-11-09T14:03:05.310Z error   0b44e1d97a2c   at src/index.sk8:40 in respond
  ```

  The columns are fixed, so the message always starts at column 47 (`cut -c47-`). The time is RFC 3339, always UTC (`Z`) to the millisecond. The level is padded to seven characters. The reference is the request's (`-` outside one), made when the request starts, so every entry of a request carries it and `grep 7f3a9c04e1b2` gives its whole story. An app's entry ends with where it was written. The server writes one entry as each request finishes, with its method, path, status and duration (no query string): at `info` if the profile's `log.requests` is on (by default in development, off in production, where a proxy usually keeps the access log), and always, at `error`, for a status of 500 or above. Every line of a trace carries the full prefix, so `grep` and `cut` never lose one. (journald files every line at `info`, so `journalctl -p` can't filter by Skate's levels; filter with `grep` or `skate logs` **(later)**.)

  **A message is escaped**, so one entry is always one line and a logged value can't forge an entry or hide one: a newline, carriage return and tab are written `\n`, `\r` and `\t`; other control characters (including the ESC that starts a terminal colour code) and the bidirectional overrides that can reorder how a line displays are written `\u{…}`; and a backslash is doubled, so a `\n` the app wrote can't be mistaken for an escaped newline. Everything else, including text in any script, is written as it is. The rules follow Apache httpd's.

  **What the server answers itself is always logged**, whatever `log.requests` says, because the app never sees those requests: a body over `limits.body` (413), one slower than `limits.time` to arrive (408) or one that can't be read (400) is a `warning`, and a full queue or a request that waited longer than `server.queue.wait` (503) is an `error`, each naming the setting behind it: `POST /upload 413 12ms: the body is over limits.body (8MB)`. A request the server couldn't read at all (a malformed request line or headers, answered 400, 414 or 431) and headers that didn't arrive within 10 seconds (the connection is closed) get a `warning` too. A client closing its connection isn't logged.

  **A WebSocket has one reference**, its handshake's, written on every entry its handler's functions write, so `grep` on it gives the connection's whole story, as a request's does. With `log.requests` on, the server writes two lines of its own for it: the handshake, as any request's, `GET /chat/lobby 101 2ms`, and its end, with the code it closed with, how long it was open and how many messages went each way (never their text, and no line per message: `debug` from the app is the tool for that): `GET /chat/lobby closed 1000 after 12m31s: 48 received, 310 sent`. A close the server chose for a reason the app can't see is always logged, whatever `log.requests` says, as it's made, naming the setting or the reason: `GET /chat/lobby closed 1009 after 4s: a message was over websockets.message (64KB)`, at `warning` (1002, 1003, 1007, 1009, 1013) or `error` (1011, and 1013 for a full queue); so is a handshake refused because `websockets.maximum` are open (503, `error`).

## Rotating the log {#rotating}

- **Rotating the log.** A server started with `-d` rotates `logFile` itself when the profile says how often: `[profiles.production.daemon] rotateLog = '1d'` and `keepLogs = 14`. `rotateLog` is a number of hours that divides a day, `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'` or `'12h'`, or a whole number of days (`'1d'`, `'7d'`); anything else is refused, listing those (E0723), and whole days written in hours (`'48h'`) are moved to days by the fix. **Boundaries are counted in UTC**, never from when the server started: hours from midnight, so `'6h'` rotates at 00:00, 06:00, 12:00 and 18:00 UTC every day, and days from 1 January 1970, so `'1d'` rotates at midnight UTC and `'7d'` every seven days at midnight UTC, counted from that date (on Thursdays). At a boundary the server renames the file for the period it holds, `guestbook.log.2026-11-16`, with the hour for an interval in hours, `guestbook.log.2026-11-16T09`, both in UTC; opens a new `logFile`, as SIGUSR1 does, and says so as its first line; then compresses the renamed file to `guestbook.log.2026-11-16.gz` with gzip on a thread of its own, readable by its owner and group as the log was, and removes it. **`keepLogs` is required with `rotateLog`**, and refused without it, with the line to add (E0724): after each rotation the compressed logs beyond the newest `keepLogs` are deleted. Only names the rotation writes (the log's name, a dot, a date, optionally the hour, a number and `.gz`) are counted or deleted; anything else in the folder is left alone. `keepLogs` without `rotateLog`, and `rotateLog` without a `logFile`, are refused too (E0724). As the server starts, a renamed file a stopped server left uncompressed is compressed, and a `logFile` an earlier run left with entries from an earlier period is renamed for that period first, so each file holds its own. Should a rename find its name taken (a reload changed the interval), a number is added, `guestbook.log.2026-11-16T09.1`. A reload applies a changed `rotateLog` or `keepLogs` from the next boundary (the file being written keeps the start of its period for its name); `logFile` needs a restart. **The foreground doesn't rotate**: it logs to standard error, for the supervisor to keep, and a profile with `rotateLog` run in the foreground says as it starts that it isn't rotating, rather than being refused, since one profile may run either way. Rotation is by time only, never by size. **Use the built-in rotation or logrotate, not both**: each would move the file the other expects.
- **Rotating the log with logrotate** instead: leave `rotateLog` out, and have logrotate move the file, then send SIGUSR1, which still opens `logFile` again. With logrotate (`delaycompress` leaves the moved file alone until the next rotation, by which time the server has let it go):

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
