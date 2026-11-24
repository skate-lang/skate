# @skate.http

```sk8
import @skate.http [
    Method,
    Headers,
    Query,
    Url,
    InvalidUrl,
    Message,
    Request,
    SameSite,
    Response,
    HttpError,
    Status,
    UnsupportedMediaType,
    InvalidForm,
    InvalidBody,
    InvalidQuery,
    BadRequest,
    Forbidden,
    NotFound,
    Conflict,
    MethodNotAllowed,
    InvalidJsonBody,
    BodyFormat,
    FormFile,
    Route,
    Handler,
    Routes,
    HttpClient,
    SendError,
    TransferError,
    StatusError,
    WebSocket,
    Closed,
    WebSocketClosed,
    UpgradeRequired,
    CloseCode,
    WebSocketHandler,
    EventStream,
    EventStreamClosed,
    EventStreamHandler,
    ConnectionGroups,
    Application,
];
```

Requests and responses for web mode: the app the server serves, the
routes that answer its requests, WebSockets and event streams that
stay open after the request that opened them, and requests to other
services. `import @skate.http [Application, Routes];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`@toString(Url)`](#@toString(Url)) · [`Application`](#Application) · [`Application.create`](#Application.create) · [`BadRequest`](#BadRequest) · [`BodyFormat`](#BodyFormat) · [`CloseCode`](#CloseCode) · [`CloseCode.abnormal`](#CloseCode.abnormal) · [`CloseCode.goingAway`](#CloseCode.goingAway) · [`CloseCode.internalError`](#CloseCode.internalError) · [`CloseCode.messageTooBig`](#CloseCode.messageTooBig) · [`CloseCode.noStatus`](#CloseCode.noStatus) · [`CloseCode.normal`](#CloseCode.normal) · [`CloseCode.policyViolation`](#CloseCode.policyViolation) · [`CloseCode.serviceRestart`](#CloseCode.serviceRestart) · [`CloseCode.tryAgainLater`](#CloseCode.tryAgainLater) · [`CloseCode.unauthorized`](#CloseCode.unauthorized) · [`CloseCode.unsupportedData`](#CloseCode.unsupportedData) · [`Closed`](#Closed) · [`Conflict`](#Conflict) · [`ConnectionGroups`](#ConnectionGroups) · [`ConnectionGroups.create`](#ConnectionGroups.create) · [`EventStream`](#EventStream) · [`EventStreamClosed`](#EventStreamClosed) · [`EventStreamHandler`](#EventStreamHandler) · [`EventStreamHandler.create`](#EventStreamHandler.create) · [`Forbidden`](#Forbidden) · [`FormFile`](#FormFile) · [`Handler`](#Handler) · [`Headers`](#Headers) · [`HttpClient`](#HttpClient) · [`HttpClient.configure`](#HttpClient.configure) · [`HttpError`](#HttpError) · [`InvalidBody`](#InvalidBody) · [`InvalidForm`](#InvalidForm) · [`InvalidJsonBody`](#InvalidJsonBody) · [`InvalidQuery`](#InvalidQuery) · [`InvalidUrl`](#InvalidUrl) · [`Message`](#Message) · [`Method`](#Method) · [`MethodNotAllowed`](#MethodNotAllowed) · [`NotFound`](#NotFound) · [`Query`](#Query) · [`Request`](#Request) · [`Request.create`](#Request.create) · [`Response`](#Response) · [`Route`](#Route) · [`Route.create`](#Route.create) · [`Routes`](#Routes) · [`Routes.create`](#Routes.create) · [`SameSite`](#SameSite) · [`SendError`](#SendError) · [`Status`](#Status) · [`Status.accepted`](#Status.accepted) · [`Status.badGateway`](#Status.badGateway) · [`Status.badRequest`](#Status.badRequest) · [`Status.conflict`](#Status.conflict) · [`Status.contentTooLarge`](#Status.contentTooLarge) · [`Status.continue`](#Status.continue) · [`Status.created`](#Status.created) · [`Status.expectationFailed`](#Status.expectationFailed) · [`Status.forbidden`](#Status.forbidden) · [`Status.found`](#Status.found) · [`Status.gatewayTimeout`](#Status.gatewayTimeout) · [`Status.gone`](#Status.gone) · [`Status.httpVersionNotSupported`](#Status.httpVersionNotSupported) · [`Status.internalServerError`](#Status.internalServerError) · [`Status.lengthRequired`](#Status.lengthRequired) · [`Status.methodNotAllowed`](#Status.methodNotAllowed) · [`Status.misdirectedRequest`](#Status.misdirectedRequest) · [`Status.movedPermanently`](#Status.movedPermanently) · [`Status.multipleChoices`](#Status.multipleChoices) · [`Status.noContent`](#Status.noContent) · [`Status.nonAuthoritativeInformation`](#Status.nonAuthoritativeInformation) · [`Status.notAcceptable`](#Status.notAcceptable) · [`Status.notFound`](#Status.notFound) · [`Status.notImplemented`](#Status.notImplemented) · [`Status.notModified`](#Status.notModified) · [`Status.ok`](#Status.ok) · [`Status.partialContent`](#Status.partialContent) · [`Status.paymentRequired`](#Status.paymentRequired) · [`Status.permanentRedirect`](#Status.permanentRedirect) · [`Status.preconditionFailed`](#Status.preconditionFailed) · [`Status.proxyAuthenticationRequired`](#Status.proxyAuthenticationRequired) · [`Status.rangeNotSatisfiable`](#Status.rangeNotSatisfiable) · [`Status.requestTimeout`](#Status.requestTimeout) · [`Status.resetContent`](#Status.resetContent) · [`Status.seeOther`](#Status.seeOther) · [`Status.serviceUnavailable`](#Status.serviceUnavailable) · [`Status.switchingProtocols`](#Status.switchingProtocols) · [`Status.temporaryRedirect`](#Status.temporaryRedirect) · [`Status.tooManyRequests`](#Status.tooManyRequests) · [`Status.unauthorized`](#Status.unauthorized) · [`Status.unprocessableContent`](#Status.unprocessableContent) · [`Status.unsupportedMediaType`](#Status.unsupportedMediaType) · [`Status.upgradeRequired`](#Status.upgradeRequired) · [`Status.uriTooLong`](#Status.uriTooLong) · [`StatusError`](#StatusError) · [`TransferError`](#TransferError) · [`UnsupportedMediaType`](#UnsupportedMediaType) · [`UpgradeRequired`](#UpgradeRequired) · [`Url`](#Url) · [`Url.decodeComponent`](#Url.decodeComponent) · [`Url.encodeComponent`](#Url.encodeComponent) · [`Url.parse`](#Url.parse) · [`WebSocket`](#WebSocket) · [`WebSocketClosed`](#WebSocketClosed) · [`WebSocketHandler`](#WebSocketHandler) · [`WebSocketHandler.create`](#WebSocketHandler.create) · [`add` (ConnectionGroups)](#ConnectionGroups.add) · [`add` (Routes)](#Routes.add) · [`addFile`](#Routes.addFile) · [`addHeader`](#Message.addHeader) · [`addRoutes`](#Routes.addRoutes) · [`addStep`](#Routes.addStep) · [`answer`](#Response.answer) · [`checkOrigin`](#Request.checkOrigin) · [`close` (ConnectionGroups)](#ConnectionGroups.close) · [`close` (EventStream)](#EventStream.close) · [`close` (WebSocket)](#WebSocket.close) · [`closeAll`](#ConnectionGroups.closeAll) · [`count`](#ConnectionGroups.count) · [`decode`](#Query.decode) · [`decodeForm`](#Request.decodeForm) · [`decodeJson` (Request)](#Request.decodeJson) · [`decodeJson` (Response)](#Response.decodeJson) · [`dispatch`](#Routes.dispatch) · [`fill`](#Route.fill) · [`get` (Headers)](#Headers.get) · [`get` (Query)](#Query.get) · [`getAll` (Headers)](#Headers.getAll) · [`getAll` (Query)](#Query.getAll) · [`has` (Headers)](#Headers.has) · [`has` (Query)](#Query.has) · [`id` (EventStream)](#EventStream.id) · [`id` (WebSocket)](#WebSocket.id) · [`keys` (Headers)](#Headers.keys) · [`keys` (Query)](#Query.keys) · [`match`](#Route.match) · [`protocol`](#WebSocket.protocol) · [`redirect`](#Response.redirect) · [`remove`](#ConnectionGroups.remove) · [`removeCookie`](#Response.removeCookie) · [`removeHeader`](#Message.removeHeader) · [`request` (EventStream)](#EventStream.request) · [`request` (WebSocket)](#WebSocket.request) · [`send`](#HttpClient.send) · [`sendBytes`](#WebSocket.sendBytes) · [`sendJson` (ConnectionGroups)](#ConnectionGroups.sendJson) · [`sendJson` (EventStream)](#EventStream.sendJson) · [`sendJson` (WebSocket)](#WebSocket.sendJson) · [`sendText` (ConnectionGroups)](#ConnectionGroups.sendText) · [`sendText` (EventStream)](#EventStream.sendText) · [`sendText` (WebSocket)](#WebSocket.sendText) · [`setBody`](#Response.setBody) · [`setCookie`](#Response.setCookie) · [`setEventStream`](#Response.setEventStream) · [`setForm`](#Message.setForm) · [`setHeader`](#Message.setHeader) · [`setHtml`](#Response.setHtml) · [`setJson`](#Message.setJson) · [`setStatus`](#Response.setStatus) · [`setText`](#Message.setText) · [`upgrade`](#Response.upgrade)

Requests share nothing, and web mode is fully synchronous.

## Recipes {#recipes}

#### An app {#app}

```sk8
// src/index.sk8, the entrypoint
import @skate.sql [sql, Database];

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

