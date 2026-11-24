# @skate.http

```sk8
// src/index.sk8, the entrypoint
import @skate.http [Application, NotFound, Routes];

type Context = { db: Database };
type Entry = { id: integer, title: string };

// checked once, at startup; nothing connects until the first query
constant database = Database.configure('sqlite:./data.db') ?? panic('invalid database settings');

constant handleEntry = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> => {
    constant entry = try context.db.fetchOneOrNull(
        Entry,
        sql`SELECT id, title FROM entries WHERE id = {request.params.id}`,
    ) ??
        fail NotFound({ reason: `no entry {request.params.id}` });
    return ok(response.setText(entry.title));
};

constant pages = Routes.create(Context).add('GET', '/entries/:id', handleEntry);

// what the server serves: the context, built once, and the function it
// calls for each request
export constant app = Application.create(context = Context({ db: database }), onRequest = respond);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));
```

- **The entrypoint exports `app`, an `Application`** from `@skate.http`, and that's what the server serves: `export constant app = Application.create(context = context, onRequest = respond, onStart = prepare);`. It's a plain record, built by `Application.create`; only the server's reading of it is native. **The context** is built once, as the program loads, held by the app and handed first to every function the server calls. **`onRequest(context, request, response)`** is called once per request and **returns the response to send**. **`onStart(context)`** returns a `Result<void, Error>` and runs once per version of the program, in each process: after the top-level values are computed and `[limits] shared` is checked, before the version's first request (under `skate serve -d`, before the command returns), as a run under the request limits, `[limits] time` and `memory`, whose locks and connections go back as it ends. It's for what a version needs done once: creating a table, `try db.connect()` to refuse to start without a database, warming a value. Left out, it does nothing. **A failure in it (an error or a panic) fails the load**, as a top-level `try` does: the server doesn't start, and a reload keeps the old version serving; either way the log gives the error, and where it failed, after "the application's `onStart` failed". `skate serve reload`'s check can't see it, as it can't see a top-level value that fails. **The server reads the entrypoint's exported constant named exactly `app`** and nothing else: another file may hold applications under any name. Settings stay in `skate.toml`: the app holds no address, worker count or limit. Requests share nothing, and web mode is fully synchronous.
- **The response is handed to `onRequest` and returned by it.** The seed response carries the project's defaults, among them **`X-Content-Type-Options: nosniff`**, so a browser takes the `content-type` it's given rather than guessing one from the body (a handler can remove it like any header; the server's own answers, a 413 or a 500, carry it too), and the helpers derive a new one from the one held: **`response.setHtml(page)`**, **`response.setJson(Type, value)`** (written as `Type`, [*Records*](../language/records.md)), **`response.setText(content)`**, **`response.setBody(data, contentType)`** (binary content, `bytes`, with the type given: `setBody(thumbnail.toJpeg(), 'image/jpeg')`), **`response.setStatus(code)`** and **`response.redirect(url[, status])`** (303 See Other by default, the right answer to a form). Headers derive the same way: `setHeader`, `addHeader`, `removeHeader`. Each gives back the type it was called on, so they chain. There is no `send`: returning the response is what makes **exactly one response per request** a matter of the type rather than of the paths through the code. **`onRequest` returns a `Response`, never a `Result`**: the functions it calls can return a `Result`, and it answers the failure (`respond(context, request, response).catch((error) => ok(response.answer(error)))`).
- **`Request` and `Response` share a `Message`**, `{ headers: Headers, body: bytes }`, so reading a body is declared once and a function that needs no more than those two takes a `Message` and is given either. A `Request` adds `method` (a **`Method`**: `'GET' | 'HEAD' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'OPTIONS' | 'QUERY'`; the server answers any other method with 501 without calling `onRequest`, and `request.method == 'POTS'` is a compile error) **`url`** (a `Url`: `scheme`, `host`, `port`, `path` *decoded*, `rawPath` as it arrived, `query`, `rawQuery`, and a `@toString` that writes it back) and **`clientAddress`**, who sent it (an `IpAddress | null`; see *The client's address*, below). A `Response` adds `status`.
- **`Headers` and `Query` are read-only multi-maps**, read with `get` (the first value), `getAll` (every one), `has` and `keys`, because a header may repeat and `set-cookie` must. There is no `[ ]`: indexing would quietly give the first of several. Header names fold to lowercase and are matched without case; query names are case-sensitive, and a trailing `[]` is stripped from one, so `?filter[]=a&filter=b` reads under one name. Both are written from a record, as a `Map` is: `Headers({ 'content-type': 'application/json' })`.
- **A body is `bytes`**, so a generated image or PDF is as expressible as a page, and text is read from it with `string(message.body)`, which returns a `Result` because bytes needn't be UTF-8. **`request.decodeJson(Order)`** decodes a JSON body as `Json.decode` does, and **`request.decodeForm(Signing)`** a form, urlencoded or `multipart/form-data` (which a form with a file input sends), reading each value into its field's type the way `Json.decode` reads text into one; a name given more than once fills an array field. Either fails with **`UnsupportedMediaType`** (an `HttpError`, 415) unless the request says which it is, or when it was sent compressed (a `content-encoding` other than `identity`, named in the error's `contentEncoding`): a reader takes the body as it arrived and never decompresses it out of sight, since a few kilobytes can decompress to gigabytes, so an app that accepts compressed bodies calls `decompress` by name with its own limit (see [*Compression*](compression.md#compression)); a form's body that can't be read as its content type says is an **`InvalidForm`** (400), its `reason` saying which: a torn `%` escape, a multipart type with no boundary, a body cut short before its closing boundary, more than 1,000 parts; as text that isn't JSON is an **`InvalidJsonBody`** (400); and a body that is read but doesn't fit the type is an **`InvalidBody`** (422): a `DecodeError` and an `HttpError` at once, with every issue at JSON Pointers into the body, forms included (`/name`). A plain `DecodeError` or `InvalidJson` carries no status, because the same text in a database row, a file or another service's reply is the server's to explain, not the client's: `answer` sends a bare 500 for it. These readers are on `Request` only, since their failures are the client's mistakes.
- **A file sent in a form is a `FormFile`**, `{ clientName: string, clientType: string, contents: bytes }`, a field of the type `decodeForm` reads: `FormFile`, `FormFile | null = null` for an input that may be left empty (which reads as its default, `null`, never as a file of no bytes; a required one left empty is an issue saying to choose a file), or `FormFile[]` for `<input multiple>`, in the order sent. **It's held in memory, within the profile's `limits.body`**, which the server enforces before the app runs (413). Its size is a rule like any other (`.require('/picture', (form) => form.picture.contents.length <= 2_000_000, 'is over 2 MB')`). `clientName` and `clientType` are what the visitor's browser said, so they arrive as sent (a `../../etc/passwd` included; `%22`, `%0D` and `%0A`, a browser's escapes for `"` and line breaks, are turned back): **store an upload under a name the app makes, and learn what it is from its `contents`**. The same field sent urlencoded, by a `<form>` without `enctype="multipart/form-data"`, is an `InvalidBody` issue saying to add it; a file sent for a text field, and text for a file field, each say which was sent. `setForm` writes `multipart/form-data` when its record holds a `FormFile`, so a test builds an upload with `Request.create('POST', '/avatar').setForm(NewAvatar, NewAvatar({ caption: 'x', picture: FormFile({ … }) }))`. Streaming a big upload to disk, with a body limit per route, is **(later)**.

  <!-- fragment: `request` is the handler's, and the function returns a `Result` -->
  ```sk8
  type NewAvatar = { caption: string, picture: FormFile };

  constant form = try request.decodeForm(NewAvatar);
  // Never trust `clientName` or `clientType`: the bytes say what it is.
  constant image = try Image.parse(form.picture.contents);
  // A name the app makes, which `'create'` refuses to write over.
  constant name = `{bytes.generateRandom(16).toHex()}.png`;
  constant file = try FileWriter.open(`uploads/{name}`, 'create');
  defer file.close();
  try file.write(image.toPng());
  try file.flush();
  ```
- **Refusals named after their status:** `BadRequest` (400), `Forbidden` (403), `NotFound` (404) and `Conflict` (409), each with one field, `reason`, which is its message: ``fail NotFound({ reason: `no entry {id}` })``. Extending one keeps its status and its message (`type MissingEntry extends NotFound = { id: integer }`); an error with a message of its own extends `HttpError`. Status codes have names as associated constants on **`Status`**: `response.setStatus(Status.notImplemented)`; they're plain `integer`s (every standard code, named after its RFC 9110 reason phrase).
- **Errors to responses:** the standard abstract **`HttpError`** extends `Error` and requires a `status`, so an error with a status of its own is declared `type NoEntry extends HttpError = { … };`. **`response.answer(failed, format = 'text')`** answers any failure: an `HttpError` with its status and its message, since the client caused it and the message is written for them; anything else with a bare 500, its message logged under the request's reference (at the line that called `answer`), since it may say more than a stranger should read. **`'json'` sends RFC 9457 problem details** (`application/problem+json`): `{"title":"Not Found","status":404,"detail":"no entry 7"}`, a `DecodeError`'s issues as `"errors":[{"pointer":"/name","detail":"can't be empty"}]`, and a 500 as `{"title":"Internal Server Error","status":500}`. The format is a parameter, not read from `Accept` (curl and fetch send `*/*`): an app that chooses writes the condition, `response.answer(error, (request.bodyFormat == 'json') ? 'json' : 'text')`. It takes no status: a domain error that should be a 404 is declared an `HttpError`. Showing the details and the error return trace in the body under the development profile is **(later)**; so is an `'html'` format.
- **Routing.** A **`Routes`** table, `Routes.create(Context).add('GET', '/entries/:id', handleEntry)…`, holds a method, a pattern and a handler per route, and `pages.dispatch(context, request, response)` runs the handler of the route that takes the request. **Patterns are URL Pattern syntax**, for the path: `:id`, `:id(\\d+)` (a constraint, a regular expression with `\d` as `[0-9]`), `*`, `{/:slug}?`, `:tag+`, `:tag*`. **The parameters' type is the handler's**: `handleEntry`'s `request: Request<{ id: integer }>` makes `:id` an `integer`, read into `request.params`. A request no route has matched is plain **`Request`**, a `Request<{}>`. **The most specific route wins, whatever order they were added in**: a literal segment beats a parameter, a parameter beats a wildcard, and a route whose values don't fit its types (`/entries/abc`, or `042`, since a path's integers have one spelling) doesn't take the request, so a less specific one may. Two routes for one method that a path could match with neither more specific **conflict**, two parameters of different kinds at one position included: a table the checker can read (a chain of `add`, `addFile`, `addStep` and `addRoutes` from `Routes.create`, each group written in place or a top-level constant, here or imported, with literal patterns and prefixes) is checked when the program is (E0692), and one built another way refuses the route as the program loads. Patterns and their names against the handler's type are checked when the program is too (E0690, E0691); a repeated parameter fills an array, an optional one that matches nothing is left out, so its field needs a default (`slug: string | null = null`, or `page: integer = 1`). Matching splits the raw path into segments before decoding each, so `%2F` stays inside its segment. **`dispatch` fails with `NotFound`**, or with **`MethodNotAllowed`** (405) when a route has the path for other methods, whose `allow` header `answer` sets, and **refuses a cross-origin request that changes something** once a route has taken it (`Forbidden`, 403; see *Cross-origin requests*); a `GET` route answers `HEAD`, and the server sends `HEAD` no body. **`Route.create('/entries/:id', type { id: integer })`** makes a route on its own: `entryRoute.fill({ id: 7 })` builds `/entries/7`, each value percent-encoded, and `entryRoute.match(request)` gives a `Request<{ id: integer }> | null`, for an app that dispatches by hand. A helper that takes any matched request takes a `Message` (headers and body) or is generic, `Request<$Params>`. **`Handler<$Context>`** names a handler's type, an alias for `(context: $Context, request: Request, response: Response) => Result<Response, Error>`, so a function that takes the handler it hands on writes `next: Handler<UserContext>`, and any function of that shape is one.
- **Steps.** Code that runs around handlers (signing in, timing, catching a failure) is a **step**: a handler with a fourth parameter, `next`, the handler it hands on. `(context: Context, request: Request, response: Response, next: Handler<UserContext>): Result<Response, Error>`. It **stops the request** by returning or failing without calling `next`, **runs code after the handler** after the call, and **catches its failure** with `.catch` on what `next` returned. It's a plain function, tested by calling it with a `next` of its own; the standard library exports no type for it. **`routes.addStep(requireUser)` runs the step around the routes added after it, and only those**, steps in the order they're written: in `Routes.create(Context).add('GET', '/', handleHome).addStep(timed).addStep(requireUser).add('GET', '/account', handleAccount)`, `/` runs no step, and `/account` runs `timed`, then `requireUser`, then the handler. Each route keeps the steps above it, composed once, as the table is built, so a step costs a call per request and nothing more. **A step changes the context by building one the app declares**: `type UserContext extends Context = { user: User };`, then `next(UserContext({ ...context, user }), request, response)`; with `extends`, a handler written for a `Context` still takes one. A check that adds no field still makes a type of its own (`type AdminContext extends UserContext = {};`, `next(AdminContext({ ...context }), …)`), and since records are nominal only that step makes one. The table carries both contexts, **`Routes<$Given, $Inner>`**: what `dispatch` is given, and what a route added now receives. `Routes.create(Context)` is a `Routes<Context, Context>` (`Routes<Context>` for short, since `$Inner` defaults to `$Given`), `addStep` turns `$Inner` into the context the step's `next` takes, and `add` checks each handler against `$Inner`. So **a handler that takes a `UserContext` can only be added below the step that makes one**: anywhere else is E0728, which names the steps in scope that make it, in the order to add them; the same goes for a step given a context it doesn't take. Nothing requires steps to come before routes; a step that keeps its type (`timed`) written below some routes simply doesn't cover them. A step generic in its context, `(context: $Context, …, next: Handler<$Context>)`, hands on whatever it's given; one written for a `Context` hands on a `Context`, and E0728 says so below it. **The handler's `params` are its route's**, matched before any step ran, whatever request a step hands on. **A request no route takes runs no step**: it goes straight to `NotFound` or `MethodNotAllowed`, so a 404 costs no session read. Code for every request, matched or not (security headers on a 404, timing, rate limits, a CORS preflight), goes in `onRequest` around `dispatch`. **WebSocket and event-stream routes are `GET` routes**, so their steps run around the handshake and the handler passes the context they made to `upgrade` or `setEventStream`; steps don't run for a connection's events, and `guard` is still the handler's to call.
- **Groups.** **`routes.addRoutes(group, prefix = '/admin')`** adds every route of another table, each inside the group's own steps and then the steps above `addRoutes`, at its pattern under the prefix: `/users` is `/admin/users`, and the group's `/` is `/admin` itself. The routes are **flattened into the one table**, so the most specific still wins and two that conflict are refused (E0692) across groups as within one. `group` is made for exactly the context the steps above `addRoutes` hand on (E0728 otherwise). **The prefix is fixed segments**, starting with `/` and not ending with one; leave it out for a group that shares steps but no path. A parameter, a wildcard or a group in a prefix is E0765, since a route's parameters are checked where it's added: write `:org` in each route's own pattern instead. Groups nest, their prefixes joining. **A group's routes keep its `checkOrigin`**, so `Routes.create(Context, checkOrigin = false)` for webhooks stays unchecked inside a table that checks. The checker reads a table's routes with their steps, the way the conflict check does, for a listing of each route and its steps (`GET /account  requireUser → handleAccount`); the `skate routes` command that prints it is **(later)**.
- **A query decodes into a type**: `request.url.query.decode(type { page: integer })`, as a form's body does, with every parameter that doesn't fit reported at once in an **`InvalidQuery`** (400), whose issues name the parameters (`answer`'s JSON lists them as `{ "parameter": "page", … }`).
- **`routes.addFile(path, file, contentType = null, immutable = false)`** in `@skate.http` serves an embedded file from a `Routes` table: `Routes.create(Context).addFile('/css/site.css', stylesheet)`. It answers `GET` and `HEAD` (any other method gets `MethodNotAllowed`, with `Allow: GET, HEAD`) at **exactly `path`**: a parameter, wildcard or group is refused (E0694), and the route joins the table's conflict check as a `GET` route. **A path computed from an embedded file is fixed too**: a text template whose every hole is a file's `name` or `path`, `` addFile(`/{css.name}`, css) ``, is folded when the program is checked, so the route is checked for conflicts and listed by `skate routes` as `/app.3f9a1c.css`, through groups alike. **The content type comes from the file's extension**, from a short table (`css`, `js`, `html`, `json`, `svg`, `png`, `woff2` and the rest a site's pages link to; `skate explain E0693` lists all 25), compared whatever its capitals, with `charset=utf-8` on the `text/` types; **an extension not in it, with no `contentType`, is an error, never a guess** (E0693 when `skate check` can trace the file to its `embedFile`, a panic when the table is built otherwise). Every response carries **an `ETag`** (the first 16 bytes of the file's `hash`, in hexadecimal and quotes, so every server and every build of the same bytes agrees), and **`Cache-Control: no-cache`** (the browser keeps a copy and asks each time), or with **`immutable = true`**, `Cache-Control: public, max-age=31536000, immutable` (the browser keeps it a year without asking, for a file whose name changes with its contents; said in the call, never guessed from the name), beside the `X-Content-Type-Options: nosniff` every response has; a request whose `If-None-Match` names the tag (or `W/` it, or `*`) gets **`304 Not Modified`** with the same headers and no body. No `Last-Modified` (an embedded file has no honest date), no ranges: a request for part of the file gets all of it. A handler that wants other headers on a file writes them itself with `response.setBody(file.contents, type)`.

## Cookies {#cookies}

- **Cookies** are in `@skate.http`. `request.cookies` is a `Map<string, string>`, values percent-decoded; the first of a repeated name is kept and a value with a broken escape is left out. `response.setCookie(name, value, maxAge = null, path = '/', domain = null, secure = true, httpOnly = true, sameSite = 'Lax')` adds a `Set-Cookie` header, value percent-encoded, replacing one set already under the same name, path and domain; `maxAge` is a `Duration`, and `null` makes a cookie that ends with the browser. `response.removeCookie(name, path, domain)` sends it expired. **The defaults are the secure ones and are switched off by name**, and a combination browsers drop without a word panics with the rule: a name of anything but letters, digits, `-`, `_` and `.`, a path not starting with `/` or a path or domain holding `;`, `SameSite=None` without `secure`, a `__Host-` cookie without `secure` and `path = '/'` or with a `domain`, a `__Secure-` one without `secure`. Both are written in Skate over `headers` and `addHeader`. `Url.encodeComponent(text)` and `Url.decodeComponent(text)` are the percent-encoding they use: every byte but the unreserved `A–Z a–z 0–9 - . _ ~` is `%XX`, and decoding gives `null` for a broken escape or bytes that aren't UTF-8.

## WebSockets {#websockets}

**A WebSocket is accepted by an ordinary `GET` handler, and then held by the server on its own threads, with no worker waiting on it.** Each thing that happens to the connection (it opened, a message arrived, it closed) is a short, ordinary run of its own, under the request limits, calling one of its handler's functions with the context and the state the connection keeps. The state a function returns is the one the next is given. Everything here is in `@skate.http`.

```sk8
import @skate.http [Application, Closed, Routes, WebSocket, WebSocketHandler];
import @skate.log [log];

type Context = { greeting: string };

// What this connection remembers between its messages.
type Count = { seen: integer };

constant answer = (
    context: Context,
    socket: WebSocket,
    state: Count,
    text: string,
): Result<Count, Error> => {
    constant seen = state.seen + 1;
    try socket.sendText(`{context.greeting}, message {seen}: {text}`);
    return ok(Count({ seen }));
};

constant goodbye = (
    context: Context,
    socket: WebSocket,
    state: Count,
    closed: Closed,
): Result<void, Error> => {
    log('info', `closed {closed.code} after {state.seen} messages`);
    return ok();
};

constant counter = WebSocketHandler.create(onTextMessage = answer, onClose = goodbye);

constant handleSocket = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => response.upgrade(request, counter, context, Count({ seen: 0 }));

constant pages = Routes.create(Context).add('GET', '/socket', handleSocket);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(context = Context({ greeting: 'hello' }), onRequest = respond);
```

- **`response.upgrade(request, handler, context, state = {}, protocols = [])`** returns the 101 that hands the connection to `handler` once it's sent; the handler returns it like any response, so authentication, the route's values and the first state come from the request, and refusing is the handler failing (`fail Forbidden(…)`). It fails with **`UpgradeRequired`** (426, which `answer` sends with the `upgrade` and `sec-websocket-version` headers a handshake needs) when the request isn't a WebSocket handshake, and with `Forbidden` (403) when another site's page sent it: **the `Origin` is always checked**, since a handshake is a `GET` carrying the visitor's cookies and `checkOrigin` passes every `GET`. An `Origin` in `[http] trustedOrigins` passes; otherwise its host must be the request's `host` (without case); a request with no `Origin` isn't from a browser, and passes. A refusal is logged as a warning: `refused a cross-origin WebSocket: GET /socket (origin: https://elsewhere.example)`. `protocols` lists the subprotocols the server speaks, best first: the first the client offered is chosen and named in the 101, and `socket.protocol` gives it (`null` when none was); a client that offered only others is refused with `UpgradeRequired`. There's no `Routes.addWebSocket`: the route is an ordinary `GET`.
- **The handler is a plain record of functions**, built by **`WebSocketHandler.create(onOpen, onTextMessage, onBinaryMessage, onClose)`**, each optional and `null` by default, so a connection the server only pushes to needs only `onOpen`, and a library can wrap one handler's functions in its own. Each takes the context, the `WebSocket` and the state: `onOpen` runs once the client has its 101, before the first message; `onTextMessage` runs for each text message, given its text, already checked to be UTF-8 (text that isn't closes the connection with 1007), so there's no `Result` to unwrap, and decoding stays explicit (`Json.decode`); **`onBinaryMessage`** runs for each binary message, given its `bytes` as they came (joined into one when the client sent it in pieces, and never checked as text); `onClose` runs once for every connection whose `onOpen` ran, however it ended, with the last state a function returned and a **`Closed { code, reason }`**, and returns `Result<void, Error>`. It doesn't run if the process is killed, so what it tidies (a row saying who's online) must also expire on its own. **A connection isn't all text or all binary**: a protocol can mix them (a text control channel beside binary media), each message going to its own kind's function in the order they arrived, with the state passed from one to the next. **A message of a kind the handler has no function for closes the connection with 1003** (unsupported data): a text message with no `onTextMessage`, a binary message with no `onBinaryMessage`; the warning names the function to add, and messages of the other kind had worked until then. A function of the wrong shape is a type error at `create` (one taking a `string` given as `onBinaryMessage` is pointed to `onTextMessage`, and the other way round), and a state that isn't the handler's at `upgrade`.
- **One connection's runs happen one at a time, in order**: `onOpen`, each message as it arrived, then `onClose`. Different connections' run side by side, on any worker.
- **The state is the connection's own memory**: which room it's in, a counter, how far a protocol has got. It's any `Data` (a function or a `Database` is refused, E0416; handles belong in the context), `{}` when `upgrade` is given none, frozen between runs, and gone when the connection ends. It's never the visitor, which is the session, read live in any run with `context.sessions.read(socket.request)`. **A state over `websockets.state`** (16KB by default, counted as a `Shared` value's copy is) fails the run that returned it.
- **`context`, `state` and the request are kept with the connection, frozen**, as a timer's context is: a context holding something only the accepting run can use, such as a `Lock` it holds, panics in `upgrade`, naming where it is (`context.guard`).
- **`socket.sendText(text)`**, **`socket.sendJson(Type, value)`** (written as `setJson` writes a body, sent as text) and **`socket.sendBytes(data)`** (a binary message, byte for byte) queue a message and return at once: sending never waits for the client, and messages of both kinds arrive in the order they were sent. Each returns `Result<void, WebSocketClosed>`, failing only once the connection is closed or closing (in `onClose` too). A client that falls more than `websockets.buffer` behind is closed with 1013 rather than sent less. **One verb per kind**, as `setText` and `setBody` are, since a function can't take `string | bytes`: there's no bare `send`, and `bytes` given to `sendText` (or text to `sendBytes`) is a type error that suggests the other. There's no `bufferedAmount`, and no `binaryType`: Skate has one `bytes`. **`websockets.message` applies to binary messages as to text** (over it: 1009, checked as the pieces arrive), and a message of either kind counts against its run's `[limits] memory`, as a value the run made would. A group sends text only (`groups.sendText`, `groups.sendJson`): a binary message goes to one socket.
- **`socket.close(code = CloseCode.normal, reason = '')`** returns `void`, so it can be deferred: the messages already sent go first, then the close, and the client has 5 seconds to answer it; a second call does nothing. **`CloseCode`** is an `integer` with names, as `Status` is: `normal` (1000), `goingAway` (1001), `unsupportedData` (1003), `policyViolation` (1008), `messageTooBig` (1009), `internalError` (1011), `serviceRestart` (1012), `tryAgainLater` (1013), `unauthorized` (3000), and `noStatus` (1005) and `abnormal` (1006), which `onClose` reads and nothing sends. A program's own codes go from 4000 to 4999. **A code that can't be sent (1004, 1005, 1006, 1015, 1016 to 2999, or outside 1000 to 4999) is an error when it's written in the code (E0433)**, and so is a reason over 123 bytes of UTF-8 (E0434), the most a close frame holds; built while the program runs, either panics.
- **`socket.request`** is the handshake's request, as the `GET` handler saw it (method, URL, headers, cookies), and **`socket.id`** is text unique among the process's open connections and the same in each of one connection's runs: what a timer or a presence record is keyed by. It means nothing to a client.
- **A connection that lasts as long as its session** is the handler wrapped by `sessions.guard(handler)`, where the connection is accepted: ending the session closes it with 3000 (`CloseCode.unauthorized`), and while it's open the session doesn't go idle ([*Cookies, locks and sessions*](session.md)). An event changes the session with `sessions.updateExisting(socket.request, change)`.
- **A function that fails** (returns an error, panics, runs out of time or memory) or returns a state over `websockets.state` is logged at `error` with its trace, under the handshake's reference, and the connection is closed with 1011 (internal error); `onClose` still runs, with the last state that was returned. The server logs each close it chose itself, with the reason: `GET /socket closed 1011 after 4s: an event's run failed`.
- **A reload closes the old version's connections with 1012, a shutdown every connection with 1001**, each after its run in flight, and `onClose` runs either way, on the version that accepted the connection (see [*Reloading*](../tools/reloading.md)): a client reconnects on either, to the version serving then. Nothing moves a connection to the new version. A connection's log lines all carry its handshake's reference (see [*The log*](../tools/log.md)).
- **Testing one:** `connectWebSocket(app, request)` from `@skate.test` sends `request` to the app as a handshake, adding the handshake's headers (give it `origin` and `host` to test the check), and returns a **`WebSocketClient`**: `client.response` is what the app answered (the 101, or the refusal), and if it upgraded, the connection is open and `onOpen` has run. **`client.sendText(text)`** runs `onTextMessage` there and then, as a run of its own, so **`client.received`**, every text message the server sent so far, has its answer on the next line; **`client.sendBytes(data)`** runs `onBinaryMessage` the same way, and **`client.receivedBytes`** is every binary message, as `bytes` (two lists, since one of text and bytes together can't be typed); **`client.close(code, reason)`** closes from the client's side, running `onClose`; **`client.closed`** is how it ended, by either side, or `null`. There's no network, no server and no waiting. The profile's `[websockets]` limits apply with the server's codes (1009 for a message over `message`, 1011 for a state over `state`, 1013 past `buffer`), and a failure is logged as the server logs it, for `readLog()` to read. A handler's functions are also just functions, which a test can call with a context of its own.

## Groups of connections {#connection-groups}

**`ConnectionGroups` sends one message to many connections, with no run per connection.** A group is a name and the open connections in it: a group per user (`user:{id}`) is how one user's tabs are reached, a group per page how everyone watching it is. Sending to a group appends the message to each member's queue on the sending run's thread, and the server's own threads write it, so sending to ten thousand connections is ten thousand appends, not ten thousand runs. Everything here is in `@skate.http`.

```sk8
import @skate.http [Application, ConnectionGroups, Routes, WebSocket, WebSocketHandler];

type Context = { groups: ConnectionGroups };

// Which order a page is watching.
type Watching = { order: integer };

// Puts the page's connection in its order's group as it opens.
constant follow = (context: Context, socket: WebSocket, state: Watching): Result<Watching, Error> => {
    context.groups.add(socket, `order:{state.order}`);
    return ok(state);
};

constant watcher = WebSocketHandler.create(onOpen = follow);

constant watch = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> =>
    response.upgrade(request, watcher, context, Watching({ order: request.params.id }));

// An ordinary request, with no connection of its own: every page
// watching the order hears that it shipped.
constant ship = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> => {
    context.groups.sendJson(`order:{request.params.id}`, type { status: string }, { status: 'shipped' });
    return ok(response.setText('shipped'));
};

constant pages = Routes.create(Context)
    .add('GET', '/orders/:id/watch', watch)
    .add('POST', '/orders/:id/ship', ship);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({ groups: ConnectionGroups.create() }),
    onRequest = respond,
);
```

- **`ConnectionGroups.create()`** makes a set of groups, kept in this process's memory: no I/O, so nothing here can fail or returns a `Result`, and nothing is shared with another process (the browsers connected to other processes are reached through a channel, by a `Broadcast`: [*Broadcasting*](broadcast.md#broadcasting)). **Make it at the top level and pass it in the context**, so a request's handler, a timer and a connection's own functions all reach the same groups; one made inside a run goes when the run ends, and using it after panics. Two `ConnectionGroups` share no names, so two libraries can't collide on one and a test's are its own. **Each version of the program has its own**, as it has its own top-level values: after a reload, the new version's code sends to the new version's groups, and the connections the old version accepted stay in the old one's.
- **`groups.add(connection, name)`** puts a `WebSocket` or an `EventStream` in the group `name` until it closes or **`groups.remove(connection, name)`** takes it out; adding it again does nothing, so it gets each message once. A connection can be in any number of groups. **A name is any text up to 255 bytes** of UTF-8 (spaces and newlines included; a longer one panics), built while the program runs. **Only the server's code adds a connection to a group**: a client can't name a group and listen; it asks, and a handler decides.
- **`groups.sendText(name, text)`** and **`groups.sendJson(name, Type, value)`** (written once, as `setJson` writes a body) send to every connection in the group as `socket.sendText` would, and return at once. **Every member sees one order**, and a sender that's a member gets its own message. **A member more than `websockets.buffer` behind is closed with 1013** (try again later), and the others still get the message. Sending to a group with no one in it does nothing. A handler that adds its connection, then reads the current state and sends it, may send an update the state already holds, but can't miss one.
- **`groups.close(name, code = CloseCode.policyViolation, reason = '')`** closes every connection in the group as `socket.close` would, after what was already sent to it, and each one's `onClose` runs; **`groups.closeAll(code, reason = '')`** closes every connection in any of the groups. Their codes and reasons are checked as `socket.close`'s are (E0433, E0434; a panic when built while the program runs).
- **A connection leaves every group it's in when it closes**, however it closed, so a group holds only open connections and a send after a member closed reaches the others. **`groups.count(name)`** is how many of this process's open connections are in the group, each once however often it was added: a library listens for something only while someone's there, or sees that a group has emptied. A count across processes is the program's to keep, in a store.
- **Testing:** a `WebSocketClient` reads what was sent to it, by its own connection's functions or by a group, when the test next uses it (`received`, `closed`, `sendText`, `close`), and a close a group sent closes it then, running `onClose`. So a client the test doesn't use isn't reading, and falls behind as a slow one would. The test's own code can send to a group, and call `app.onRequest(…)` to send from a request.
- **An event stream is a member like a WebSocket** (see *Event streams*): `add` and `remove` take either, one group may hold both, a send reaches both with no run, and `close` and `closeAll` end a stream (a stream has no code, so the code and reason are a WebSocket's only).

## Event streams {#event-streams}

**An event stream (server-sent events) is a WebSocket with nothing coming in**: a `text/event-stream` response the server keeps open on its own threads, with no worker waiting on it, sending what the program sends to it. A browser reads one with `new EventSource(url)` and nothing else, reconnecting by itself when the stream ends, so it's the simplest way to push to a page: a progress bar, a feed, a count. Its handler hears that it opened and that it closed, each a short run of its own, and a group feeds it as it feeds a WebSocket. Everything here is in `@skate.http`.

```sk8
import @skate.http [Application, ConnectionGroups, EventStream, EventStreamHandler, Routes];

type Context = { groups: ConnectionGroups };

type Progress = { done: integer, total: integer };

// Where the import has got to, then whatever the group sends after it.
constant watch = (context: Context, stream: EventStream, importId: integer): Result<integer, Error> => {
    context.groups.add(stream, `import:{importId}`);
    try stream.sendJson(Progress, Progress({ done: 0, total: 100 }));
    return ok(importId);
};

constant progressFeed = EventStreamHandler.create(onOpen = watch);

// `GET /imports/:id/progress`: an ordinary request that returns.
constant handleProgress = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> =>
    ok(response.setEventStream(request, progressFeed, context, request.params.id));

// Wherever the import gets on, with no run per page watching it.
constant reportProgress = (context: Context, importId: integer, done: integer): void =>
    context.groups.sendJson(`import:{importId}`, Progress, Progress({ done, total: 100 }));

constant pages = Routes.create(Context).add('GET', '/imports/:id/progress', handleProgress);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({ groups: ConnectionGroups.create() }),
    onRequest = respond,
);
```

```js
new EventSource('/imports/7/progress').onmessage = (event) => {
    const { done, total } = JSON.parse(event.data);
    document.querySelector('progress').value = done / total;
};
```

- **`response.setEventStream(request, handler, context, state = {})`** returns a 200 with `content-type: text/event-stream`, `cache-control: no-store` and `x-accel-buffering: no` (so nginx sends each message as it comes), and the server keeps the connection open once the head is sent. The route's handler is an ordinary request that returns, so no worker is held and `[limits] time` needs no exception. Refusing is the handler failing, as anywhere. A response whose body is set again afterwards (`setText`) is an ordinary response. One stream more than `eventStreams.maximum` is answered 503.
- **The handler is a plain record of two functions**, built by **`EventStreamHandler.create(onOpen, onClose)`**, both optional and `null` by default. Each takes the context, the **`EventStream`** and the state: `onOpen` runs once the head is sent and returns the state to keep, and what it sends arrives before anything sent after it, so it's where a page gets the current state before the live messages; `onClose` runs once for every stream whose `onOpen` ran, however it ended, with the state `onOpen` returned, and returns `Result<void, Error>`. A `WebSocketHandler` is another type, refused at `setEventStream`.
- **The state** is any `Data`, `{}` when `setEventStream` is given none, kept frozen with the context and the request, and held to **`websockets.state`**, the same cap as a WebSocket's (a function or a `Database` in it is refused, E0416; a context holding a held `Lock` panics, naming where it is).
- **`stream.sendText(text)`** and **`stream.sendJson(Type, value)`** queue one message and return at once, `Result<void, EventStreamClosed>`, failing only once the stream is closed or closing. The server writes each as one event: a `data:` line for each line of the text and a blank line, so the browser's `onmessage` gets the text whole, line breaks and all (each written as `\n`, an empty last line kept). **`stream.close()`** ends the stream once what was sent has gone, and `onClose` runs; a second call does nothing. **`stream.request`** is the request that opened it, and **`stream.id`** text unique among the process's open connections, WebSockets included.
- **The server does the rest of the format**: first a `retry:` of one to five seconds, different for each stream, so that browsers reconnecting after a reload don't all come back in the same instant; and when nothing has been written for `eventStreams.ping` (30 seconds), a comment line, which the browser ignores, so a proxy doesn't close the stream as idle, and a client that went quietly is found. **No `id:` and no replay**: nothing is stored, so a browser's `Last-Event-ID` would have nothing to resume from; an app that sends a catch-up does it in `onOpen`, reading what it needs from `stream.request`. An `id` on `sendText` is **(later)**.
- **A browser reconnects to a stream that ended**, after the `retry:`: a page that's finished with one closes its `EventSource`.
- **A client that falls more than `eventStreams.buffer` behind** (256KB) has its stream ended rather than sent less, and so does one that reads nothing for `eventStreams.ping`: its connection is dropped, and its `EventSource` reconnects and reads the current state. A function that fails, or a state over `websockets.state`, is logged at `error` with its trace and the stream is ended; `onClose` still runs. The server logs each end it chose itself: `GET /imports/7/progress closed after 4s: the client fell more than eventStreams.buffer (256KB) behind`. With `log.requests`, a stream has a line as it opens (`GET /imports/7/progress 200 2ms`) and one as it ends (`GET /imports/7/progress closed after 12m31s: 310 sent`).
- **A reload ends the old version's streams, and a shutdown every stream**, as it closes WebSockets: spread evenly over 10 seconds after a reload, each after its run in flight, `onClose` running on the version that accepted it, and the browser reconnecting to the version serving then.
- **Settings:** `[profiles.<name>.eventStreams]` has `maximum = 1024`, `buffer = '256KB'` and `ping = '30s'`, each read once as the server starts (a reload that changes one is refused). **The open-file check at start counts both tables**: `websockets.maximum` and `eventStreams.maximum` together, with the requests and the workers, against the process's limit (E0735, naming each number and the `ulimit -n` or `LimitNOFILE=` line). The startup log gives the worst case and the idle figure: `event streams: up to 1024, at most 278MB (6MB when idle)`.
- **Origin** needs nothing: a page on another site can't read the stream without CORS headers the app would have to add.
- **Testing one:** `connectEventStream(app, request)` from `@skate.test` sends `request` to the app and returns an **`EventStreamClient`**: `client.response` is what the app answered, and if it answered with a stream, `onOpen` has run. **`client.received`** is the data of every message so far, written in the stream's format and read back as a browser reads it; **`client.close()`** goes, as a closed tab does, running `onClose`; **`client.closed`** says whether the stream has ended, from either side. As for a `WebSocketClient`, what a group sends is read when the test next uses the client, and `[eventStreams] buffer` applies.

## Cross-origin requests {#cross-origin}

**A `GET` must never change anything.** A browser sends a site's cookies, the `SameSite=Lax` session cookie included, with a link from any other site, so a `GET` that deletes, buys or signs out can be triggered by a page elsewhere (cross-site request forgery). What changes something is a `POST`, `PUT`, `PATCH` or `DELETE`, and those are checked.

- **`Routes`'s `dispatch` checks every request a route takes, before its handler runs**, and fails with **`Forbidden`** (403) for one another site's page sent. The route is found first, so a path no route has is `NotFound` and one with no route for its method `MethodNotAllowed`, as for any request. There is no token to put in forms: the check reads the headers browsers send, as Go's `CrossOriginProtection` and Rails do. In order: a `GET`, `HEAD` or `OPTIONS` passes; an `Origin` listed in `[http] trustedOrigins` passes; a request with **`Sec-Fetch-Site`** passes only if it says `same-origin` or `none` (the address bar or a bookmark); one with neither header passes, since it didn't come from a browser (a webhook, `curl`); otherwise **`Origin`'s host and port must be the request's `host`**. A refusal is logged as a `warning` with the method, path and the header that failed: `refused a cross-origin request: POST /entries (sec-fetch-site: cross-site)`.
- **`Routes.create(Context, checkOrigin = false)`** turns the check off for a whole table, for an API called with a token rather than cookies. There is no switch per route: a caller that isn't a browser already passes.
- **`request.checkOrigin()`** is the check itself, a `Result<void, Forbidden>`, for an app that dispatches by hand: `try request.checkOrigin();`. It's written in Skate over the request's headers.

## The client's address {#client-address}

**`request.clientAddress`** is who sent the request, an `IpAddress` (see [*IP addresses*](network.md#ip-addresses)), for a rate limit, a lockout or a "signed in from" line. Behind a reverse proxy the peer that connected is the proxy, and the client is in a header the proxy adds; but a client can write that header too, and reading it unchecked (the leftmost `X-Forwarded-For`) lets anyone choose their own address. So **no header is read unless `skate.toml` names the proxies**:

- **By default the client is the peer**, and `X-Forwarded-For`, `Forwarded` and `X-Forwarded-Proto` are ignored, whoever sends them. The first one the server ignores is logged once per start, at `warning`, naming the peer and the lines that would trust it: ``ignored `x-forwarded-for` from 127.0.0.1, which isn't a trusted proxy, so the client is 127.0.0.1; if that's your proxy, write `trustedProxies = ['127.0.0.1']` and `forwardedHeader = 'x-forwarded-for'` under `[profiles.production.http]` (said once)``. It's how you find out why every visitor is `127.0.0.1`.
- **From a trusted peer, the header is read from the right**: each proxy appends the address it saw, so the server skips every address that is itself a trusted proxy and takes the first that isn't. With `trustedProxies = ['127.0.0.1', '10.0.0.0/8']`, `x-forwarded-for: 6.6.6.6, 203.0.113.9, 10.1.2.3` from nginx on loopback is `203.0.113.9`; `6.6.6.6` is whatever the client wrote. Repeated header lines are one list, in order. An entry that isn't a bare address (`for=` may be quoted, bracketed and carry a port: `for="[2001:db8::17]:4711"`), `unknown`, or a header that isn't there leaves the peer; when every entry is a proxy, the leftmost is the client. A peer that isn't in the list gets nothing read, whatever it sends.
- **The scheme comes with it.** The server speaks plain HTTP (a proxy terminates TLS), so `request.url.scheme` is `'http'` unless a trusted proxy says otherwise: `x-forwarded-proto: https` (its last value, which the connecting proxy wrote) or the client's element's `proto=https` with `forwardedHeader = 'forwarded'` make it `'https'`, and the port `host` leaves out is then 443. The same header from anyone else changes nothing. A `Secure` cookie or a link in a mail can then rely on `url`.
- **A Unix socket has no address**, so over one `clientAddress` is `null` unless `'unix'` is trusted and the proxy names a client; it's `null` too when that trusted proxy sends no header. It's never a made-up address such as `127.0.0.1`: one that looks real would be counted as a real client, every visitor as one.
- **A mapped peer is read as IPv4**: a dual-stack socket (`address = '[::]:8080'`) reports an IPv4 client as `::ffff:192.0.2.1`, and the server unmaps it to `192.0.2.1`, for `clientAddress` and for matching `trustedProxies`, as it does an address in the header. An `IpAddress` you parse stays as written ([*IP addresses*](network.md#ip-addresses)).
- **In a test**, `Request.create('GET', '/', clientAddress = IpAddress.parse('203.0.113.9') ?? panic('an address'))` gives the request the address the server would have worked out; by default it's `null`, and a forwarding header in the request is only a header. A WebSocket's `socket.request` and an event stream's request carry it, as the handshake's did.
- **Not in the request log**: the address is personal data, and a proxy in front logs it where it means something.

## Calling other services {#http-client}

<!-- fragment: lines from different places in an app -->
```sk8
import @skate.http [Headers, HttpClient, Request, StatusError];

constant stripe = HttpClient.configure(
    'https://api.stripe.com',
    Headers({ authorization: `Bearer {secrets.stripeKey}` }),
) ?? panic('the Stripe client');

constant reply = try stripe.send(Request.create('POST', '/v1/charges').setForm(Charge, charge));
constant made = try reply.decodeJson(Charge);
```

- **A client is for one destination**: a scheme, a host and a port, with no path. `HttpClient.configure(destination, headers, timeout, retries, redirects, maxResponseBytes)` holds what belongs to that service, its key included, so the key can only go there whatever a request's path says. Configuring does no I/O; connections are made by the first `send` and kept for the next.
- **A request to send is a `Request`**, built as a test builds one: `Request.create(method, path, query, headers, body, params)`. **The path is a URL Pattern, as a route's is, filled from `params`** with each value escaped for its segment: `Request.create('POST', '/v1/payment_intents/:id/capture', params = { id: intent.id })`; a literal path's names are checked against `params` by `skate check` (E0691), and a query after `?` passes through. It comes with `setJson`, `setText` and `setForm` (a record as a urlencoded form, nested records as `name[field]`, or as `multipart/form-data` when it holds a `FormFile`) for its body. Its `host` and `cookie` headers are never sent, so a handler's own request passed to `send` can't leak the visitor's cookies; passing it on at all is warned about (L0011), since its other headers and its body are the visitor's too.
- **`client.send(request)` gives a `Result<Response, SendError>`.** A reply from 200 to 299 is the result. Any other is a **`StatusError`**, holding the reply, so its body can still be read (`failed.response.decodeJson(StripeError)`). Couldn't connect, including a certificate that isn't trusted, is a `ConnectError`, and an exchange that broke after connecting (a timeout, a dropped connection, a reply too large) a **`TransferError`**. None of them carries an HTTP status: `answer` gives each a bare 500, since the service that failed isn't the visitor's.
- **`response.decodeJson(Type)`** reads a reply's body as JSON whatever content type it came with, failing with a plain `DecodeError` or `InvalidJson`: the other service's mistakes, not the visitor's 400.
- **Timeouts are a `Duration`, 10 seconds by default**, for the whole exchange, and never past the request's own deadline: an outbound call can't outlive the request it serves.
- **Retries and redirects are off by default.** `retries` tries again after a failed connection, and after a timeout or a 429, 502, 503 or 504 when the method can be repeated safely (`GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS`) or the request has an `idempotency-key` header. `redirects` follows that many within the destination; one that leads elsewhere is a `StatusError`.
- **A reply over `maxResponseBytes`** (8MB, 8,388,608 bytes, by default, counted after decompression, as `limits.body` counts) is a `TransferError`.
- **The client asks for gzip and undoes it**, the other half of its own request: a decoded reply has no `content-encoding` or `content-length`, so the `Response` describes the body it holds, and a damaged one is a `TransferError`. A reply in a coding it doesn't decode (it doesn't ask for any other) arrives as sent, header included, for `decompress` in `@skate.compression`.
- **TLS is always verified**, against the operating system's trust store, with no way to turn it off. Proxies aren't used, whatever the environment says.
- **Every exchange is logged** with its method, destination, status and duration (`POST https://api.stripe.com 200 312ms`): at `debug` for a 2xx, at `warning` otherwise.
- **Tests never reach the network.** `intercept(client, handler)` from `@skate.test` answers a client's requests with a handler of the test's own, `(request, response) => response`, for the rest of that test, and `readRequests()` lists what was sent, as it was sent: the client's headers added, the URL its destination. Under `skate test` a client that isn't intercepted refuses to send.
