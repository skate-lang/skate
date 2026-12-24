# The request lifecycle: workers, limits and failures

A request arrives and waits for a worker. The app's `onRequest` handles it, and the server sends the answer. Then the server closes everything that the request's code opened ([*How Skate code runs*](../learn/how-skate-code-runs.md#cleanup)). A timer that fires, a WebSocket message, and a message on a channel have the same lifecycle and the same limits.

- **The context is a type the app declares.** Standard-library features take explicit arguments, never a particular context.
- **Configure a service handle first; it connects lazily.** `Type.configure(settings)` builds a handle without any I/O. It fails only on bad settings, and a database URL's scheme picks the driver. The handle makes its connection on first use. To connect now, call `handle.connect()`, for a route that wants every resource checked before it starts: `try parallel([() => context.db.connect(), () => context.mailer.connect()]);`. Sessions read nothing until you call `sessions.read` or `sessions.lock`.
- **A handle equals only itself**, wherever it's held. A second `configure` makes another handle, even with the same settings. Handles of two kinds are never equal, as values of one union (`Database | Redis`) or as a `Map`'s keys.
- **Workers run the requests.** They are a pool of OS threads, with a bounded queue (503 when the queue is full), and each request has a limit on its time and its memory. The limits aren't only for HTTP: the same ones apply to a request, a timer that fires, and a test (which starts with 30 seconds and 1GB of its own).
- **A query waits only as long as the request has left.** SQLite's wait for a locked database ends then, and Skate cancels a Postgres query on the server, so a slow query doesn't outlive the request that sent it. Skate sends the cancel from a thread of its own, so the request's answer doesn't wait for it. The cancel has 5 seconds to reach the server. If it doesn't, the log has a warning, which says that the query may still be running, and how to have Postgres stop such queries itself (a `statement_timeout` on the app's role).
- **A request starts with `[limits]`' `default`, and may change its own limits with [`setLimits`](../std/process.md#setLimits).** It may lower them freely, and raise them as far as the profile's `maximum`, counted from when the request started. A step can do the same for a group of routes ([*Middleware*](../std/http.md#middleware)).
- **Computing the top-level constants has a limit of its own**, as the program loads: 60 seconds, and `[limits] shared` or 512MB, whichever is more ([`shared`](skate-toml/limits.md#shared)).
- **The memory limit counts live Skate data**: the values that the request has made and still holds. It isn't the process's memory, so it doesn't count a database's own memory or the server's buffers.

  It also doesn't count the top-level constants that a request reads. Each worker thread makes a constant once, on the first request there to read it, and every later request shares it uncopied (an embedded file's bytes are made once for every thread). If a request copies a constant to change it, the copy counts.
- **`[limits] shared` limits what the top-level constants take across the workers.** The server checks it once per load, as `skate serve` starts and on each reload. The figure is each worker's copy of every constant, times the most workers that the profile allows, plus the `bytes` that they hold once. It counts every worker because, on a long-running server, each worker reads every constant sooner or later. Skate measures the values as the memory limit does.

  Over the limit, the server doesn't start, or a reload keeps the version already serving. The error (E0720) names the largest constants and the fixes: a higher `shared`, fewer workers, or making the value inside the function that needs it. Within the limit, the startup log gives the figure (`shared memory: 3.1MB per worker × 8 workers + 1.2MB of bytes kept once = 26MB of 256MB`). `skate check` doesn't report this, because it doesn't compute the constants.
- **Calls nest at most 10,000 deep.** This is a fixed limit, not a setting. If a function calls itself with no way out, it stops within a fraction of a second, and doesn't hold its worker until the time limit. The trace shows the call once and counts the repeats (`… the same call 9997 more times`). The time limit stops a loop that never ends. Skate checks it every thousand or so calls and backward jumps.
- **Values nest as deep as the code makes them**, even a linked list 100,000 nodes long. `==` can compare such a value, and Skate can free it, at any depth, so a deep value never overflows the worker's stack. Writing a value out stops at 128 levels instead. A value nested deeper is a panic when it's written as JSON ([`@skate.json`](../std/json.md#writing)). In a log line, on an error page, or in a failed test, the deeper part shows as `…`.
- **A value can hold one part many times.** If code runs `tree = { left: tree, right: tree }` 40 times, the result is 41 records with 2^40 paths through them.
  - `==`, a `Set`'s or `Map`'s key, a `Shared` value, a timer's context, and a WebSocket's state each meet such a part once, however many paths lead to it.
  - JSON writes the part once per path. The memory and time limits stop it as it writes, as they stop any text that grows past them.
  - A log line, an error page, or a failed test shows the first 64KB of a value, and `…` for the rest.
- **When a standard-library function does its work natively, it runs to its end once called.** One large image resize or `'smallest'` compression can therefore finish after the time limit has passed. Each such function has a limit on its input (`maxPixels`, `maxBytes`, `limits.body`), so it can't run forever, and the request stops as soon as it returns.
- **When a request goes wrong** (a panic, a failure passed to `panic`, or a limit), the log gets the full details under the request's reference, and the client gets a 500. In production, the 500 says only `Internal Server Error (ref 7f3a9c04e1b2)`. Under the development profile, it shows the details: JSON, or for a browser an HTML page with the message, the code around it, the stack, and the error return trace. If an HTML template blocks a URL, the log has a warning.
- **If a check refuses the program during a request** ([`refuse`](../std/diagnostics.md#refuse), or a route table finished inside a handler), that's a panic like any other, and a 500. Its log entry shows the diagnostics with the lines they point at. The last line gives the fix: keep the check in a top-level constant, so that it runs once as the program loads, and the server doesn't start until it passes. The development page and its JSON (`problem.diagnostics`, `problem.help`) say the same.
- **The same applies** when the code that runs is a WebSocket's, an event stream's, a timer's, or a channel's.

## Before `onRequest` {#before-on-request}

The server answers some requests itself, before the app's `onRequest` sees them, and logs each one with the reason ([*The log*](log.md)). None of these limits is a setting. Each is strict, and can be loosened later if a real app needs it.

### The request's head {#head-limits}

A request's head is its request line and its headers. If a request is past one of these limits, the server refuses it without reading its body:

| Limit | Past it |
| --- | --- |
| the whole head: 64KB | 431 Request Header Fields Too Large |
| headers: 100 | 431 |
| the target (the path and query string): 8KB | 414 URI Too Long |
| path segments (one per `/`): 128 | 414 |

The server counts only a query's bytes here, as part of the target, and not its parameters. The app decides how many parameters a form may have, with the `maxFields` that [`query.decode`](../std/http.md#Query.decode) and [`decodeForm`](../std/http.md#Request.decodeForm) both take. A form sent with `method="get"` and the same form posted therefore follow one rule.

The headers must arrive within 10 seconds after the connection opens, or after the last answer. If they don't, the server closes the connection without an answer.

### Malformed requests {#malformed-requests}

The server answers 400 Bad Request, before it reads the body, when:

- the request's path, or a name or value in its query, has a `%` not followed by two hexadecimal digits (`%zz`, a lone `%`), has `%00`, or decodes to bytes that aren't UTF-8 (`/a%FFb`). So `request.url.path` and `request.url.query` are always the text that was sent, never a guess at it;
- its path decodes to a control character (`%01` to `%1F`, `%7F`), or a name or value in its query decodes to a control character other than tab, line feed, and carriage return (`%09`, `%0A`, `%0D`, which a form's text may hold). Such a character is never printed, so it can only hide something in a log, a file name, or a header;
- a header's value isn't UTF-8;
- it has no `Host` header, more than one, or one that isn't a host name or address with an optional port from 1 to 65535 (`[::1]:8080` is read as the address `[::1]` and the port 8080);
- its target isn't a path: a full URL (`GET http://example.com/a`), a host and port, or `*` for any method but `OPTIONS`. `OPTIONS *` reaches the app with the path `*`.

If a request's `Host` isn't one that the profile lists in [`[http] hosts`](skate-toml/http.md#hosts), the server answers 421 Misdirected Request, before `onRequest` too.

### Blocked clients {#blocked-clients}

If a request's client is in a CIDR that [`[http] blockedCidrs`](skate-toml/http.md#blockedCidrs) lists, the server answers 403 Forbidden. It does this before it checks the host and before `onRequest`, and logs the client and the entry that holds it.

The client is the one that the program would see as `request.clientAddress`. Behind a [trusted proxy](skate-toml/http.md#trustedProxies), that's the client the proxy names, so a client can't name itself into or out of a block from anywhere else. If a request has no client address (it came over a Unix socket with no proxy), the server never blocks it. A reload applies a change to the list.

### Bodies {#bodies}

The server reads a request's body in full, into one buffer, before the request waits for a worker. The body's `Content-Length` says how large the buffer is. If there's no `Content-Length`, the buffer grows as the body arrives. The server refuses the body with:

- 413 Content Too Large, when it's over [`limits.body`](skate-toml/limits.md#body). If the `Content-Length` says so, the server refuses before it reads any of the body, so it never tells a client that asked (`Expect: 100-continue`) to send it;
- 503 Service Unavailable, with `Retry-After`, when it doesn't fit in what's left of [`limits.bodies`](skate-toml/limits.md#bodies), the space that every body arriving or waiting takes at once;
- 408 Request Timeout, when it has been arriving for 30 seconds and arrives slower, on average, than [`limits.minimumUploadPerSecond`](skate-toml/limits.md#minimumUploadPerSecond).

Each of these closes the connection, because the server doesn't read what's left of the body. Within those limits, a body takes as long as it needs. The time it takes to arrive doesn't count under `limits.time`, which is for running the request. Once the request runs, its body counts under its `limits.memory`, as a value that it made.

### Connections {#connections}

At most [`server.connections.maximum`](skate-toml/server.md#connections.maximum) connections are open at once. At the maximum, the server accepts no more until one closes. A WebSocket or an event stream that the server holds doesn't count there, because it has its own maximum. An event stream's connection closes when its stream ends.

If a client hasn't read what the server is sending for [`server.connections.stall`](skate-toml/server.md#connections.stall), the server closes the connection. TCP keepalive finds a client that vanished without closing its connection.
