# The request lifecycle: workers, limits and failures

A request arrives, waits for a worker, is handled by the app's `onRequest`, and is answered; then everything its code opened is closed ([*How Skate code runs*](../learn/how-skate-code-runs.md#cleanup)). A timer firing, a WebSocket message and a message on a channel have the same lifecycle, and the same limits.

- **The context is a type the app declares.** Standard-library features take explicit arguments, never a particular context.
- **Service handles are configured, then connect lazily.** `Type.configure(settings)` builds a handle without any I/O (it fails only on bad settings; a database URL's scheme picks the driver), and the connection is made on first use. `handle.connect()` connects now, for a route that wants every resource checked before it starts: `try parallel([() => context.db.connect(), () => context.mailer.connect()]);`. Sessions read nothing until `sessions.read` or `sessions.lock` is called. **A handle equals only itself**, wherever it's held: a second `configure` makes another handle, even with the same settings, and handles of two kinds are never equal, as values of one union (`Database | Redis`) or as a `Map`'s keys.
- **Workers:** a pool of OS threads, a bounded queue (503 when full), and per-request limits on time and memory. A query waits only as long as the request has left: SQLite's wait for a locked database ends then, and a Postgres query is cancelled on the server, so a slow query doesn't outlive the request that sent it. The cancel is sent from a thread of its own, so the request's answer doesn't wait for it, and it has 5 seconds to reach the server; one that doesn't is a warning in the log, saying the query may still be running and how to have Postgres stop such queries itself (a `statement_timeout` on the app's role). The limits aren't HTTP's: the same ones bound a request, a timer firing and a test (which starts with 30 seconds and 1GB of its own). **A request starts with `[limits]`' `default` and may change its own with [`setLimits`](../std/process.md#setLimits)**, lowering it freely and raising it as far as the profile's `maximum`, counted from when it started; a step gives a group of routes the same ([*Steps*](../std/http.md#steps)). Computing the top-level constants as the program loads has a limit of its own: 60 seconds, and `[limits] shared` or 512MB, whichever is more ([`shared`](skate-toml/limits.md#shared)). **The memory limit counts live Skate data** (the values the request has made and still holds), not the process's memory: a database's own memory and the server's buffers aren't in it, nor are the top-level constants a request reads, which each worker thread makes once, on the first request there to read one, and every later request shares uncopied (an embedded file's bytes once for every thread); a copy a request makes of one, to change it, counts. **`[limits] shared` caps what the top-level constants take across the workers** instead, checked once per load, as `skate serve` starts and on each reload: each worker's copy of every constant (a long-running server's workers each come to read them all) times the most workers the profile allows, plus the `bytes` they hold once, measured as the memory limit measures values. Over it the server doesn't start, or a reload keeps the version already serving (E0720, naming the largest constants and the fixes: a higher `shared`, fewer workers, or making the value inside the function that needs it); within it, the startup log says the figure (`shared memory: 3.1MB per worker × 8 workers + 1.2MB of bytes kept once = 26MB of 256MB`). `skate check` doesn't report it, since it doesn't compute the constants. **Calls nest at most 10,000 deep**, a fixed limit rather than a setting: a function that calls itself with no way out stops within a fraction of a second, with a trace that shows the call once and counts the repeats (`… the same call 9997 more times`), instead of holding its worker until the time limit. A loop that never ends is stopped by the time limit, which is checked every thousand or so calls and backward jumps. **Values nest as deep as the code makes them**, a linked list 100,000 nodes long among them: `==` compares one and letting it go frees it at any depth, so a deep value never overflows the worker's stack. What writes a value out stops at 128 levels instead: as JSON, a value nested deeper is a panic ([`@skate.json`](../std/json.md#writing)), and in a log line, on an error page or in a failed test, what's deeper shows as `…`. **A value can hold one part many times over**: `tree = { left: tree, right: tree }` 40 times over is 41 records with 2^40 paths through them. `==`, a `Set`'s or `Map`'s key, a `Shared` value, a timer's context and a WebSocket's state each meet such a part once, however many paths lead to it. JSON writes the part once per path, and the memory and time limits stop it as it writes, as they stop any text that grows past them; a log line, an error page or a failed test shows the first 64KB of a value and `…` for the rest. **A standard-library function that does its work natively runs to its end once called**, so one large image resize or `'smallest'` compression can finish after the time limit has passed; each is bounded by its own input limit (`maxPixels`, `maxBytes`, `limits.body`), so it can't run forever, and the request stops as soon as it returns.
- **When a request goes wrong** (a panic, a failure passed to `panic`, or a limit), the log gets the whole story under the request's reference, and the client a 500. In production the 500 says only `Internal Server Error (ref 7f3a9c04e1b2)`; under the development profile it shows the details: an HTML page for a browser (the message, the code around it, the stack and the error return trace) and JSON for anything else. An HTML template's blocked URL is a warning in the log. **A check that refuses the program during a request** ([`refuse`](../std/diagnostics.md#refuse), or a route table finished inside a handler) is a panic like any other, a 500; its entry shows the diagnostics with the lines they point at, and a last line saying that kept in a top-level constant the check runs once as the program loads, and the server doesn't start until it passes. The development page and its JSON (`problem.diagnostics`, `problem.help`) say the same. The same holds for a WebSocket's, an event stream's, a timer's or a channel's run.

## Before `onRequest` {#before-on-request}

The server answers some requests itself, before the app's `onRequest` sees them, and logs each with the reason ([*The log*](log.md)). None of these limits is a setting: each is strict, and can be loosened later if a real app needs it.

### The request's head {#head-limits}

A request's head is its request line and its headers. Past each limit it's refused without its body being read:

| Limit | Past it |
| --- | --- |
| the whole head: 64KB | 431 Request Header Fields Too Large |
| headers: 100 | 431 |
| the target (the path and query string): 8KB | 414 URI Too Long |
| path segments (one per `/`): 128 | 414 |
| query parameters: 1,000 | 400 Bad Request |

The query's limit is the default of [`decodeForm`](../std/http.md#Request.decodeForm)'s `maxFields`, so a form sent with `method="get"` is refused no sooner than the same form posted. Past it the answer is 400, not 414: the target fits, but it holds more parameters than a form may. Empty pairs (`a=1&&b=2`) aren't counted.

The headers must arrive within 10 seconds of the connection opening or of the last answer, or the connection is closed without one.

### Malformed requests {#malformed-requests}

A request is answered 400 Bad Request before its body is read when:

- its path, or a name or value in its query, has a `%` not followed by two hexadecimal digits (`%zz`, a lone `%`), has `%00`, or decodes to bytes that aren't UTF-8 (`/a%FFb`): `request.url.path` and `request.url.query` are always the text that was sent, never a guess at it;
- its path decodes to a control character (`%01` to `%1F`, `%7F`), or a name or value in its query decodes to one other than tab, line feed and carriage return (`%09`, `%0A`, `%0D`, which a form's text may hold): such a character is never printed, so it can only hide something in a log, a file name or a header;
- a header's value isn't UTF-8;
- it has no `Host` header, more than one, or one that isn't a host name or address with an optional port from 1 to 65535 (`[::1]:8080` is read as the address `[::1]` and the port 8080);
- its target isn't a path: a full URL (`GET http://example.com/a`), a host and port, or `*` for any method but `OPTIONS`. `OPTIONS *` reaches the app with the path `*`.

A request whose `Host` isn't one the profile lists in [`[http] hosts`](skate-toml/http.md#hosts) is answered 421 Misdirected Request, before `onRequest` too.

### Blocked clients {#blocked-clients}

A request whose client is in a range [`[http] blockedCidrs`](skate-toml/http.md#blockedCidrs) lists is answered 403 Forbidden, before its host is checked and before `onRequest`, and logged with the client and the entry that holds it. The client is the one the program would see as `request.clientAddress`: behind a [trusted proxy](skate-toml/http.md#trustedProxies), the one the proxy names, so a client can't name itself into or out of a block from anywhere else. A request with no client address, over a Unix socket with no proxy, is never blocked. A reload applies a change to the list.

### Bodies {#bodies}

A request's body is read in full before the request waits for a worker, into one buffer: its `Content-Length` says how large, or the buffer grows as a body without one arrives. It's refused with:

- 413 Content Too Large over [`limits.body`](skate-toml/limits.md#body): before any of it is read when its `Content-Length` says so, so a client that asked (`Expect: 100-continue`) is never told to send it;
- 503 Service Unavailable, with `Retry-After`, when it doesn't fit in what's left of [`limits.bodies`](skate-toml/limits.md#bodies), the space every body arriving or waiting takes at once;
- 408 Request Timeout when it arrives slower than [`limits.minimumUploadPerSecond`](skate-toml/limits.md#minimumUploadPerSecond) on average, once it has been arriving for 30 seconds.

Each closes the connection, since what's left of the body isn't read. A body takes as long as it needs within those: the time it takes to arrive isn't counted under `limits.time`, which is for running the request. Once the request runs, its body is counted under its `limits.memory`, as a value it made.

### Connections {#connections}

At most [`server.connections.maximum`](skate-toml/server.md#connections.maximum) connections are open at once; at the maximum the server accepts no more until one closes. A WebSocket or an event stream the server holds isn't counted there, having its own maximum, and an event stream's connection closes when its stream ends. A connection whose client hasn't read what the server is sending for [`server.connections.stall`](skate-toml/server.md#connections.stall) is closed, and TCP keepalive finds a client that vanished without closing its connection.