- **The entrypoint exports `app`, an [`Application`](#Application)**, and that's what
  the server serves: `export constant app = Application.create(context
  = context, onRequest = respond, onStart = prepare);`. It's a plain
  record, built by [`Application.create`](#Application.create), which says what the server
  does with it; only the server's reading of it is native. Settings
  stay in `skate.toml`: the app holds no address, worker count or
  limit.
- **The response is handed to `onRequest` and returned by it.** The
  seed response carries the project's defaults, among them
  **`X-Content-Type-Options: nosniff`**, so a browser takes the
  `content-type` it's given rather than guessing one from the body (a
  handler can remove it like any header; the server's own answers, a
  413 or a 500, carry it too). The helpers derive a new response from
  the one held, rather than construct one, so the seed can't be stepped
  around: [`Response.setHtml`](#Response.setHtml), [`Message.setJson`](#Message.setJson) (written as the type
  given, [*Records*](../language/records.md)), [`Message.setText`](#Message.setText),
  [`Response.setBody`](#Response.setBody), [`Response.setStatus`](#Response.setStatus) and [`Response.redirect`](#Response.redirect), and
  for headers [`Message.setHeader`](#Message.setHeader), [`Message.addHeader`](#Message.addHeader) and
  [`Message.removeHeader`](#Message.removeHeader). Each gives back the type it was called on, so
  they chain.
- **There is no `send`:** returning the response is what makes
  exactly one response per request a matter of the type rather than of
  the paths through the code. **`onRequest` returns a `Response`, never
  a `Result`**: the functions it calls can return a `Result`, and it
  answers the failure (`respond(context, request, response).catch((error)
  => ok(response.answer(error)))`).

#### Requests and their bodies {#bodies}

- **[`Request`](#Request) and [`Response`](#Response) share a [`Message`](#Message)**, `{ headers: Headers,
  body: bytes }`, so reading a body is declared once, and a function
  that needs no more than those two takes a `Message` and is given
  either. A `Request` adds its [`Method`](#Method), its [`Url`](#Url), who sent it
  ([The client's address](#client-address)) and the values its route
  matched; a `Response` adds `status`.
- **[`Headers`](#Headers) and [`Query`](#Query) are read-only multi-maps**, read with `get`
  (the first value), `getAll` (every one), `has` and `keys`, because a
  header may repeat and `set-cookie` must. There is no `[ ]`: indexing
  would quietly give the first of several. Both are written from a
  record, as a `Map` is: `Headers({ 'content-type': 'application/json' })`.
- **A body is `bytes`**, so a generated image or PDF is as expressible
  as a page, and text is read from it with `string(message.body)`,
  which returns a `Result` because bytes needn't be UTF-8.
  [`Request.decodeJson`](#Request.decodeJson) reads a JSON body and [`Request.decodeForm`](#Request.decodeForm) a
  form, urlencoded or `multipart/form-data` (which a form with a file
  input sends), each value read into its field's type the way
  `Json.decode` reads text into one.
- **Their failures are the client's mistakes, each with a status:**
  a body that doesn't say it's what was asked for, or that was sent
  compressed, is an [`UnsupportedMediaType`](#UnsupportedMediaType) (415); a form that can't be
  read as its content type says is an [`InvalidForm`](#InvalidForm) (400), and text
  that isn't JSON an [`InvalidJsonBody`](#InvalidJsonBody) (400); a body that is read but
  doesn't fit the type is an [`InvalidBody`](#InvalidBody) (422), a `DecodeError` and
  an [`HttpError`](#HttpError) at once, with every issue at a JSON Pointer into the
  body, forms included (`/name`). A plain `DecodeError` or
  `InvalidJson` carries no status, because the same text in a database
  row, a file or another service's reply is the server's to explain,
  not the client's: [`Response.answer`](#Response.answer) sends a bare 500 for it. These
  readers are on `Request` only, since their failures are the
  client's.
- **A reader never decompresses a body out of sight**, since a few
  kilobytes can decompress to gigabytes: an app that accepts compressed
  bodies calls `decompress` by name with its own limit (see
  [*Compression*](compression.md#compression)).

#### Receiving a file {#uploads}

A file sent in a form is a [`FormFile`](#FormFile) field of the type
[`Request.decodeForm`](#Request.decodeForm) reads. **It's held in memory, within the
profile's `limits.body`**, which the server enforces before the app
runs (413). Its name and type are what the visitor's browser said, so
**store an upload under a name the app makes, and learn what it is
from its `contents`**:

```sk8
import @skate.image [Image];
import @skate.io [FileWriter];

type NewAvatar = { caption: string, picture: FormFile };

constant saveAvatar = (request: Request, response: Response): Result<Response, Error> => {
    constant form = try request.decodeForm(NewAvatar);
    // Never trust `clientName` or `clientType`: the bytes say what it is.
    constant image = try Image.parse(form.picture.contents);
    // A name the app makes, which `'create'` refuses to write over.
    constant name = `{bytes.generateRandom(16).toHex()}.png`;
    constant file = try FileWriter.open(`uploads/{name}`, 'create');
    defer file.close();
    try file.write(image.toPng());
    try file.flush();
    return ok(response.redirect(`/avatars/{name}`));
};
```

Its size is a rule like any other: `.require('/picture', (form) =>
form.picture.contents.length <= 2_000_000, 'is over 2 MB')`.
[`Message.setForm`](#Message.setForm) writes `multipart/form-data` when its record holds a
`FormFile`, so a test builds an upload with `Request.create('POST',
'/avatar').setForm(NewAvatar, NewAvatar({ caption: 'x', picture:
FormFile({ … }) }))`. Streaming a big upload to disk, with a body limit
per route, is **(later)**.

#### Refusals and errors {#refusals}

- **Refusals named after their status:** [`BadRequest`](#BadRequest) (400),
  [`Forbidden`](#Forbidden) (403), [`NotFound`](#NotFound) (404) and [`Conflict`](#Conflict) (409), each with
  one field, `reason`, which is its message: ``fail NotFound({ reason:
  `no entry {id}` })``. Extending one keeps its status and its message
  (`type MissingEntry extends NotFound = { id: integer }`); an error
  with a message of its own extends [`HttpError`](#HttpError).
- **Status codes have names** as associated constants on [`Status`](#Status):
  `response.setStatus(Status.notImplemented)`; they're plain
  `integer`s (every standard code, named after its RFC 9110 reason
  phrase).
- **Errors become responses** through [`Response.answer`](#Response.answer): an
  `HttpError` with its status and its message, anything else as a bare
  500, as text or as RFC 9457 problem details.

#### Routing {#routing}

A [`Routes`](#Routes) table, `Routes.create(Context).add('GET', '/entries/:id',
handleEntry)…`, holds a method, a pattern and a handler per route, and
`pages.dispatch(context, request, response)` runs the handler of the
route that takes the request.

- **Patterns are URL Pattern syntax**, for the path: `:id`,
  `:id(\\d+)` (a constraint, a regular expression with `\d` as
  `[0-9]`), `*`, `{/:slug}?`, `:tag+`, `:tag*`.
- **The parameters' type is the handler's**: `handleEntry`'s `request:
  Request<{ id: integer }>` makes `:id` an `integer`, read into
  `request.params`. Patterns and their names are checked against the
  handler's type when the program is checked (E0690, E0691). A
  repeated parameter fills an array, and an optional one that matches
  nothing is left out, so its field needs a default (`slug: string |
  null = null`, or `page: integer = 1`).
- **The most specific route wins, whatever order they were added
  in**: a literal segment beats a parameter, a parameter beats a
  wildcard, and a route whose values don't fit its types
  (`/entries/abc`, or `042`, since a path's integers have one spelling)
  doesn't take the request, so a less specific one may. Matching
  splits the raw path into segments before decoding each, so `%2F`
  stays inside its segment.
- **Two routes for one method that a path could match with neither
  more specific conflict**, two parameters of different kinds at one
  position included. A table the checker can read (a chain of `add`,
  `addFile`, `addStep` and `addRoutes` from `Routes.create`, each group
  written in place or a top-level constant, here or imported, with
  literal patterns and prefixes) is checked when the program is
  (E0692), and one built another way refuses the route as the program
  loads.
- **[`Routes.dispatch`](#Routes.dispatch) fails with [`NotFound`](#NotFound)**, or with
  [`MethodNotAllowed`](#MethodNotAllowed) (405) when a route has the path for other
  methods, and refuses a cross-origin request that changes something
  once a route has taken it ([Cross-origin requests](#cross-origin)).
  A `GET` route answers `HEAD`, and the server sends `HEAD` no body.
- **A route on its own** is a [`Route`](#Route), for building links and for an
  app that dispatches by hand. A helper that takes any matched request
  takes a `Message` (headers and body) or is generic,
  `Request<$Params>`. [`Handler`](#Handler) names a handler's type.
- The checker reads a table's routes with their steps, the way the
  conflict check does, for a listing of each route and its steps
  (`GET /account  requireUser → handleAccount`); the `skate routes`
  command that prints it is **(later)**.

#### Steps {#steps}

Code that runs around handlers (signing in, timing, catching a
failure) is a **step**: a handler with a fourth parameter, `next`, the
handler it hands on: `(context: Context, request: Request, response:
Response, next: Handler<UserContext>): Result<Response, Error>`. It
**stops the request** by returning or failing without calling `next`,
**runs code after the handler** after the call, and **catches its
failure** with `.catch` on what `next` returned. It's a plain
function, tested by calling it with a `next` of its own; the standard
library exports no type for it.

- **[`Routes.addStep`](#Routes.addStep) runs the step around the routes added after it,
  and only those**, steps in the order they're written: in
  `Routes.create(Context).add('GET', '/', handleHome).addStep(timed).addStep(requireUser).add('GET',
  '/account', handleAccount)`, `/` runs no step, and `/account` runs
  `timed`, then `requireUser`, then the handler. Each route keeps the
  steps above it, composed once, as the table is built, so a step
  costs a call per request and nothing more.
- **A step changes the context by building one the app declares**:
  `type UserContext extends Context = { user: User };`, then
  `next(UserContext({ ...context, user }), request, response)`; with
  `extends`, a handler written for a `Context` still takes one. A check
  that adds no field still makes a type of its own (`type AdminContext
  extends UserContext = {};`, `next(AdminContext({ ...context }), …)`),
  and since records are nominal only that step makes one.
- **The table carries both contexts, `Routes<$Given, $Inner>`**: what
  `dispatch` is given, and what a route added now receives.
  `Routes.create(Context)` is a `Routes<Context, Context>`
  (`Routes<Context>` for short, since `$Inner` defaults to `$Given`),
  `addStep` turns `$Inner` into the context the step's `next` takes,
  and `add` checks each handler against `$Inner`. So **a handler that
  takes a `UserContext` can only be added below the step that makes
  one**: anywhere else is E0728, which names the steps in scope that
  make it, in the order to add them; the same goes for a step given a
  context it doesn't take.
- Nothing requires steps to come before routes; a step that keeps its
  type (`timed`) written below some routes simply doesn't cover them.
  A step generic in its context, `(context: $Context, …, next:
  Handler<$Context>)`, hands on whatever it's given; one written for a
  `Context` hands on a `Context`, and E0728 says so below it.
- **The handler's `params` are its route's**, matched before any step
  ran, whatever request a step hands on.
- **A request no route takes runs no step**: it goes straight to
  `NotFound` or `MethodNotAllowed`, so a 404 costs no session read.
  Code for every request, matched or not (security headers on a 404,
  timing, rate limits, a CORS preflight), goes in `onRequest` around
  `dispatch`.
- **WebSocket and event-stream routes are `GET` routes**, so their
  steps run around the handshake and the handler passes the context
  they made to `upgrade` or `setEventStream`; steps don't run for a
  connection's events, and a session's `guard` is still the handler's
  to call.

#### Groups of routes {#route-groups}

[`Routes.addRoutes`](#Routes.addRoutes) adds every route of another table, each inside the
group's own steps and then the steps above `addRoutes`, under a
prefix: `routes.addRoutes(group, prefix = '/admin')`.

- The routes are **flattened into the one table**, so the most
  specific still wins and two that conflict are refused (E0692) across
  groups as within one. `group` is made for exactly the context the
  steps above `addRoutes` hand on (E0728 otherwise).
- **The prefix is fixed segments**, starting with `/` and not ending
  with one; leave it out for a group that shares steps but no path. A
  parameter, a wildcard or a group in a prefix is E0765, since a
  route's parameters are checked where it's added: write `:org` in each
  route's own pattern instead. Groups nest, their prefixes joining.
- **A group's routes keep its `checkOrigin`**, so `Routes.create(Context,
  checkOrigin = false)` for webhooks stays unchecked inside a table that
  checks.

#### Cookies {#cookies}

`request.cookies` ([`Request`](#Request)) reads the cookies a request carries,
[`Response.setCookie`](#Response.setCookie) sets one and [`Response.removeCookie`](#Response.removeCookie) tells the
browser to forget one. **The defaults are the secure ones and are
switched off by name**, and a combination browsers drop without a word
panics with the rule. Both are written in Skate over `headers` and
`addHeader`, and [`Url.encodeComponent`](#Url.encodeComponent) and [`Url.decodeComponent`](#Url.decodeComponent) are
the percent-encoding they use. A session, kept on the server under a
cookie, is [`@skate.session.SessionStore`](session.md#SessionStore)'s.

#### WebSockets {#websockets}

**A WebSocket (RFC 6455) is accepted by an ordinary `GET` handler,
and then held by the server on its own threads, with no worker
waiting on it.** Each thing that happens to the connection (it opened,
a message arrived, it closed) is a short, ordinary run of its own,
under the request limits, calling one of its handler's functions with
the context and the state the connection keeps. The state a function
returns is the one the next is given.

```sk8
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

- **[`Response.upgrade`](#Response.upgrade) accepts one**, and there's no
  `Routes.addWebSocket`: the route is an ordinary `GET`. Its handler is
  a [`WebSocketHandler`](#WebSocketHandler), a plain record of functions.
- **One connection's runs happen one at a time, in order**: `onOpen`,
  each message as it arrived, then `onClose`. Different connections'
  run side by side, on any worker.
- **The state is the connection's own memory**: which room it's in, a
  counter, how far a protocol has got. It's any `Data` (a function or a
  `Database` is refused, E0416; handles belong in the context), `{}`
  when `upgrade` is given none, frozen between runs, and gone when the
  connection ends. It's never the visitor, which is the session, read
  live in any run with `context.sessions.read(socket.request)`. **A
  state over `websockets.state`** (16KB by default, counted as a
  `Shared` value's copy is) fails the run that returned it.
- **`context`, `state` and the request are kept with the connection,
  frozen**, as a timer's context is: a context holding something only
  the accepting run can use, such as a `Lock` it holds, panics in
  `upgrade`, naming where it is (`context.guard`).
- **Sending queues a message and returns at once**
  ([`WebSocket.sendText`](#WebSocket.sendText), [`WebSocket.sendJson`](#WebSocket.sendJson), [`WebSocket.sendBytes`](#WebSocket.sendBytes)):
  sending never waits for the client, and messages of both kinds arrive
  in the order they were sent. **One verb per kind**, as `setText` and
  `setBody` are, since a function can't take `string | bytes`: there's
  no bare `send`, and `bytes` given to `sendText` (or text to
  `sendBytes`) is a type error that suggests the other. There's no
  `bufferedAmount`, and no `binaryType`: Skate has one `bytes`.
  **`websockets.message` applies to binary messages as to text** (over
  it: 1009, checked as the pieces arrive), and a message of either kind
  counts against its run's `[limits] memory`, as a value the run made
  would. A group sends text only ([`ConnectionGroups.sendText`](#ConnectionGroups.sendText),
  [`ConnectionGroups.sendJson`](#ConnectionGroups.sendJson)): a binary message goes to one socket.
- **A connection that lasts as long as its session** is the handler
  wrapped by [`@skate.session.SessionStore.guard`](session.md#SessionStore.guard), where the connection
  is accepted: ending the session closes it with 3000
  (`CloseCode.unauthorized`), and while it's open the session doesn't
  go idle. An event changes the session with
  [`@skate.session.SessionStore.updateExisting`](session.md#SessionStore.updateExisting), given `socket.request`.
- **A function that fails** (returns an error, panics, runs out of time
  or memory) or returns a state over `websockets.state` is logged at
  `error` with its trace, under the handshake's reference, and the
  connection is closed with 1011 (internal error); `onClose` still
  runs, with the last state that was returned. The server logs each
  close it chose itself, with the reason: `GET /socket closed 1011
  after 4s: an event's run failed`.
- **A reload closes the old version's connections with 1012, a
  shutdown every connection with 1001**, each after its run in flight,
  and `onClose` runs either way, on the version that accepted the
  connection (see [*Reloading*](../tools/reloading.md)): a client
  reconnects on either, to the version serving then. Nothing moves a
  connection to the new version. A connection's log lines all carry
  its handshake's reference (see [*The log*](../tools/log.md)).
- **Testing one:** `connectWebSocket(app, request)` from `@skate.test`
  sends `request` to the app as a handshake, adding the handshake's
  headers (give it `origin` and `host` to test the check), and returns
  a `WebSocketClient`: `client.response` is what the app answered (the
  101, or the refusal), and if it upgraded, the connection is open and
  `onOpen` has run. `client.sendText(text)` runs `onTextMessage` there
  and then, as a run of its own, so `client.received`, every text
  message the server sent so far, has its answer on the next line;
  `client.sendBytes(data)` runs `onBinaryMessage` the same way, and
  `client.receivedBytes` is every binary message, as `bytes` (two
  lists, since one of text and bytes together can't be typed);
  `client.close(code, reason)` closes from the client's side, running
  `onClose`; `client.closed` is how it ended, by either side, or
  `null`. There's no network, no server and no waiting. The profile's
  `[websockets]` limits apply with the server's codes (1009 for a
  message over `message`, 1011 for a state over `state`, 1013 past
  `buffer`), and a failure is logged as the server logs it, for
  `readLog()` to read. A handler's functions are also just functions,
  which a test can call with a context of its own.

#### Groups of connections {#connection-groups}

**[`ConnectionGroups`](#ConnectionGroups) sends one message to many connections, with no
run per connection.** A group is a name and the open connections in
it: a group per user (`user:{id}`) is how one user's tabs are reached,
a group per page how everyone watching it is. Sending to a group
appends the message to each member's queue on the sending run's
thread, and the server's own threads write it, so sending to ten
thousand connections is ten thousand appends, not ten thousand runs.

```sk8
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

- **Groups are kept in this process's memory**: no I/O, so nothing
  here can fail or returns a `Result`, and nothing is shared with
  another process (the browsers connected to other processes are
  reached through a channel, by a `Broadcast`:
  [*Broadcasting*](broadcast.md#broadcasting)). **Make them at the top
  level and pass them in the context**, so a request's handler, a
  timer and a connection's own functions all reach the same groups;
  ones made while a request, a timer or a connection's event runs go
  when it's done, and using them after panics. Two `ConnectionGroups` share no names, so two
  libraries can't collide on one and a test's are its own. **Each
  version of the program has its own**, as it has its own top-level
  values: after a reload, the new version's code sends to the new
  version's groups, and the connections the old version accepted stay
  in the old one's.
- **Only the server's code adds a connection to a group**: a client
  can't name a group and listen; it asks, and a handler decides.
- **Every member sees one order**, and a sender that's a member gets
  its own message. A handler that adds its connection, then reads the
  current state and sends it, may send an update the state already
  holds, but can't miss one.
- **A connection leaves every group it's in when it closes**, however
  it closed, so a group holds only open connections and a send after a
  member closed reaches the others. A count across processes is the
  program's to keep, in a store.
- **An event stream is a member like a WebSocket**
  ([Event streams](#event-streams)): `add` and `remove` take either,
  one group may hold both, a send reaches both with no run, and `close`
  and `closeAll` end a stream (a stream has no code, so the code and
  reason are a WebSocket's only).
- **Testing:** a `WebSocketClient` reads what was sent to it, by its
  own connection's functions or by a group, when the test next uses it
  (`received`, `closed`, `sendText`, `close`), and a close a group sent
  closes it then, running `onClose`. So a client the test doesn't use
  isn't reading, and falls behind as a slow one would. The test's own
  code can send to a group, and call `app.onRequest(…)` to send from a
  request.

#### Event streams {#event-streams}

**An event stream (server-sent events) is a WebSocket with nothing
coming in**: a `text/event-stream` response the server keeps open on
its own threads, with no worker waiting on it, sending what the
program sends to it. A browser reads one with `new EventSource(url)`
and nothing else, reconnecting by itself when the stream ends, so it's
the simplest way to push to a page: a progress bar, a feed, a count.
Its handler hears that it opened and that it closed, each a short run
of its own, and a group feeds it as it feeds a WebSocket.

```sk8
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

- **[`Response.setEventStream`](#Response.setEventStream) answers with one**, and its handler is an
  [`EventStreamHandler`](#EventStreamHandler). The route's handler is an ordinary request that
  returns, so no worker is held and `[limits] time` needs no exception.
  Refusing is the handler failing, as anywhere.
- **The state** is any `Data`, `{}` when `setEventStream` is given
  none, kept frozen with the context and the request, and held to
  **`websockets.state`**, the same cap as a WebSocket's (a function or
  a `Database` in it is refused, E0416; a context holding a held `Lock`
  panics, naming where it is).
- **The server writes each message as one event**: a `data:` line for
  each line of the text and a blank line, so the browser's `onmessage`
  gets the text whole, line breaks and all (each written as `\n`, an
  empty last line kept).
- **The server does the rest of the format**: first a `retry:` of one
  to five seconds, different for each stream, so that browsers
  reconnecting after a reload don't all come back in the same instant;
  and when nothing has been written for `eventStreams.ping` (30
  seconds), a comment line, which the browser ignores, so a proxy
  doesn't close the stream as idle, and a client that went quietly is
  found. **No `id:` and no replay**: nothing is stored, so a browser's
  `Last-Event-ID` would have nothing to resume from; an app that sends
  a catch-up does it in `onOpen`, reading what it needs from
  `stream.request`. An `id` on `sendText` is **(later)**.
- **A browser reconnects to a stream that ended**, after the `retry:`:
  a page that's finished with one closes its `EventSource`.
- **A client that falls more than `eventStreams.buffer` behind**
  (256KB) has its stream ended rather than sent less, and so does one
  that reads nothing for `eventStreams.ping`: its connection is
  dropped, and its `EventSource` reconnects and reads the current
  state. A function that fails, or a state over `websockets.state`, is
  logged at `error` with its trace and the stream is ended; `onClose`
  still runs. The server logs each end it chose itself: `GET
  /imports/7/progress closed after 4s: the client fell more than
  eventStreams.buffer (256KB) behind`. With `log.requests`, a stream
  has a line as it opens (`GET /imports/7/progress 200 2ms`) and one
  as it ends (`GET /imports/7/progress closed after 12m31s: 310 sent`).
- **A reload ends the old version's streams, and a shutdown every
  stream**, as it closes WebSockets: spread evenly over 10 seconds
  after a reload, each after its run in flight, `onClose` running on
  the version that accepted it, and the browser reconnecting to the
  version serving then.
- **Settings:** `[profiles.<name>.eventStreams]` has `maximum = 1024`,
  `buffer = '256KB'` and `ping = '30s'`, each read once as the server
  starts (a reload that changes one is refused). **The open-file check
  at start counts both tables**: `websockets.maximum` and
  `eventStreams.maximum` together, with the requests and the workers,
  against the process's limit (E0735, naming each number and the
  `ulimit -n` or `LimitNOFILE=` line). The startup log gives the worst
  case and the idle figure: `event streams: up to 1024, at most 278MB
  (6MB when idle)`.
- **Origin** needs nothing: a page on another site can't read the
  stream without CORS headers the app would have to add.
- **Testing one:** `connectEventStream(app, request)` from
  `@skate.test` sends `request` to the app and returns an
  `EventStreamClient`: `client.response` is what the app answered, and
  if it answered with a stream, `onOpen` has run. `client.received` is
  the data of every message so far, written in the stream's format and
  read back as a browser reads it; `client.close()` goes, as a closed
  tab does, running `onClose`; `client.closed` says whether the stream
  has ended, from either side. As for a `WebSocketClient`, what a
  group sends is read when the test next uses the client, and
  `[eventStreams] buffer` applies.

#### Cross-origin requests {#cross-origin}

**A `GET` must never change anything.** A browser sends a site's
cookies, the `SameSite=Lax` session cookie included, with a link from
any other site, so a `GET` that deletes, buys or signs out can be
triggered by a page elsewhere (cross-site request forgery). What
changes something is a `POST`, `PUT`, `PATCH` or `DELETE`, and those
are checked.

- **[`Routes.dispatch`](#Routes.dispatch) checks every request a route takes, before its
  handler runs**, with [`Request.checkOrigin`](#Request.checkOrigin), and fails with
  [`Forbidden`](#Forbidden) (403) for one another site's page sent. The route is
  found first, so a path no route has is `NotFound` and one with no
  route for its method `MethodNotAllowed`, as for any request. There is
  no token to put in forms: the check reads the headers browsers send,
  as Go's `CrossOriginProtection` and Rails do.
- **`Routes.create(Context, checkOrigin = false)`** turns the check off
  for a whole table, for an API called with a token rather than
  cookies. There is no switch per route: a caller that isn't a browser
  already passes.
- A WebSocket's handshake is a `GET`, so [`Response.upgrade`](#Response.upgrade) checks its
  `Origin` itself.

#### The client's address {#client-address}

**`request.clientAddress`** ([`Request`](#Request)) is who sent the request, an
`IpAddress` (see [*IP addresses*](network.md#ip-addresses)), for a
rate limit, a lockout or a "signed in from" line. Behind a reverse
proxy the peer that connected is the proxy, and the client is in a
header the proxy adds; but a client can write that header too, and
reading it unchecked (the leftmost `X-Forwarded-For`) lets anyone
choose their own address. So **no header is read unless `skate.toml`
names the proxies**:

- **By default the client is the peer**, and `X-Forwarded-For`,
  `Forwarded` and `X-Forwarded-Proto` are ignored, whoever sends them.
  The first one the server ignores is logged once per start, at
  `warning`, naming the peer and the lines that would trust it:
  ``ignored `x-forwarded-for` from 127.0.0.1, which isn't a trusted
  proxy, so the client is 127.0.0.1; if that's your proxy, write
  `trustedProxies = ['127.0.0.1']` and `forwardedHeader =
  'x-forwarded-for'` under `[profiles.production.http]` (said
  once)``. It's how you find out why every visitor is `127.0.0.1`.
- **From a trusted peer, the header is read from the right**: each
  proxy appends the address it saw, so the server skips every address
  that is itself a trusted proxy and takes the first that isn't. With
  `trustedProxies = ['127.0.0.1', '10.0.0.0/8']`, `x-forwarded-for:
  6.6.6.6, 203.0.113.9, 10.1.2.3` from nginx on loopback is
  `203.0.113.9`; `6.6.6.6` is whatever the client wrote. Repeated
  header lines are one list, in order. An entry that isn't a bare
  address (`for=` may be quoted, bracketed and carry a port:
  `for="[2001:db8::17]:4711"`), `unknown`, or a header that isn't there
  leaves the peer; when every entry is a proxy, the leftmost is the
  client. A peer that isn't in the list gets nothing read, whatever it
  sends.
- **The scheme comes with it.** The server speaks plain HTTP (a proxy
  terminates TLS), so `request.url.scheme` is `'http'` unless a trusted
  proxy says otherwise: `x-forwarded-proto: https` (its last value,
  which the connecting proxy wrote) or the client's element's
  `proto=https` with `forwardedHeader = 'forwarded'` make it `'https'`,
  and the port `host` leaves out is then 443. The same header from
  anyone else changes nothing. A `Secure` cookie or a link in a mail
  can then rely on `url`.
- **A Unix socket has no address**, so over one `clientAddress` is
  `null` unless `'unix'` is trusted and the proxy names a client; it's
  `null` too when that trusted proxy sends no header. It's never a
  made-up address such as `127.0.0.1`: one that looks real would be
  counted as a real client, every visitor as one.
- **A mapped peer is read as IPv4**: a dual-stack socket (`address =
  '[::]:8080'`) reports an IPv4 client as `::ffff:192.0.2.1`, and the
  server unmaps it to `192.0.2.1`, for `clientAddress` and for matching
  `trustedProxies`, as it does an address in the header. An
  `IpAddress` you parse stays as written
  ([*IP addresses*](network.md#ip-addresses)).
- **In a test**, `Request.create('GET', '/', clientAddress =
  IpAddress.parse('203.0.113.9') ?? panic('an address'))` gives the
  request the address the server would have worked out; by default
  it's `null`, and a forwarding header in the request is only a header.
  A WebSocket's `socket.request` and an event stream's request carry
  it, as the handshake's did.
- **Not in the request log**: the address is personal data, and a
  proxy in front logs it where it means something.

#### Calling other services {#http-client}

```sk8
import @skate.process [Environment];

type Keys = { STRIPE_KEY: Secret<string> };
type Charge = { amount: integer, currency: string };

constant keys = Environment.decode(Keys, Environment.read()) ?? panic('STRIPE_KEY is not set');

constant stripe = HttpClient.configure(
    'https://api.stripe.com',
    Headers({ authorization: `Bearer {keys.STRIPE_KEY.reveal()}` }),
) ?? panic('the Stripe client');

constant charge = (amount: integer): Result<Charge, Error> => {
    constant reply = try stripe.send(
        Request.create('POST', '/v1/charges').setForm(Charge, Charge({ amount, currency: 'usd' })),
    );
    return reply.decodeJson(Charge);
};
```

- **A client is for one destination**: a scheme, a host and a port,
  with no path. [`HttpClient.configure`](#HttpClient.configure) holds what belongs to that
  service, its key included, so the key can only go there whatever a
  request's path says.
- **A request to send is a [`Request`](#Request)**, built as a test builds one,
  with [`Request.create`](#Request.create), and given a body with [`Message.setJson`](#Message.setJson),
  [`Message.setText`](#Message.setText) or [`Message.setForm`](#Message.setForm). Its `host` and `cookie`
  headers are never sent, so a handler's own request passed to `send`
  can't leak the visitor's cookies; passing it on at all is warned
  about (L0011), since its other headers and its body are the
  visitor's too.
- **[`HttpClient.send`](#HttpClient.send) gives a `Result<Response, SendError>`**: a reply
  from 200 to 299, or a [`SendError`](#SendError). None of its failures carries an
  HTTP status: `answer` gives each a bare 500, since the service that
  failed isn't the visitor's. [`Response.decodeJson`](#Response.decodeJson) reads a reply's
  body.
- **Timeouts are a `Duration`, 10 seconds by default**, for the whole
  exchange, and never past the request's own deadline: an outbound
  call can't outlive the request it serves. **Retries and redirects
  are off by default.**
- **The client asks for gzip and undoes it**, the other half of its
  own request: a decoded reply has no `content-encoding` or
  `content-length`, so the `Response` describes the body it holds, and
  a damaged one is a `TransferError`. A reply in a coding it doesn't
  decode (it doesn't ask for any other) arrives as sent, header
  included, for `decompress` in `@skate.compression`.
- **TLS is always verified**, against the operating system's trust
  store, with no way to turn it off. Proxies aren't used, whatever the
  environment says.
- **Every exchange is logged** with its method, destination, status
  and duration (`POST https://api.stripe.com 200 312ms`): at `debug`
  for a 2xx, at `warning` otherwise.
- **Tests never reach the network.** `intercept(client, handler)` from
  `@skate.test` answers a client's requests with a handler of the
  test's own, `(request, response) => response`, for the rest of that
  test, and `readRequests()` lists what was sent, as it was sent: the
  client's headers added, the URL its destination. Under `skate test`
  a client that isn't intercepted refuses to send.

## Types {#types}

### Method {#Method}

```sk8
type Method = 'GET' | 'HEAD' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'OPTIONS' | 'QUERY'
```

The methods a request can have: `QUERY` (a `GET` with a body) is
still a draft. The server answers any other method with 501, without
calling `onRequest`, and `request.method == 'POTS'` is an error when
the program is checked.

### Headers {#Headers}

```sk8
type Headers = native
```

A message's header names and values. A name may repeat -- and
`set-cookie` must, since it can't be joined with commas -- so `get`
gives the first value and `getAll` gives every one. Names are lowercase
and matched without case. Headers are read here and changed through
the message they belong to, with [`Message.setHeader`](#Message.setHeader),
[`Message.addHeader`](#Message.addHeader) and [`Message.removeHeader`](#Message.removeHeader), so there is one way to
change one. There is no `[ ]`: indexing would quietly give the first of
several. Headers are written from a record, as a `Map` is:
`Headers({ 'content-type': 'application/json' })`.

#### get {#Headers.get}

```sk8
constant get = (self: Headers, name: string): string | null
```

The first value sent under `name`, or `null` when there is none.

#### getAll {#Headers.getAll}

```sk8
constant getAll = (self: Headers, name: string): string[]
```

Every value sent under `name`, in the order they arrived.

#### has {#Headers.has}

```sk8
constant has = (self: Headers, name: string): boolean
```

Whether anything was sent under `name`.

#### keys {#Headers.keys}

```sk8
property keys = (self: Headers): string[]
```

Every name it holds, lowercase, in the order it first arrived. Named
as a `Map`'s is: headers are keyed, and `get` and `has` already read
like a map's.

### Query {#Query}

```sk8
type Query = native
```

A URL's query parameters. A name may repeat (`?tag=a&tag=b`), so `get`
gives the first value and `getAll` gives every one. **A trailing `[]` is
stripped from a name**, so `?filter[]=a&filter[]=b` and
`?filter=a&filter=b` both give `getAll('filter')` two values. Names are
case-sensitive, unlike header names, which is why this is its own
type. It's written from a record, as a `Map` is: `Query({ tag: 'new' })`.

#### get {#Query.get}

```sk8
constant get = (self: Query, name: string): string | null
```

The first value given for `name`, or `null` when there is none.

#### getAll {#Query.getAll}

```sk8
constant getAll = (self: Query, name: string): string[]
```

Every value given for `name`, in the order they arrived.

#### has {#Query.has}

```sk8
constant has = (self: Query, name: string): boolean
```

Whether anything was given for `name`.

#### keys {#Query.keys}

```sk8
property keys = (self: Query): string[]
```

Every name it holds, in the order it first arrived.

#### decode {#Query.decode}

```sk8
constant decode = (self: Query, $Params: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Params> | null = null): Result<$Params, InvalidQuery>
```

The query read into a `$Params`, as a form is: text read as the
field's type, a name given more than once filling an array field.
Every parameter that doesn't fit is reported at once, up to
`maxIssues`, in an `InvalidQuery` (400) whose issues name the
parameters: `request.url.query.decode(type { page: integer })`.

### Url {#Url}

```sk8
type Url = {
    scheme: string,
    host: string,
    port: integer,
    path: string,
    rawPath: string,
    query: Query = Query({}),
    rawQuery: string = '',
    getter destination: string,
}
```

A request's address, taken apart. `path` is decoded, so a request for
`/caf%C3%A9` has a `path` of `/café` and a `rawPath` of `/caf%C3%A9`.
`path` is for showing: match with a [`Route`](#Route), which splits `rawPath`
into segments before decoding each, so `%2F` stays inside its
segment. The server speaks HTTP without TLS, so `scheme` is `'http'`
unless a trusted proxy says otherwise
([The client's address](#client-address)). Written as text, it's
`scheme://host[:port]path[?query]`.

- `scheme: string`: `'http'` or `'https'`.
- `host: string`: The host.
- `port: integer`: The port, the scheme's own when the URL names none.
- `path: string`: The path, decoded: for showing.
- `rawPath: string`: The path as it arrived, still percent-encoded.
- `query: Query = Query({})`: The query's parameters, decoded.
- `rawQuery: string = ''`: The query as it arrived, still percent-encoded.
- `getter destination: string`: Where the URL leads, without the path: `scheme://host[:port]`, the
  port left out when it's the scheme's own. What
  `HttpClient.configure` takes, and what `[network] destinations` in
  `skate.toml` lists.

#### Url.parse {#Url.parse}

```sk8
constant Url.parse = (text: string): Result<Url, InvalidUrl>
```

`text` read as an absolute `http` or `https` URL, such as a webhook
address a customer gave: `try Url.parse(subscription.webhookUrl)`.
The host is lowercased and the path is `/` when none is given. A user
name or password in it (`https://user:secret@…`) and a fragment
(`#…`) are refused, and so is any other scheme.

#### Url.encodeComponent {#Url.encodeComponent}

```sk8
constant Url.encodeComponent = (text: string): string
```

`text` made safe for one part of a URL, or a cookie's value: RFC
3986's unreserved characters (letters, digits, `-`, `.`, `_`, `~`)
stay, and every other byte of its UTF-8 is written `%XX`. It's what
[`Response.setCookie`](#Response.setCookie) encodes a value with.

#### Url.decodeComponent {#Url.decodeComponent}

```sk8
constant Url.decodeComponent = (text: string): string | null
```

What [`Url.encodeComponent`](#Url.encodeComponent) wrote, read back: `%XX` is a byte. `null`
when an escape is broken or the bytes aren't UTF-8; `+` stays itself.
It's what `request.cookies` decodes a value with.

#### @toString(Url) {#@toString(Url)}

```sk8
constant @toString = (self: Url): string
```

`scheme://host[:port]path[?query]`, as it would be written.

### Message {#Message}

```sk8
type Message = {
    headers: Headers = Headers({}),
    body: bytes = bytes(''),
    getter bodyFormat: BodyFormat | null,
}
```

What a request and a response have in common: the headers and the
body. Reading the body's format and changing a header are declared on
it once, so both have them, and so does a function that needs no more
than this: it takes a `Message` and is given either.

- `headers: Headers = Headers({})`: The headers, read with `get` and changed with [`Message.setHeader`](#Message.setHeader).
- `body: bytes = bytes('')`: The body, as bytes: text is read from it with
  `string(message.body)`, which returns a `Result` because bytes
  needn't be UTF-8.
- `getter bodyFormat: BodyFormat | null`: The format of the body, from the `content-type` the message
  carries, or `null` when it named none or named one neither reader
  handles. Media types are matched without case and ignoring
  parameters, so `Application/JSON` and
  `application/x-www-form-urlencoded; charset=utf-8` are both
  recognised -- which is why this is here rather than written out of
  `headers.get('content-type')` per app.

#### setHeader {#Message.setHeader}

```sk8
constant setHeader = (self: $M extends Message, name: string, value: string): $M
```

A copy with the header `name` set to `value`, in place of any values
it had. It copies rather than changes, which the signature says:
`self`, not `mutable self`.

It gives back the type it was called on, so calls chain and a
`Response` stays a `Response`: `self: $M extends Message` says that
once, for every message type, rather than once per type. So do
[`Message.addHeader`](#Message.addHeader) and [`Message.removeHeader`](#Message.removeHeader).

#### addHeader {#Message.addHeader}

```sk8
constant addHeader = (self: $M extends Message, name: string, value: string): $M
```

A copy with `value` added under the header `name`, after the values it
had: for a header that repeats, such as `set-cookie`.

#### removeHeader {#Message.removeHeader}

```sk8
constant removeHeader = (self: $M extends Message, name: string): $M
```

A copy without the header `name`. The seed response's
`x-content-type-options` can be removed this way, like any header.

#### setJson {#Message.setJson}

```sk8
constant setJson = (self: $M extends Message, $Value: type extends Data, value: $Value): $M
```

`value` written as a `$Value` in JSON, as `Json.encode` writes it,
with `application/json`, on a response or a request to send. A
response keeps its status, as for `setHtml` and `setText`:
set another with `setStatus`,
`response.setStatus(Status.created).setJson(Order, order)`.

#### setText {#Message.setText}

```sk8
constant setText = (self: $M extends Message, content: string): $M
```

`content` as the body, with `text/plain; charset=utf-8`.

#### setForm {#Message.setForm}

```sk8
constant setForm = (self: $M extends Message, $Value: type extends Data, value: $Value): $M
```

`value` written as a `$Value` (its fields, as `Json.encode` writes
them) in a urlencoded form, with
`application/x-www-form-urlencoded`, as payment and sign-in services
take one: `{ amount: 2000, card: { number: '4242…' } }` is
`amount=2000&card[number]=4242…`. An array repeats its name; a `null`
field is left out. `value` must be a record. One that holds a
`FormFile` is written as `multipart/form-data` instead, as a browser
sends an upload, each file a part of its own.

### Request {#Request}

```sk8
type Request<$Params = {}> extends Message = {
    method: Method,
    url: Url,
    params: $Params,
    clientAddress: IpAddress | null = null,
    getter cookies: Map<string, string>,
}
```

A request, with the values its route matched in `params`: a route
`/entries/:id` gives a `Request<{ id: integer }>`, whose
`request.params.id` is an `integer`. A request no route has matched is
plain `Request`, a `Request<{}>`.

`cookies` are the cookies the request carries, by name, values
percent-decoded: `request.cookies['theme'] ?? 'light'`. A browser
sends the most specific first, and of a repeated name the first is
kept. A value that isn't valid percent-encoding is left out.

`clientAddress` is who sent the request: the address that connected,
or, when that is a proxy `skate.toml`'s `trustedProxies` lists, the
client the proxy names in its `forwardedHeader`. A header from any
other peer is ignored, since anyone can write one. `null` when there
is no address to give: over a Unix socket with no trusted proxy, or
for a request made with `Request.create` that gave none
([The client's address](#client-address) has every rule).

- `method: Method`: The method it was sent with.
- `url: Url`: The address it was sent to.
- `params: $Params`: The values its route matched, read into the handler's type.
- `clientAddress: IpAddress | null = null`: Who sent it, or `null` when there's no address to give.
- `getter cookies: Map<string, string>`: The cookies it carries, by name, values percent-decoded.

#### Request.create {#Request.create}

```sk8
constant Request.create = (method: Method, path: string, query: Query = Query({}), headers: Headers = Headers({}), body: bytes = bytes(''), params: $Params extends Data = {}, clientAddress: IpAddress | null = null): Request
```

A request the program builds: to send with an `HttpClient`, or for a
test to call `onRequest` with. `path` is the path as sent, from `/`,
and may carry a query (`'/users?page=2'`), taken apart as the server
takes one apart; `query` adds parameters after it. The path is a URL
Pattern, as a route's is, filled from `params` with each value escaped
for its segment: `Request.create('POST', '/v1/payment_intents/:id/capture',
params = { id: intent.id })`; a literal path's names are checked
against `params` by `skate check` (E0691), and a query after `?`
passes through. The host is the `host` header's, if
given; a client sends to its own destination whatever the request says.
`clientAddress` is who a test's request is from, as the server would
have worked it out: `clientAddress = IpAddress.parse('203.0.113.9') ?? panic('an address')`.
A client sending the request doesn't send it.

#### decodeForm {#Request.decodeForm}

```sk8
constant decodeForm = (self: Request<$Params>, $Form: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Form> | null = null): Result<$Form, UnsupportedMediaType | InvalidForm | InvalidBody>
```

The body read as an HTML form into a `$Form`. The request must say
its body is a form: `content-type: application/x-www-form-urlencoded`,
or `multipart/form-data`, which a form with a file input sends
(`<form method="post" enctype="multipart/form-data">`).

Form values arrive as text, so they are read into the field's type as
`Json.decode` reads text into one: `'42'` fits an `integer` field and
`'x'` fails with an `InvalidBody` naming the field. A name given more
than once fills an array field, and a trailing `[]` is stripped from a
name, so `tag[]=a&tag[]=b` and `tag=a&tag=b` are the same.

A file arrives in a `FormFile` field, from a multipart body only: the
same field sent urlencoded (a form without its `enctype`) is an issue
saying to add it. An input left empty is `null` for a `FormFile |
null` (its default), and for a `FormFile` an issue saying to choose a
file; it's never a file of no bytes. A file sent for a text field, and
text for a file field, are each an issue saying which was sent.

As for `decodeJson`, every issue is reported, up to `maxIssues`, and
`rules` are checked once the form fits its type.

#### decodeJson {#Request.decodeJson}

```sk8
constant decodeJson = (self: Request<$Params>, $Body: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Body> | null = null): Result<$Body, UnsupportedMediaType | InvalidJsonBody | InvalidBody>
```

The body read as JSON into a `$Body`, as `Json.decode($Body, body)`
does. The request must say its body is JSON: a `content-type` of
`application/json` or any `…+json` type, otherwise it's an
`UnsupportedMediaType`; text that isn't JSON is an `InvalidJsonBody`.
Only a request your app received has these readers: their failures
are the client's mistakes, which `answer` sends back to it.

A body that doesn't fit is an `InvalidBody` with every issue, up to
`maxIssues` (`null` for every one). Given `rules` (a `Validator`), a
body that fits is then checked against them, and every broken rule is
an issue of the same `InvalidBody`:
`request.decodeJson(NewEntry, rules = entryRules)`.

#### checkOrigin {#Request.checkOrigin}

```sk8
constant checkOrigin = (self: Request<$Params>): Result<void, Forbidden>
```

Refuses a request that changes something (any method but `GET`, `HEAD`
and `OPTIONS`) sent by another site's page: the browser would attach
this site's cookies, so a form elsewhere could act as the visitor
(cross-site request forgery). An `Origin` listed in `skate.toml`'s
`[http] trustedOrigins` passes. Otherwise a browser's `Sec-Fetch-Site`
must say `same-origin` or `none` (the address bar or a bookmark);
without one, `Origin`'s host and port must be the request's `host`. A
request with neither header isn't from a browser (a webhook, `curl`),
so it passes. A refusal is logged as a `warning` with the method, path
and the header that failed: `refused a cross-origin request: POST
/entries (sec-fetch-site: cross-site)`.

[`Routes.dispatch`](#Routes.dispatch) calls this for every request a route takes; call it
yourself when dispatching by hand: `try request.checkOrigin();`. It's
written in Skate over the request's headers.

### SameSite {#SameSite}

```sk8
type SameSite = 'Strict' | 'Lax' | 'None'
```

The `SameSite` attribute: whether a browser sends a cookie with a
request another site started. `Lax`, the default, sends it on a
top-level link but not on a form posted from elsewhere.

### Response {#Response}

```sk8
type Response extends Message = {
    status: integer = 200,
}
```

A response: a [`Message`](#Message) with a `status`, 200 unless set. `onRequest`
is handed a seed response carrying the project's defaults, and
returns one derived from it with [`Response.setHtml`](#Response.setHtml),
[`Message.setJson`](#Message.setJson), [`Message.setText`](#Message.setText), [`Response.setBody`](#Response.setBody),
[`Response.setStatus`](#Response.setStatus), [`Response.redirect`](#Response.redirect) and the header functions,
each of which gives back a copy.

#### setHtml {#Response.setHtml}

```sk8
constant setHtml = (self: Response, body: Html<{}>): Response
```

The page as the body, with `text/html; charset=utf-8`.

#### setBody {#Response.setBody}

```sk8
constant setBody = (self: Response, body: bytes, contentType: string): Response
```

Binary content as the body, with the content type given: an image, a
PDF, a download. `response.setBody(thumbnail.toJpeg(), 'image/jpeg')`.

#### setStatus {#Response.setStatus}

```sk8
constant setStatus = (self: Response, code: integer): Response
```

The same response with another status. Named as `setHeader` is, since
`status` is the field it changes.

#### setCookie {#Response.setCookie}

```sk8
constant setCookie = (self: Response, name: string, value: string, maxAge: Duration | null = null, path: string = '/', domain: string | null = null, secure: boolean = true, httpOnly: boolean = true, sameSite: SameSite = 'Lax'): Response
```

A copy that sets a cookie, adding a `Set-Cookie` header in place of
one this response already sets with the same name, path and domain.
The defaults are the secure ones: sent over HTTPS only, hidden from
the page's scripts, not sent with a form posted from another site, for
every path on this host only. Each is turned off by name. `maxAge` is
how long the browser keeps it; `null` keeps it until the browser
closes. The value is percent-encoded ([`Url.encodeComponent`](#Url.encodeComponent)), so any
text is safe, and `request.cookies` decodes it.

A combination a browser would silently drop panics, naming the rule:
a name that isn't a cookie name (letters, digits, `-`, `_` and `.`
are), a path not starting with `/`, a path or domain holding `;`, a
`__Host-` name without `secure` and path `/` or with a domain, a
`__Secure-` name without `secure`, and `sameSite = 'None'` without
`secure`. It's written in Skate over `headers` and `addHeader`.

#### removeCookie {#Response.removeCookie}

```sk8
constant removeCookie = (self: Response, name: string, path: string = '/', domain: string | null = null, secure: boolean = true): Response
```

A copy that tells the browser to forget a cookie: the same cookie with
no value and `Max-Age=0`. `path`, `domain` and `secure` must be what it
was set with, or the browser keeps it.

#### redirect {#Response.redirect}

```sk8
constant redirect = (self: Response, url: string, status: integer = Status.seeOther): Response
```

Sends the browser to `url`: 303 See Other by default, the right answer
to a form (the browser follows with a `GET`). `Status.temporaryRedirect`
and `Status.permanentRedirect` keep the method; any other status panics.

#### answer {#Response.answer}

```sk8
constant answer = (self: Response, failed: Error, format: 'text' | 'json' = 'text'): Response
```

Answers a failure. An `HttpError` gets its status, and its message:
it's an error the client caused, and the message is written for
them. Anything else gets a bare 500, since its message may say more
than a stranger should read (a query, a path), and the message goes to
the log instead, under the request's reference, at the line that
called `answer`.

`format` says how: `'text'`, the message as plain text, or `'json'`,
RFC 9457 problem details (`application/problem+json`): `{ "title":
"Not Found", "status": 404, "detail": "no entry 7" }`, and for an
`InvalidBody` an `errors` array with each issue as `{ "pointer":
"/name", "detail": "can't be empty" }` (`{ "parameter": "page", … }`
for an `InvalidQuery`). A 405 carries an `allow` header listing the
methods the page answers. A 500 never says why: as
text it has no body, and as JSON it's `{ "title": "Internal Server
Error", "status": 500 }`.

The format is a parameter, not read from `Accept` (curl and fetch
send `*/*`): an app that chooses writes the condition,
`response.answer(error, (request.bodyFormat == 'json') ? 'json' :
'text')`. It takes no status: a domain error that should be a 404 is
declared an [`HttpError`](#HttpError). Showing the details and the error return
trace in the body under the development profile is **(later)**; so is
an `'html'` format.

#### decodeJson {#Response.decodeJson}

```sk8
constant decodeJson = (self: Response, $Body: type extends Data, maxIssues: integer | null = 100): Result<$Body, InvalidJson | DecodeError>
```

The reply's body read as JSON into a `$Body`, as `Json.decode` does,
whatever content type it was sent with. A body that doesn't fit is a
plain `DecodeError` and text that isn't JSON a plain `InvalidJson`:
the other service's mistakes, not this request's client's.

#### upgrade {#Response.upgrade}

```sk8
constant upgrade = (self: Response, request: Request<$Params>, handler: WebSocketHandler<$Context, $State extends Data>, context: $Context, state: $State = {}, protocols: string[] = []): Result<Response, UpgradeRequired | Forbidden>
```

Accepts a WebSocket: a 101 response that hands the connection to
`handler` once it's sent, with `context` and the first `state` (the
empty record when there's nothing to keep). It's returned from a `GET`
handler like any response, so authentication, the route's values and
the first state come from the request, and refusing a connection is
that handler failing (`fail Forbidden(…)`). There's no
`Routes.addWebSocket`: the route is an ordinary `GET`.

It fails with `UpgradeRequired` (426) when `request` isn't a WebSocket
handshake, and with `Forbidden` (403) when another site's page sent it:
a handshake carries the visitor's cookies, so its `Origin` is always
checked (`checkOrigin` passes every `GET`). An `Origin` in `[http]
trustedOrigins` passes; otherwise its host must be the request's
`host` (without case); a request with no `Origin` isn't from a
browser, and passes. A refusal is logged as a warning: `refused a
cross-origin WebSocket: GET /socket (origin:
https://elsewhere.example)`.

`protocols` are the subprotocols the server speaks, best first: the
first of them the client offered is chosen and named in the 101, and
`socket.protocol` says which. A client that offered only others is
refused with
`UpgradeRequired`.

`context`, `state` and `request` are kept with the connection, frozen,
for every run of it. A context holding something only this run can
use (a `Lock` it holds) panics, naming where it is (`context.guard`).
The state is any `Data` (a function or a `Database` is refused, E0416),
held to `websockets.state`.

#### setEventStream {#Response.setEventStream}

```sk8
constant setEventStream = (self: Response, request: Request<$Params>, handler: EventStreamHandler<$Context, $State extends Data>, context: $Context, state: $State = {}): Response
```

Answers with an event stream: a 200 `text/event-stream` response
(`cache-control: no-store`, and `x-accel-buffering: no` so nginx
doesn't hold it back) that the server keeps open, handing the stream
to `handler` once the head is sent, with `context` and the first
`state` (the empty record when there's nothing to keep). It's
returned from a `GET` handler like any response, which then returns:
no worker is held while the stream is open. A response whose body is
set again afterwards is an ordinary response.

`context`, `state` and `request` are kept with the stream, frozen, for
every run of it, and the state is held to `websockets.state`. A
context holding something only this run can use (a `Lock` it holds)
panics, naming where it is. One stream more than `eventStreams.maximum`
is answered 503.

### Status {#Status}

```sk8
type Status = integer
```

Status codes by name: `response.setStatus(Status.notImplemented)`. They're
plain `integer`s, so any other code works too. The standard codes
(RFC 9110, and 429 from RFC 6585), named after their reason phrases.

#### Status.continue {#Status.continue}

```sk8
constant Status.continue
```

#### Status.switchingProtocols {#Status.switchingProtocols}

```sk8
constant Status.switchingProtocols
```

#### Status.ok {#Status.ok}

```sk8
constant Status.ok
```

#### Status.created {#Status.created}

```sk8
constant Status.created
```

#### Status.accepted {#Status.accepted}

```sk8
constant Status.accepted
```

#### Status.nonAuthoritativeInformation {#Status.nonAuthoritativeInformation}

```sk8
constant Status.nonAuthoritativeInformation
```

#### Status.noContent {#Status.noContent}

```sk8
constant Status.noContent
```

#### Status.resetContent {#Status.resetContent}

```sk8
constant Status.resetContent
```

#### Status.partialContent {#Status.partialContent}

```sk8
constant Status.partialContent
```

#### Status.multipleChoices {#Status.multipleChoices}

```sk8
constant Status.multipleChoices
```

#### Status.movedPermanently {#Status.movedPermanently}

```sk8
constant Status.movedPermanently
```

#### Status.found {#Status.found}

```sk8
constant Status.found
```

#### Status.seeOther {#Status.seeOther}

```sk8
constant Status.seeOther
```

#### Status.notModified {#Status.notModified}

```sk8
constant Status.notModified: integer
```

#### Status.temporaryRedirect {#Status.temporaryRedirect}

```sk8
constant Status.temporaryRedirect
```

#### Status.permanentRedirect {#Status.permanentRedirect}

```sk8
constant Status.permanentRedirect
```

#### Status.badRequest {#Status.badRequest}

```sk8
constant Status.badRequest: integer
```

#### Status.unauthorized {#Status.unauthorized}

```sk8
constant Status.unauthorized
```

#### Status.paymentRequired {#Status.paymentRequired}

```sk8
constant Status.paymentRequired
```

#### Status.forbidden {#Status.forbidden}

```sk8
constant Status.forbidden: integer
```

#### Status.notFound {#Status.notFound}

```sk8
constant Status.notFound: integer
```

#### Status.methodNotAllowed {#Status.methodNotAllowed}

```sk8
constant Status.methodNotAllowed: integer
```

#### Status.notAcceptable {#Status.notAcceptable}

```sk8
constant Status.notAcceptable
```

#### Status.proxyAuthenticationRequired {#Status.proxyAuthenticationRequired}

```sk8
constant Status.proxyAuthenticationRequired
```

#### Status.requestTimeout {#Status.requestTimeout}

```sk8
constant Status.requestTimeout
```

#### Status.conflict {#Status.conflict}

```sk8
constant Status.conflict: integer
```

#### Status.gone {#Status.gone}

```sk8
constant Status.gone
```

#### Status.lengthRequired {#Status.lengthRequired}

```sk8
constant Status.lengthRequired
```

#### Status.preconditionFailed {#Status.preconditionFailed}

```sk8
constant Status.preconditionFailed
```

#### Status.contentTooLarge {#Status.contentTooLarge}

```sk8
constant Status.contentTooLarge
```

#### Status.uriTooLong {#Status.uriTooLong}

```sk8
constant Status.uriTooLong
```

#### Status.unsupportedMediaType {#Status.unsupportedMediaType}

```sk8
constant Status.unsupportedMediaType: integer
```

#### Status.rangeNotSatisfiable {#Status.rangeNotSatisfiable}

```sk8
constant Status.rangeNotSatisfiable
```

#### Status.expectationFailed {#Status.expectationFailed}

```sk8
constant Status.expectationFailed
```

#### Status.misdirectedRequest {#Status.misdirectedRequest}

```sk8
constant Status.misdirectedRequest
```

#### Status.unprocessableContent {#Status.unprocessableContent}

```sk8
constant Status.unprocessableContent: integer
```

#### Status.upgradeRequired {#Status.upgradeRequired}

```sk8
constant Status.upgradeRequired: integer
```

#### Status.tooManyRequests {#Status.tooManyRequests}

```sk8
constant Status.tooManyRequests: integer
```

#### Status.internalServerError {#Status.internalServerError}

```sk8
constant Status.internalServerError: integer
```

#### Status.notImplemented {#Status.notImplemented}

```sk8
constant Status.notImplemented
```

#### Status.badGateway {#Status.badGateway}

```sk8
constant Status.badGateway
```

#### Status.serviceUnavailable {#Status.serviceUnavailable}

```sk8
constant Status.serviceUnavailable
```

#### Status.gatewayTimeout {#Status.gatewayTimeout}

```sk8
constant Status.gatewayTimeout
```

#### Status.httpVersionNotSupported {#Status.httpVersionNotSupported}

```sk8
constant Status.httpVersionNotSupported
```

### BodyFormat {#BodyFormat}

```sk8
type BodyFormat = 'json' | 'form'
```

Which reader a body is for. A form is either encoding a browser
sends, urlencoded or `multipart/form-data`, and `decodeForm` reads both.

### FormFile {#FormFile}

```sk8
type FormFile = {
    clientName: string,
    clientType: string,
    contents: bytes,
}
```

A file sent in a form, `<input type="file">`, as a field of the type
[`Request.decodeForm`](#Request.decodeForm) reads: `FormFile`, `FormFile | null = null` for
an input that may be left empty, or `FormFile[]` for `<input
multiple>`, in the order sent. It's held in memory, within the
profile's `limits.body`, which the server enforces before the app
runs (413). [Receiving a file](#uploads) shows one stored.

`clientName` and `clientType` are what the visitor's browser said,
which a visitor controls, so they arrive exactly as sent (only `%22`,
`%0D` and `%0A`, a browser's escapes for `"` and line breaks, are
turned back): never use `clientName` as a path (it may be
`../../etc/passwd`), but store the file under a name the app makes,
and find out what a file is from its `contents` (`Image.parse`). A
limit on its size is a rule on `contents.length`.

- `clientName: string`: The file's name, as the visitor's browser said it.
- `clientType: string`: The file's media type, as the visitor's browser said it.
- `contents: bytes`: The file's bytes.

### Route {#Route}

```sk8
type Route<$Params> = native
```

A route: a path pattern in URL Pattern syntax (`/entries/:id`,
`:id(\d+)`, `*`, `{/:slug}?`, `:tag+`), whose values are read into
`$Params`. It matches a request's raw path segment by segment, so a
`%2F` stays inside its segment, and a value that doesn't fit its type
(`/entries/abc`, or `042`, for an `integer`) means the route doesn't
match. Most apps write routes in a `Routes` table; a route on its own
is for building links (`fill`) and for dispatching by hand (`match`).

#### Route.create {#Route.create}

```sk8
constant Route.create = (pattern: string, $Params: type extends Data): Route<$Params>
```

A route for `pattern`, its values read into `Params`, whose fields are
the pattern's names: `Route.create('/entries/:id', type { id: integer })`.

#### match {#Route.match}

```sk8
constant match = (self: Route<$Params>, request: Request): Request<$Params> | null
```

The request with the route's values in `params`, or `null` when the
route doesn't take it.

#### fill {#Route.fill}

```sk8
constant fill = (self: Route<$Params>, values: $Params): string
```

The path for `values`, each percent-encoded: `entryRoute.fill({ id: 7 })`
is `'/entries/7'`. Every parameter needs a value, except an optional
one, which `null` leaves out.

### Handler {#Handler}

```sk8
type Handler<$Context> = (context: $Context, request: Request, response: Response) => Result<Response, Error>
```

A handler's type: what answers a request, given the app's context.
`Handler<UserContext>` is `(context: UserContext, request: Request,
response: Response) => Result<Response, Error>`, so any function of
that type is one, with nothing to construct. A step, which takes the
handler it hands on, writes `next: Handler<UserContext>`
([Steps](#steps)).

### Routes {#Routes}

```sk8
type Routes<$Given, $Inner = $Given> = {
    checkOrigin: boolean,
    methods: Method[],
    routes: Route<{}>[],
    handlers: Handler<$Given>[],
    origins: boolean[],
    wrap: (handler: Handler<$Inner>) => Handler<$Given>,
}
```

The routes of an app, each a method, a pattern and a handler: the most
specific route takes a request, whatever order they were added in, and
two that could take the same path with neither more specific are
refused. A `GET` route answers `HEAD` too. [Routing](#routing) has
the rules.

`pages.dispatch(context, request, response)` finds the route, checks
where the request came from (`checkOrigin`), then runs the handler
inside the steps added above it, or fails with `NotFound`,
`MethodNotAllowed` or `Forbidden`, for `response.answer` to send; a
request no route takes runs no step. Build one with `Routes.create`,
`add`, `addStep` and `addRoutes`: `$Given` is the context `dispatch`
is given, and `$Inner` the one a handler added now receives, once the
steps above it have run. The fields are the table's workings.

- `origins: boolean[]`: Whether `dispatch` checks the origin, for each route: the
  `checkOrigin` of the table it was added to, which it keeps in a
  group.
- `wrap: (handler: Handler<$Inner>) => Handler<$Given>`: A handler added now, inside the steps added so far.

#### Routes.create {#Routes.create}

```sk8
constant Routes.create = ($Context: type, checkOrigin: boolean = true): Routes<$Context, $Context>
```

An empty table for handlers given a `Context`: `Routes.create(Context)`.
Its `dispatch` refuses a request another site's page sent
(`request.checkOrigin()`); `checkOrigin = false` turns that off for the
table's routes, for an API no browser calls with its cookies.

#### add {#Routes.add}

```sk8
constant add = (self: Routes<$Given, $Inner>, method: Method, pattern: string, handler: (context: $Inner, request: Request<$Params extends Data>, response: Response) => Result<Response, Error>): Routes<$Given, $Inner>
```

A copy with one more route, inside the steps added before it. The
parameters' type is the handler's: `handleEntry`'s
`request: Request<{ id: integer }>` makes `/entries/:id`'s `:id` an
`integer`, and the pattern's names must be its fields (E0690, E0691,
when the program is checked). A route that conflicts with one already
there is refused (E0692). A handler that takes a context the steps
above it don't make is E0728, which names the steps that make it.

#### addStep {#Routes.addStep}

```sk8
constant addStep = (self: Routes<$Given, $Inner>, step: (context: $Inner, request: Request, response: Response, next: Handler<$Next>) => Result<Response, Error>): Routes<$Given, $Next>
```

A copy whose routes added after this run inside `step`, steps in the
order they were added. `step` is a handler with a `next`: it is given
the context the routes above it receive, and calls `next` with the one
those below it do. It can answer without calling `next`, run code
after it, or `.catch` what it returned. [Steps](#steps) has the rules.

#### addRoutes {#Routes.addRoutes}

```sk8
constant addRoutes = (self: Routes<$Given, $Inner>, group: Routes<$Inner, $Grouped>, prefix: string = ''): Routes<$Given, $Inner>
```

A copy with every route of `group` added, each inside the group's
steps and then this table's steps so far, at its pattern under
`prefix`: `/users` in a group added with `prefix = '/admin'` is
`/admin/users`, and its `/` is `/admin`. The routes join this table's,
so the most specific still wins and two that conflict are refused.
`prefix` is fixed segments, starting with `/` and not ending with one
(a parameter, a wildcard or a group in it is E0765); leave it out to
add the routes at their own paths. `group` is made for exactly the
context the steps above hand on (E0728 otherwise), and its routes keep
its `checkOrigin`. [Groups of routes](#route-groups) has the rules.

#### addFile {#Routes.addFile}

```sk8
constant addFile = (self: Routes<$Given, $Inner>, path: string, file: EmbeddedFile, contentType: string | null = null, immutable: boolean = false): Routes<$Given, $Inner>
```

A copy with one more route, serving `file`, embedded with `embedFile`:
`Routes.create(Context).addFile('/css/site.css', stylesheet)`. It
answers `GET` and `HEAD` (any other method gets `MethodNotAllowed`,
with `Allow: GET, HEAD`) at **exactly `path`**: a parameter, wildcard
or group is refused (E0694), and the route joins the table's conflict
check as a `GET` route. **A path computed from an embedded file is
fixed too**: a text template whose every hole is a file's `name` or
`path`, `` addFile(`/{css.name}`, css) ``, is folded when the program
is checked, so the route is checked for conflicts (and listed by
`skate routes`, **(later)**) as `/app.3f9a1c.css`, through groups
alike.

**The content type comes from the file's extension**, from a short
table (`css`, `js`, `html`, `json`, `svg`, `png`, `woff2` and the rest
a site's pages link to; `skate explain E0693` lists all 25), compared
whatever its capitals, with `charset=utf-8` on the `text/` types
(`.css` is `text/css; charset=utf-8`). Give `contentType` for an
extension not in it, or to say otherwise: **an extension not in it,
with no `contentType`, is an error, never a guess** (E0693 when `skate
check` can trace the file to its `embedFile`, a panic when the table
is built otherwise).

Every response carries **an `ETag`** (the first 16 bytes of the file's
`hash`, in hexadecimal and quotes, so every server and every build of
the same bytes agrees), and **`Cache-Control: no-cache`** (the browser
keeps a copy and asks each time), or with **`immutable = true`**,
`Cache-Control: public, max-age=31536000, immutable` (the browser keeps
it a year without asking, for a file whose name changes with its
contents, such as a build's `app.3f9a1c.css`; said in the call, never
guessed from the name), beside the `X-Content-Type-Options: nosniff`
every response has. A request whose `If-None-Match` names the tag (or
`W/` it, or `*`) gets **`304 Not Modified`** with the same headers and
no body. No `Last-Modified` (an embedded file has no honest date), no
ranges: a request for part of the file gets all of it. A handler that
wants other headers on a file writes them itself with
`response.setBody(file.contents, type)`.

#### dispatch {#Routes.dispatch}

```sk8
constant dispatch = (self: Routes<$Given, $Inner>, context: $Given, request: Request, response: Response): Result<Response, Error>
```

The handler of the most specific route that takes the request, run
inside the steps added above it, or a `NotFound` (no route has the
path), a `MethodNotAllowed` (one does, for other methods, which
`answer` lists in an `allow` header) or a
`Forbidden` (a route has it, and `request.checkOrigin()` refused it,
unless the route's table was created with `checkOrigin = false`). A
route whose values don't fit its types doesn't take the request, so a
less specific one may. A request no route takes runs no step. A `GET`
route answers `HEAD`, and the server sends `HEAD` no body.

### HttpClient {#HttpClient}

```sk8
type HttpClient = native
```

A client for sending requests to another service
([Calling other services](#http-client)). A client is for one
destination -- a scheme, a host and a port,
`https://api.stripe.com` -- with what belongs to that service: its
headers (the API key), how long to wait, how many times to try. It
sends only there, so its key can't go anywhere else, whatever a path
says. `skate.toml` lists every destination the program may reach, in
`[network] destinations`; a client for one that isn't listed is refused
when it's configured. Configuring does no I/O: the first `send`
connects, and connections are kept for the next request.

#### HttpClient.configure {#HttpClient.configure}

```sk8
constant HttpClient.configure = (destination: string, headers: Headers = Headers({}), timeout: Duration = Duration.fromSeconds(10), retries: integer = 0, redirects: integer = 0, maxResponseBytes: integer = 8_388_608): Result<HttpClient, ConfigurationError>
```

A client for `destination` (`scheme://host[:port]`, no path), or a
`ConfigurationError` saying why not. `timeout` bounds each exchange,
and is cut short by the request's own deadline: an outbound call never
outlives the request it serves. `retries` tries again after a failed
connection, and after a timeout or a 429, 502, 503 or 504 when the
method can safely be repeated (`GET`, `HEAD`, `PUT`, `DELETE`,
`OPTIONS`) or the request carries an `idempotency-key` header.
`redirects` follows that many within the destination; one to elsewhere
is a `StatusError`. A reply over `maxResponseBytes` (counted after
decompression, as `limits.body` counts; 8MB, 8,388,608 bytes, by
default) is a `TransferError`. Retries and redirects are off by
default.

#### send {#HttpClient.send}

```sk8
constant send = (self: HttpClient, request: Request): Result<Response, SendError>
```

Sends `request` to the client's destination: the request's path and
query, its method, headers and body, and the client's headers. The
request's `host`, `cookie` and connection headers are never sent. A
reply with a status from 200 to 299 is the result; any other is a
[`StatusError`](#StatusError), holding the reply. Couldn't connect, including a
certificate that isn't trusted, is a `ConnectError`, and an exchange
that broke after connecting (a timeout, a dropped connection, a reply
too large) a [`TransferError`](#TransferError).

### WebSocket {#WebSocket}

```sk8
type WebSocket = native
```

An open WebSocket connection, as a handler's function is given it
([WebSockets](#websockets)).

#### sendText {#WebSocket.sendText}

```sk8
constant sendText = (self: WebSocket, text: string): Result<void, WebSocketClosed>
```

Queues `text` as one message and returns at once: it never waits for
the client, and messages of both kinds arrive in the order they were
sent. Fails only when the connection is closed or closing (in
`onClose` too). A client that falls more than `websockets.buffer`
behind is closed with 1013 (try again later) rather than sent less.

#### sendJson {#WebSocket.sendJson}

```sk8
constant sendJson = (self: WebSocket, $Value: type extends Data, value: $Value): Result<void, WebSocketClosed>
```

`value` written as JSON, as `setJson` writes a body, and sent as text.

#### sendBytes {#WebSocket.sendBytes}

```sk8
constant sendBytes = (self: WebSocket, data: bytes): Result<void, WebSocketClosed>
```

Queues `data` as one binary message, byte for byte, and returns at
once, as `sendText` does with text and under the same
`websockets.buffer`. A connection can send both kinds, in any order.

#### close {#WebSocket.close}

```sk8
constant close = (self: WebSocket, code: integer = CloseCode.normal, reason: string = ''): void
```

Closes the connection with `code` and `reason` once the messages
already sent have gone, and its handler's `onClose` runs then. A
second call does nothing. It returns `void`, so it can be deferred,
and the client has 5 seconds to answer it. A code that can't be sent
(1004, 1005, 1006, 1015, 1016 to 2999, or outside 1000 to 4999) or a
reason over 123 bytes of UTF-8, the most a close frame holds, is a
mistake in the program: an error when it's written in the code (E0433,
E0434), and a panic when it's built while the program runs.

#### protocol {#WebSocket.protocol}

```sk8
property protocol = (self: WebSocket): string | null
```

The subprotocol [`Response.upgrade`](#Response.upgrade) chose from the client's offer, or
`null` when none was.

#### request {#WebSocket.request}

```sk8
property request = (self: WebSocket): Request
```

The request that opened the connection, as the `GET` handler saw it:
its method, URL, headers and cookies. What a session is read from:
`context.sessions.read(socket.request)`.

#### id {#WebSocket.id}

```sk8
property id = (self: WebSocket): string
```

Text unique among this process's open connections, the same in every
run of one: what a timer or a presence record is keyed by. It means
nothing to a client.

### Closed {#Closed}

```sk8
type Closed = {
    code: integer,
    reason: string,
}
```

How a connection ended, as `onClose` is told: the code and reason the
client sent, or the server's when it closed first. 1005 is a close
that carried no code, and 1006 a connection that dropped without one.

- `code: integer`: The close code, one of [`CloseCode`](#CloseCode)'s or a program's own.
- `reason: string`: The reason sent with it, often empty.

### CloseCode {#CloseCode}

```sk8
type CloseCode = integer
```

The codes a WebSocket closes with: plain `integer`s with names, as
[`Status`](#Status) gives HTTP's. A program's own go from 4000 to 4999.
`noStatus` (1005) and `abnormal` (1006) are read in `onClose`, and
nothing sends them.

#### CloseCode.normal {#CloseCode.normal}

```sk8
constant CloseCode.normal
```

The connection did what it was for: what [`WebSocket.close`](#WebSocket.close) sends by
default.

#### CloseCode.goingAway {#CloseCode.goingAway}

```sk8
constant CloseCode.goingAway
```

The server is shutting down, or the page is going away.

#### CloseCode.unsupportedData {#CloseCode.unsupportedData}

```sk8
constant CloseCode.unsupportedData
```

A message of a kind the handler has no function for.

#### CloseCode.noStatus {#CloseCode.noStatus}

```sk8
constant CloseCode.noStatus
```

Only ever read in `onClose`: the client's close carried no code.

#### CloseCode.abnormal {#CloseCode.abnormal}

```sk8
constant CloseCode.abnormal
```

Only ever read in `onClose`: the connection dropped without a close.

#### CloseCode.policyViolation {#CloseCode.policyViolation}

```sk8
constant CloseCode.policyViolation
```

A message broke the program's rules: what [`ConnectionGroups.close`](#ConnectionGroups.close)
sends by default.

#### CloseCode.messageTooBig {#CloseCode.messageTooBig}

```sk8
constant CloseCode.messageTooBig
```

A message over `websockets.message`.

#### CloseCode.internalError {#CloseCode.internalError}

```sk8
constant CloseCode.internalError
```

One of the handler's functions failed.

#### CloseCode.serviceRestart {#CloseCode.serviceRestart}

```sk8
constant CloseCode.serviceRestart
```

A reload: the client reconnects to the version serving then.

#### CloseCode.tryAgainLater {#CloseCode.tryAgainLater}

```sk8
constant CloseCode.tryAgainLater: integer
```

The client fell too far behind, or sessions are being checked again:
reconnect.

#### CloseCode.unauthorized {#CloseCode.unauthorized}

```sk8
constant CloseCode.unauthorized: integer
```

The session that opened the connection ended.

### WebSocketHandler {#WebSocketHandler}

```sk8
type WebSocketHandler<$Context, $State> = {
    onOpen: ((context: $Context, socket: WebSocket, state: $State) => Result<$State, Error>) | null = null,
    onTextMessage: ((context: $Context, socket: WebSocket, state: $State, text: string) => Result<$State, Error>) | null = null,
    onBinaryMessage: ((context: $Context, socket: WebSocket, state: $State, data: bytes) => Result<$State, Error>) | null = null,
    onClose: ((context: $Context, socket: WebSocket, state: $State, closed: Closed) => Result<void, Error>) | null = null,
}
```

What a connection does when something happens to it: a plain record
of functions, so a library can wrap one in its own. Each is given the
context, the connection and the state, and returns the next state;
`onClose` returns nothing, since nothing follows it. One left `null`
does nothing, except that a message of a kind with no function closes
the connection with 1003 (unsupported data): a text message with no
`onTextMessage`, a binary message with no `onBinaryMessage`. The
warning names the function to add, and messages of the other kind had
worked until then.

#### WebSocketHandler.create {#WebSocketHandler.create}

```sk8
constant WebSocketHandler.create = (onOpen: ((context: $Context, socket: WebSocket, state: $State) => Result<$State, Error>) | null = null, onTextMessage: ((context: $Context, socket: WebSocket, state: $State, text: string) => Result<$State, Error>) | null = null, onBinaryMessage: ((context: $Context, socket: WebSocket, state: $State, data: bytes) => Result<$State, Error>) | null = null, onClose: ((context: $Context, socket: WebSocket, state: $State, closed: Closed) => Result<void, Error>) | null = null): WebSocketHandler<$Context, $State>
```

A handler from the functions it has. Each is optional, so a
connection the server only pushes to needs only `onOpen`.

`onOpen` runs once the client has its 101, before the first message.
`onTextMessage` runs for each text message, given its text, already
checked to be UTF-8 (text that isn't closes the connection with 1007).
`onBinaryMessage` runs for each binary message, given its bytes as
they came, joined into one if they came in pieces, and never checked
as text. A connection isn't all text or all binary: a protocol can mix
them (a text control channel beside binary media), each message going
to its own kind's function, in the order they arrived, with the state
passed from one to the next.
`onClose` runs once for every connection whose `onOpen` ran, however
it ended, with the last state a function returned; it doesn't run if
the process is killed, so what it tidies must also expire on its own.

A function that fails (an error, a panic, the time or memory limit),
or returns a state over `websockets.state`, is logged, and the
connection is closed with 1011 (internal error); `onClose` still runs.

A function of the wrong shape is a type error here (one taking a
`string` given as `onBinaryMessage` is pointed to `onTextMessage`, and
the other way round), and a state that isn't the handler's is one at
[`Response.upgrade`](#Response.upgrade).

### EventStream {#EventStream}

```sk8
type EventStream = native
```

An open event stream, as a handler's function is given it
([Event streams](#event-streams)).

#### sendText {#EventStream.sendText}

```sk8
constant sendText = (self: EventStream, text: string): Result<void, EventStreamClosed>
```

Queues `text` as one message and returns at once: it never waits for
the client. The browser's `onmessage` gets it whole, line breaks and
all (each written as `\n`). Fails only when the stream is closed or
closing. A client that falls more than `eventStreams.buffer` behind
has its stream ended rather than sent less: its `EventSource`
reconnects by itself.

#### sendJson {#EventStream.sendJson}

```sk8
constant sendJson = (self: EventStream, $Value: type extends Data, value: $Value): Result<void, EventStreamClosed>
```

`value` written as JSON, as `setJson` writes a body, and sent as text.

#### close {#EventStream.close}

```sk8
constant close = (self: EventStream): void
```

Ends the stream once the messages already sent have gone, and its
handler's `onClose` runs then. A second call does nothing. A browser
reconnects to a stream that ended, after a wait of one to five
seconds the server chose; a page that's done closes its `EventSource`.

#### request {#EventStream.request}

```sk8
property request = (self: EventStream): Request
```

The request that opened the stream, as the `GET` handler saw it: its
method, URL, headers and cookies. A browser reconnecting sends
`last-event-id` only once the server sends ids, which it doesn't yet,
so an app that sends a catch-up does so in `onOpen`.

#### id {#EventStream.id}

```sk8
property id = (self: EventStream): string
```

Text unique among this process's open connections, WebSockets
included, the same in every run of one: what a timer is keyed by. It
means nothing to a client.

### EventStreamHandler {#EventStreamHandler}

```sk8
type EventStreamHandler<$Context, $State> = {
    onOpen: ((context: $Context, stream: EventStream, state: $State) => Result<$State, Error>) | null = null,
    onClose: ((context: $Context, stream: EventStream, state: $State) => Result<void, Error>) | null = null,
}
```

What a stream does when it opens and when it ends: a plain record of
functions, so a library can wrap one in its own. `onOpen` is given the
context, the stream and the state, and returns the state to keep;
`onClose` returns nothing, since nothing follows it. One left `null`
does nothing.

#### EventStreamHandler.create {#EventStreamHandler.create}

```sk8
constant EventStreamHandler.create = (onOpen: ((context: $Context, stream: EventStream, state: $State) => Result<$State, Error>) | null = null, onClose: ((context: $Context, stream: EventStream, state: $State) => Result<void, Error>) | null = null): EventStreamHandler<$Context, $State>
```

A handler from the functions it has; both are optional. A
`WebSocketHandler` is another type, refused at
[`Response.setEventStream`](#Response.setEventStream).

`onOpen` runs once the client has the response's head: what it sends
arrives before anything a group sends after it, so it's where a page
gets the current state before the live messages. `onClose` runs once
for every stream whose `onOpen` ran, however it ended, with the last
state `onOpen` returned; it doesn't run if the process is killed.

A function that fails (an error, a panic, the time or memory limit),
or returns a state over `websockets.state`, is logged, and the stream
is ended; `onClose` still runs.

### ConnectionGroups {#ConnectionGroups}

```sk8
type ConnectionGroups = native
```

Named groups of this process's open connections, for sending one
message to many: a group per user (`user:{id}`), per page, per
import. They're memory, with no I/O, so nothing here can fail, and
nothing is shared with another process. Make them at the top level
and pass them in the context: a request's handler, a timer and a
connection's own functions all send to the same ones. Each version of
the program has its own, as it has its own top-level values.

A group's name is any text up to 255 bytes of UTF-8 (a longer one
panics). A connection leaves every group it's in when it closes, so a
group holds only open connections, and an empty group is no group.
Only the server's code puts a connection in a group: a client can ask,
and a handler decides.

#### ConnectionGroups.create {#ConnectionGroups.create}

```sk8
constant ConnectionGroups.create = (): ConnectionGroups
```

A new set of groups, with no one in it, sharing no names with any
other: make it at the top level and pass it in the context.

#### add {#ConnectionGroups.add}

```sk8
constant add = (self: ConnectionGroups, connection: WebSocket | EventStream, name: string): void
```

Puts `connection`, a WebSocket or an event stream, in the group `name`
until it closes or is removed. Adding it again does nothing: it gets
each message once. One group may hold both kinds.

#### remove {#ConnectionGroups.remove}

```sk8
constant remove = (self: ConnectionGroups, connection: WebSocket | EventStream, name: string): void
```

Takes `connection` out of the group `name`, if it's in it.

#### sendText {#ConnectionGroups.sendText}

```sk8
constant sendText = (self: ConnectionGroups, name: string, text: string): void
```

Queues `text` as one message for every connection in the group `name`
and returns at once, running no code for any of them: each gets it
as if `sendText(text)` had been called on it, in one order for every
member. A sender in the group gets its own message. A member more
than its buffer behind (`websockets.buffer`, `eventStreams.buffer`)
is closed, a WebSocket with 1013 (try again later), and the others
still get the message. Sending to a group with no one in it does
nothing.

#### sendJson {#ConnectionGroups.sendJson}

```sk8
constant sendJson = (self: ConnectionGroups, name: string, $Value: type extends Data, value: $Value): void
```

`value` written once as JSON, as `setJson` writes a body, and sent to
every connection in the group `name` as `sendText` sends.

#### close {#ConnectionGroups.close}

```sk8
constant close = (self: ConnectionGroups, name: string, code: integer = CloseCode.policyViolation, reason: string = ''): void
```

Closes every connection in the group `name` with `code` and `reason`,
after what was already sent to it, as `socket.close` does (an event
stream, which has no code, is ended); each connection's `onClose`
runs then. A code that can't be sent or a reason over 123 bytes is a
mistake, as it is for [`WebSocket.close`](#WebSocket.close) (E0433, E0434; a panic when
built while the program runs).

#### closeAll {#ConnectionGroups.closeAll}

```sk8
constant closeAll = (self: ConnectionGroups, code: integer, reason: string = ''): void
```

Closes every connection in any of these groups, as `close` closes one
group's: for a program that's being told to stop serving them.

#### count {#ConnectionGroups.count}

```sk8
constant count = (self: ConnectionGroups, name: string): integer
```

How many of this process's open connections are in the group `name`:
each once, however often it was added. A number across processes is
the program's to keep, in a store. With it a library listens for
something only while someone's there, or sees that a group has
emptied.

### Application {#Application}

```sk8
type Application<$Context> = {
    context: $Context,
    onRequest: (context: $Context, request: Request, response: Response) => Response,
    onStart: (context: $Context) => Result<void, Error> = (given: $Context): Result<void, Error> => ok(),
}
```

What `skate serve` serves: the entrypoint's exported constant named
`app`, built with `Application.create`. It holds the context every
function the server calls is given, and those functions. The server
calls `onStart` once when a version of the program begins serving,
then `onRequest` once per request. A test calls them itself, with a
context of its own: `app.onRequest(mine, request, createResponse())`.

**The server reads that constant, named exactly `app`, and nothing
else**: another file may hold applications under any name. It's a
plain record; only the server's reading of it is native.

- `context: $Context`: What every function the server calls is given first.
- `onRequest: (context: $Context, request: Request, response: Response) => Response`: Answers one request, as [`Application.create`](#Application.create) says.
- `onStart: (context: $Context) => Result<void, Error> = (given: $Context): Result<void, Error> => ok()`: Runs once per version of the program, in each process. By default
  there's nothing to do.

#### Application.create {#Application.create}

```sk8
constant Application.create = (context: $Context, onRequest: (context: $Context, request: Request, response: Response) => Response, onStart: (context: $Context) => Result<void, Error> = (given: $Context): Result<void, Error> => ok()): Application<$Context>
```

The application to serve. `context` is built once, as the program
loads, and handed first to `onRequest` and `onStart`.

`onRequest` answers one request: it's given the request and a seed
response carrying the project's defaults, and returns the response to
send. It returns a `Response`, never a `Result`, so every failure is
answered the way the program chose: `respond(context, request,
response).catch((error) => ok(response.answer(error)))`.

`onStart` runs once per version of the program, in each process:
after its top-level values are computed and `[limits] shared` is
checked, and before the version's first request (under `skate serve
-d`, before the command returns). It runs under the request limits,
`[limits] time` and `memory`, and its locks and connections go back
when it's done. It's for what a version needs done once: creating a
table, `try db.connect()` to refuse to start without a database,
warming a value. Left out, it does nothing.

**A failure in `onStart` (an error or a panic) fails the load**, as a
top-level `try` does: `skate serve` doesn't start, and a reload keeps
the version already serving; either way the log gives the error, and
where it failed, after "the application's `onStart` failed". `skate
serve reload`'s check can't see it, as it can't see a top-level value
that fails.

## Errors {#errors}

### InvalidUrl {#InvalidUrl}

```sk8
type InvalidUrl extends Error = {
    reason: string,
    at: integer,
    getter message: string,
}
```

Text that isn't an absolute `http` or `https` URL: `reason` says why,
`at` is the character that stopped the reader (from 0). It doesn't
hold the text, which may carry a token.

### HttpError {#HttpError}

```sk8
type HttpError extends Error = {
    getter status: integer,
}
```

An error that maps to an HTTP status, such as 404 for a missing page:
`type NotFound extends HttpError = { … };`. It's an `Error` too, so it
has a `message` as well as a `status`, and `response.answer(failed)`
answers any `HttpError` with both, whatever its type.

### UnsupportedMediaType {#UnsupportedMediaType}

```sk8
type UnsupportedMediaType extends HttpError = {
    expected: string,
    contentType: string | null = null,
    contentEncoding: string | null = null,
    getter message: string,
    getter status: integer,
}
```

The request's body isn't the kind of content asked for: `contentType`
is what the request said it is (`null` if it didn't say), and
`contentEncoding` how it was compressed, when it was: a reader takes
the body as it arrived, so a compressed one is decompressed by name
first (`decompress` in `@skate.compression`). [`Request.decodeJson`](#Request.decodeJson) and
[`Request.decodeForm`](#Request.decodeForm) fail with one unless the request says its body is
what they read, or when it was sent compressed (a `content-encoding`
other than `identity`).

### InvalidForm {#InvalidForm}

```sk8
type InvalidForm extends HttpError = {
    reason: string,
    at: integer,
    getter message: string,
    getter status: integer,
}
```

A form's body that can't be read as the form its content type says.
Urlencoded: a `%` escape that isn't two hex digits, or bytes that
aren't UTF-8 once the escapes are undone. Multipart: a content type
with no boundary, a body that doesn't start with its boundary or ends
before the one that closes it, a part that isn't a form field, or
more than 1,000 parts. `reason` says which, and `at` is the byte the
reader stopped at.

### InvalidBody {#InvalidBody}

```sk8
type InvalidBody extends DecodeError, HttpError = {
    getter status: integer,
}
```

A request's body that was read but doesn't fit the type asked for,
or breaks the rules it was read with: a `DecodeError` with every
issue, at JSON Pointers into the body (`/lines/0/price`), forms
included. It's the client's mistake, so it answers 422; the same
mismatch in a database row is a plain `DecodeError`, the server's.

### InvalidQuery {#InvalidQuery}

```sk8
type InvalidQuery extends DecodeError, HttpError = {
    getter status: integer,
}
```

A URL's query that doesn't fit the type it's read into: a 400, the
address being wrong rather than a body. Each issue's `path` is the
parameter's name (`page`), since a query is no document to point into.

### BadRequest {#BadRequest}

```sk8
type BadRequest extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

A refusal of a request that's wrong (400), with a `reason` that is
the message the client reads. It's one of the refusals a handler makes
itself, each named for its status: [`BadRequest`](#BadRequest), [`Forbidden`](#Forbidden),
[`NotFound`](#NotFound) and [`Conflict`](#Conflict). A body that doesn't fit its type or its
rules is an [`InvalidBody`](#InvalidBody) instead. Extending one keeps its status and
its message; for an error with a message of its own, extend
[`HttpError`](#HttpError).

### Forbidden {#Forbidden}

```sk8
type Forbidden extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

A refusal of a request the client isn't allowed to make (403), with a
`reason` that is the message the client reads: ``fail Forbidden({
reason: 'sign in first' })``. [`Routes.dispatch`](#Routes.dispatch) fails with one for a
cross-origin request that changes something.

### NotFound {#NotFound}

```sk8
type NotFound extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

A refusal of a request for something that isn't there (404), with a
`reason` that is the message the client reads: ``fail NotFound({
reason: `no entry {id}` })``. Extending it keeps its status and its
message: `type MissingEntry extends NotFound = { id: integer }`.
[`Routes.dispatch`](#Routes.dispatch) fails with one when no route has the path.

### Conflict {#Conflict}

```sk8
type Conflict extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

A refusal of a request that conflicts with what's there (409), such
as a name already taken, with a `reason` that is the message the
client reads.

### MethodNotAllowed {#MethodNotAllowed}

```sk8
type MethodNotAllowed extends HttpError = {
    allowed: Method[],
    getter message: string,
    getter status: integer,
}
```

A page that exists, asked for with a method it doesn't answer: a 405,
whose `allow` header `answer` sets from `allowed`, as RFC 9110 asks.

### InvalidJsonBody {#InvalidJsonBody}

```sk8
type InvalidJsonBody extends InvalidJson, HttpError = {
    getter status: integer,
}
```

A request's body that isn't JSON at all: an `InvalidJson` that's the
client's mistake, so it answers 400. (`Json.decode` of other text
fails with a plain `InvalidJson`, which carries no status.)

### SendError {#SendError}

```sk8
type SendError = ConnectError | TransferError | StatusError
```

What can go wrong with a `send`. None carries an HTTP status:
`response.answer` gives each a bare 500, since the service that failed
isn't the client's.

### TransferError {#TransferError}

```sk8
type TransferError extends Error = {
    destination: string,
    reason: string,
    getter message: string,
}
```

The exchange broke after connecting: it timed out, the connection
dropped, or the reply was too large or not HTTP.

### StatusError {#StatusError}

```sk8
type StatusError extends Error = {
    destination: string,
    response: Response,
    getter message: string,
}
```

The service answered with a status outside 200 to 299. `response` is
the reply, so its body can still be read:
`failed.response.decodeJson(StripeError)`.

### WebSocketClosed {#WebSocketClosed}

```sk8
type WebSocketClosed extends Error = {
    getter message: string,
}
```

Sending on a connection that is closed or closing.

### UpgradeRequired {#UpgradeRequired}

```sk8
type UpgradeRequired extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

A request [`Response.upgrade`](#Response.upgrade) can't accept: not a WebSocket handshake,
or one offering only subprotocols the server doesn't speak. `answer`
sends it as a 426, with the `upgrade` and `sec-websocket-version`
headers a handshake needs.

### EventStreamClosed {#EventStreamClosed}

```sk8
type EventStreamClosed extends Error = {
    getter message: string,
}
```

Sending on a stream that is closed or closing.

Source: `packages/skate/http.sk8`
