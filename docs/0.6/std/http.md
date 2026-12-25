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
    TemporaryError,
    UnsupportedMediaType,
    InvalidForm,
    InvalidBody,
    InvalidQuery,
    BadRequest,
    Forbidden,
    NotFound,
    Conflict,
    MethodNotAllowed,
    UpgradeRequired,
    InvalidJsonBody,
    BodyFormat,
    FormFile,
    Route,
    Handler,
    Routes,
    Router,
    RouteEntry,
    RouteIndex,
    RouteMatcher,
    HttpClient,
    SendError,
    TransferError,
    StatusError,
    EventStream,
    EventStreamClosed,
    EventStreamHandler,
    Application,
];
```

Needs the destination in
[`[network] destinations`](../tools/permissions.md#network) for
[`HttpClient.configure`](#HttpClient.configure).

Requests and responses for web mode. This file has the app that the
server serves, the routes that answer its requests, event streams that
stay open after the request that opened them, and requests to other
services.
`import @skate.http [Application, Routes];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`@toString(Url)`](#@toString(Url)) · [`Application`](#Application) · [`Application.create`](#Application.create) · [`BadRequest`](#BadRequest) · [`BodyFormat`](#BodyFormat) · [`Conflict`](#Conflict) · [`EventStream`](#EventStream) · [`EventStreamClosed`](#EventStreamClosed) · [`EventStreamHandler`](#EventStreamHandler) · [`EventStreamHandler.create`](#EventStreamHandler.create) · [`Forbidden`](#Forbidden) · [`FormFile`](#FormFile) · [`Handler`](#Handler) · [`Headers`](#Headers) · [`HttpClient`](#HttpClient) · [`HttpClient.configure`](#HttpClient.configure) · [`HttpError`](#HttpError) · [`InvalidBody`](#InvalidBody) · [`InvalidForm`](#InvalidForm) · [`InvalidJsonBody`](#InvalidJsonBody) · [`InvalidQuery`](#InvalidQuery) · [`InvalidUrl`](#InvalidUrl) · [`Message`](#Message) · [`Method`](#Method) · [`MethodNotAllowed`](#MethodNotAllowed) · [`NotFound`](#NotFound) · [`Query`](#Query) · [`Request`](#Request) · [`Request.create`](#Request.create) · [`Response`](#Response) · [`Route`](#Route) · [`Route.create`](#Route.create) · [`RouteEntry`](#RouteEntry) · [`RouteIndex`](#RouteIndex) · [`RouteIndex.create`](#RouteIndex.create) · [`RouteMatcher`](#RouteMatcher) · [`Router`](#Router) · [`Routes`](#Routes) · [`Routes.create`](#Routes.create) · [`SameSite`](#SameSite) · [`SendError`](#SendError) · [`StatusError`](#StatusError) · [`TemporaryError`](#TemporaryError) · [`TransferError`](#TransferError) · [`UnsupportedMediaType`](#UnsupportedMediaType) · [`UpgradeRequired`](#UpgradeRequired) · [`Url`](#Url) · [`Url.decodeComponent`](#Url.decodeComponent) · [`Url.encodeComponent`](#Url.encodeComponent) · [`Url.parse`](#Url.parse) · [`add` (RouteIndex)](#RouteIndex.add) · [`add` (Routes)](#Routes.add) · [`addFile`](#Routes.addFile) · [`addFiles`](#Routes.addFiles) · [`addHeader`](#Message.addHeader) · [`addMiddleware`](#Routes.addMiddleware) · [`addRoutes`](#Routes.addRoutes) · [`answer`](#Response.answer) · [`checkOrigin`](#Request.checkOrigin) · [`close`](#EventStream.close) · [`decode`](#Query.decode) · [`decodeForm`](#Request.decodeForm) · [`decodeJson` (Request)](#Request.decodeJson) · [`decodeJson` (Response)](#Response.decodeJson) · [`dispatch`](#Router.dispatch) · [`fill`](#Route.fill) · [`find`](#RouteMatcher.find) · [`finish` (RouteIndex)](#RouteIndex.finish) · [`finish` (Routes)](#Routes.finish) · [`get` (Headers)](#Headers.get) · [`get` (Query)](#Query.get) · [`getAll` (Headers)](#Headers.getAll) · [`getAll` (Query)](#Query.getAll) · [`has` (Headers)](#Headers.has) · [`has` (Query)](#Query.has) · [`id`](#EventStream.id) · [`keys` (Headers)](#Headers.keys) · [`keys` (Query)](#Query.keys) · [`match`](#Route.match) · [`redirect`](#Response.redirect) · [`removeCookie`](#Response.removeCookie) · [`removeHeader`](#Message.removeHeader) · [`request`](#EventStream.request) · [`routes`](#Router.routes) · [`send`](#HttpClient.send) · [`sendJson`](#EventStream.sendJson) · [`sendText`](#EventStream.sendText) · [`setBody`](#Response.setBody) · [`setCookie`](#Response.setCookie) · [`setEventStream`](#Response.setEventStream) · [`setFile`](#Response.setFile) · [`setForm`](#Message.setForm) · [`setHeader`](#Message.setHeader) · [`setHtml`](#Response.setHtml) · [`setJson`](#Message.setJson) · [`setStatus`](#Response.setStatus) · [`setText`](#Message.setText)

Requests share nothing, and web mode is fully synchronous. WebSockets
are in [`@skate.http.websocket`](http/websocket.md). The groups that send one message
to many connections are in [`@skate.http.groups`](http/groups.md). Status codes by
name are in [`@skate.http.status`](http/status.md).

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
    request: Request<{ id: integer }>,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant entry = try context.db.fetchOneOrNull(
        Entry,
        sql`SELECT id, title FROM entries WHERE id = {request.params.id}`,
    ) ?? fail NotFound({ reason: `no entry {request.params.id}` });
    return ok(response.setText(entry.title));
};

constant pages = Routes.create(Context).add('GET', '/entries/:id', handleEntry).finish();

// what the server serves: the context, built once, and the function it
// calls for each request
export constant app = Application.create(onRequest = respond, context = Context({ db: database }));

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));
```

- **The entrypoint exports `app`, an [`Application`](#Application)**, and the server
  serves it: `export constant app = Application.create(onRequest =
  respond, context = context, onStart = prepare);`. The app is a plain
  record, built by [`Application.create`](#Application.create), and it says what the server
  does with it. Only the server's reading of the record is native.
  Settings stay in `skate.toml`: the app holds no address, worker
  count, or limit.
- **The server gives `onRequest` the response, and `onRequest` returns
  it.** This initial response carries the project's defaults. One of them
  is **`X-Content-Type-Options: nosniff`**, so a browser uses the
  `content-type` that it's given and doesn't guess one from the body.
  A handler can remove this header like any other. The server's own
  answers, such as a 413 or a 500, carry it too.
- **The helpers derive a new response from the one you have**, and
  don't construct one, so an app can't bypass the initial response. For
  the body and the status, use [`Response.setHtml`](#Response.setHtml), [`Message.setJson`](#Message.setJson)
  (written as the type given, [*Records*](../language/records.md)),
  [`Message.setText`](#Message.setText), [`Response.setBody`](#Response.setBody), [`Response.setFile`](#Response.setFile),
  [`Response.setStatus`](#Response.setStatus), and [`Response.redirect`](#Response.redirect). For headers, use
  [`Message.setHeader`](#Message.setHeader), [`Message.addHeader`](#Message.addHeader), and [`Message.removeHeader`](#Message.removeHeader).
  Each returns the type it was called on, so you can chain them.
- **There is no `send`:** the handler returns the response. The type
  therefore makes sure that each request gets exactly one response,
  whatever path the code takes. **`onRequest` returns a `Response`,
  never a `Result`**. The functions that it calls can return a
  `Result`, and `onRequest` answers the failure (`respond(request,
  response, context).catch((error) => ok(response.answer(error)))`).

#### Requests and their bodies {#bodies}

- **[`Request`](#Request) and [`Response`](#Response) share a [`Message`](#Message)**,
  `{ headers: Headers, body: bytes }`, so the functions that read a
  body are declared once. A function that needs only those two fields
  takes a `Message`, and accepts either type. A `Request` adds its
  [`Method`](#Method), its [`Url`](#Url), who sent it
  ([The client's address](#client-address)), and the values its route
  matched. A `Response` adds `status`.
- **[`Headers`](#Headers) and [`Query`](#Query) are read-only multi-maps.** Read them with
  `get` (the first value), `getAll` (every value), `has`, and `keys`,
  because a header can repeat and `set-cookie` must. There is no
  `[ ]`, because indexing would give the first of several values and
  not say so. Write both from a record, as you write a `Map`:
  `Headers({ 'content-type': 'application/json' })`.
- **A body is `bytes`**, so it can hold a generated image or PDF as
  well as a page. To read text from it, use `string(message.body)`,
  which returns a `Result` because bytes might not be UTF-8.
  [`Request.decodeJson`](#Request.decodeJson) reads a JSON body. [`Request.decodeForm`](#Request.decodeForm) reads a
  form, urlencoded or `multipart/form-data` (which a form with a file
  input sends). Both read each value into its field's type, as
  `Json.decode` reads text into one.
- **Their failures are the client's mistakes, and each has a status:**
  [`UnsupportedMediaType`](#UnsupportedMediaType) (415) is for a body that doesn't say it's the
  type asked for, or that was sent compressed. [`InvalidForm`](#InvalidForm) (400) is
  for a form that can't be read as its content type says, and
  [`InvalidJsonBody`](#InvalidJsonBody) (400) is for text that isn't JSON. [`InvalidBody`](#InvalidBody)
  (422) is for a body that can be read but doesn't fit the type. It's
  both a `DecodeError` and an [`HttpError`](#HttpError), and it holds every issue,
  each at a JSON Pointer into the body, forms included (`/name`).
- **A plain `DecodeError` or `InvalidJson` carries no status**,
  because the same text in a database row, a file, or another
  service's reply isn't the client's mistake. The server has to
  explain it, so [`Response.answer`](#Response.answer) sends a bare 500. These readers are
  on `Request` only, because their failures are the client's.
- **A reader never decompresses a body without telling you**, because
  a few kilobytes can decompress to gigabytes. An app that accepts
  compressed bodies calls `decompress` by name, with its own limit
  (see [*Compression*](compression.md#compression)).

#### Receiving a file {#uploads}

A file sent in a form is a [`FormFile`](#FormFile) field of the type that
[`Request.decodeForm`](#Request.decodeForm) reads. **The file is held in memory, within the
profile's `limits.body`**, which the server enforces before the app
runs (413). The visitor's browser chooses the file's name and type. So
**store an upload under a name the app makes, and learn what the file
is from its `contents`**:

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

A rule can limit its size, as for any other field:
`.require('/picture', (form) => form.picture.contents.length <=
2_000_000, 'is over 2 MB')`. [`Message.setForm`](#Message.setForm) writes
`multipart/form-data` when its record holds a `FormFile`. A test can
therefore build an upload with `Request.create('POST',
'/avatar').setForm(NewAvatar, NewAvatar({ caption: 'x', picture:
FormFile({ … }) }))`. Streaming a big upload to disk, with a body
limit per route, is **(later)**.

#### Client errors and other errors {#client-errors}

- **Client errors, named after their status:** [`BadRequest`](#BadRequest) (400),
  [`Forbidden`](#Forbidden) (403), [`NotFound`](#NotFound) (404), and [`Conflict`](#Conflict) (409). Each has
  one field, `reason`, which is its message:
  ``fail NotFound({ reason: `no entry {id}` })``. A type that extends
  one keeps its status and its message (`type MissingEntry extends
  NotFound = { id: integer }`). An error with a message of its own
  extends [`HttpError`](#HttpError).
- **Status codes have names**, as associated constants on [`Status`](http/status.md#Status),
  from [`@skate.http.status`](http/status.md):
  `response.setStatus(Status.notImplemented)`. They're plain
  `integer`s. Each code that RFC 9110 defines has one, and so does
  429, named after its reason phrase.
- **Errors become responses** through [`Response.answer`](#Response.answer), as text or as
  RFC 9457 problem details. It sends an `HttpError` with its status
  and its message, and any other error as a bare 500.

#### Routing {#routing}

A [`Routes`](#Routes) table, `Routes.create(Context).add('GET', '/entries/:id',
handleEntry)…`, holds a method, a pattern, and a handler for each
route. **`.finish()` ends the table**: it checks the table as a whole,
and returns the [`Router`](#Router) that dispatches requests: `constant pages =
Routes.create(Context).add(…).add(…).finish();`. Then
`pages.dispatch(request, response, context)` runs the handler of the
route that matches the request. Only a `Router` has `dispatch`. If you
pass a `Routes` where a `Router` is needed, `skate check` refuses it
and suggests `.finish()`. Code outside `@skate.http` can't read the
fields of either type, so only their own functions can build a table.

- **If the handlers need no context, create their routes with
  `Routes.create()`.** The context's type is then its default, `{}`,
  and their `dispatch(request, response)` is given no context. A middleware
  can still make a context for the routes below it. A group made with
  `Routes.create()` can join routes that were made the same way, but
  not routes that are given a context (E0728), because a table is made
  for exactly one context type.
- **Patterns use URL Pattern syntax**, for the path: `:id`,
  `:id(\\d+)` (a constraint, which is a regular expression with `\d`
  as `[0-9]`), `*`, `{/:slug}?`, `:tag+`, and `:tag*`.
- **The parameters' type is the handler's**: `handleEntry`'s
  `request: Request<{ id: integer }>` makes `:id` an `integer`, and
  the router reads it into `request.params`. `skate check` checks
  patterns and their names against the handler's type (E0690, E0691).
  A repeated parameter fills an array. An optional parameter that
  matches nothing is left out, so its field needs a default
  (`slug: string | null = null`, or `page: integer = 1`).
- **The most specific route wins, whatever order you added them in**:
  a literal segment beats a parameter, and a parameter beats a
  wildcard. If a request's values don't fit a route's types, the route
  doesn't take the request, and a less specific route can. Examples
  are `/entries/abc`, and `042`, because an integer in a path has only
  one spelling.
- **Matching splits the raw path into segments before it decodes each
  segment**, so `%2F` stays inside its segment. A literal that isn't
  ASCII is matched as a browser sends it, percent-encoded as UTF-8 in
  NFC: `/café` takes `/caf%C3%A9`, and [`Route.fill`](#Route.fill) writes it that
  way. A client that sends the decomposed form (`e` and a combining
  accent) gets a 404.
- **Two routes conflict if they have the same method, one path could
  match both, and neither is more specific.** Two parameters of
  different kinds at one position also conflict. **`finish` checks
  every pair**, however you built the table (written out, in a loop,
  or from groups). It refuses the table and reports every conflict at
  once, and each report names both routes and the lines that added
  them (E0692).
- **Build a table in a top-level constant**, where it's finished once,
  and not in a function that a request runs. `finish` then refuses a
  conflict as the program loads: the server doesn't start, a reload
  keeps the version that is serving, and `skate test` runs no test.
  Each route's label points at the `add` that added it, so each route
  in a chain has its own line and column.
- **[`Router.dispatch`](#Router.dispatch) fails with [`NotFound`](#NotFound)**, or with
  [`MethodNotAllowed`](#MethodNotAllowed) (405) when a route has the path for other
  methods. After a route takes a request, `dispatch` refuses the
  request if it's cross-origin and changes something
  ([Cross-origin requests](#cross-origin)). A `GET` route also answers
  `HEAD`, and the server sends no body for `HEAD`.
- **[`Router.routes`](#Router.routes) lists the finished table**, with a [`RouteEntry`](#RouteEntry)
  for each route: its method, its whole pattern, its handler and middleware
  by name, and the line that added it. To see an app's routes, print
  the list from a script.
- **[`Routes.addFile`](#Routes.addFile) serves an embedded file** at a fixed path,
  `.addFile('/css/site.css', stylesheet)`. It's `add` with a handler
  that calls [`Response.setFile`](#Response.setFile). That function sends the file with its
  content type, an `ETag`, and `Cache-Control`, or sends
  `304 Not Modified` to a browser that already has the file. A handler
  that chooses the file from the path, or adds a header, calls
  `response.setFile(file, request)` itself.
- **`file.toHashedPath()` gives a path that contains the file's
  hash.** The browser can keep a file at that path permanently:
  `` .addFile(`{css.toHashedPath()}`, css, immutable = true) ``
  ([`toHashedPath`](embed.md#EmbeddedFile.toHashedPath)).
- **[`Routes.addFiles`](#Routes.addFiles) serves a set of embedded files, such as a
  frontend build's output.** It adds one exact `GET` route for each
  file, at the file's path with a folder removed from the front, under
  a prefix: `.addFiles('/assets', embedFiles('dist/assets/**'),
  'dist/assets')` serves `dist/assets/app.3f9a1c.js` at
  `/assets/app.3f9a1c.js`. No route looks up a file from the request's
  path, so a request can't reach anything outside the set. The guide
  [Serve a frontend build](../guides/serve-a-frontend-build.md) shows
  how to use it with Vite.
- **A route on its own** is a [`Route`](#Route). Use it to build links, or in a
  router of your own ([A router of your own](#route-index)). A helper
  that takes any matched request takes a `Message` (headers and body),
  or is generic, `Request<$Params>`. [`Handler`](#Handler) names a handler's type.

#### Middleware {#middleware}

Code that runs around handlers (such as a sign-in check, a timer, or
code that catches a failure) is a **middleware**. A middleware is a handler with
an extra parameter, `next`, before its context. `next` is the handler
that the middleware passes the request to: `(request: Request, response:
Response, next: Handler<UserContext>, context: Context):
Result<Response, Error>`. If a middleware doesn't read the context, leave
the parameter out, as for a handler. A middleware can do these things:

- **Stop the request**: return or fail without calling `next`.
- **Run code after the handler**: write the code after the call to
  `next`.
- **Catch the handler's failure**: use `.catch` on what `next`
  returned.

A middleware is a plain function, so a test can call it with a `next` of its
own. The standard library exports no type for it.

- **[`Routes.addMiddleware`](#Routes.addMiddleware) runs the middleware around the routes added after it,
  and only those.** Middleware runs in the order it's written. In
  `Routes.create(Context).add('GET', '/',
  handleHome).addMiddleware(timed).addMiddleware(requireUser).add('GET',
  '/account', handleAccount)`, `/` runs no middleware, and `/account` runs
  `timed`, then `requireUser`, then the handler. Each route keeps the
  middleware above it, composed once, when the table is built. A middleware
  therefore costs one call per request and nothing more.
- **A middleware changes the context by building a context type that the app
  declares**: `type UserContext extends Context = { user: User };`,
  then `next(request, response, UserContext({ ...context, user }))`.
  Because of `extends`, a handler written for a `Context` still takes
  a `UserContext`. A check that adds no field still makes a type of
  its own (`type AdminContext extends UserContext = {};`,
  `next(…, AdminContext({ ...context }))`). Records are nominal, so
  only that middleware makes one.
- **The table carries both contexts, `Routes<$Given, $Inner>`**: the
  one that `dispatch` is given, and the one that a route added now
  receives. `Routes.create(Context)` is a `Routes<Context, Context>`
  (`Routes<Context>` for short, because `$Inner` defaults to
  `$Given`). `addMiddleware` changes `$Inner` to the context that the middleware's
  `next` takes, and `add` checks each handler against `$Inner`.
- **You can add a handler that takes a `UserContext` only below the
  middleware that makes one.** Anywhere else is E0728, which names the middleware
  in scope that makes it, in the order to add it. The same rule
  applies to a middleware that is given a context it doesn't take.
- Middleware doesn't have to come before routes. A middleware that keeps the
  context's type (`timed`), written below some routes, doesn't cover
  those routes. A middleware that is generic in its context, `(…, next:
  Handler<$Context>, context: $Context)`, passes on whatever context
  it's given. A middleware written for a `Context` passes on a `Context`, and
  E0728 says so for the routes below it.
- **The handler's `params` come from its route's match of the request
  that a middleware passes on.** A middleware can change the headers or the body.
  It can also change the path to another path that its route takes,
  and the handler then gets the values from that path. A middleware that
  passes on a path its route doesn't match panics, and the panic names
  the route and the path. To answer another path, use a redirect.
- **A request that no route takes runs no middleware**: it fails immediately
  with `NotFound` or `MethodNotAllowed`, so a 404 doesn't cost a
  session read. Put code for every request, matched or not, in
  `onRequest`, around `dispatch`. Examples are security headers on a
  404, timing, rate limits, and a CORS preflight.
- **WebSocket and event-stream routes are `GET` routes**, so their
  middleware runs around the handshake. The handler passes the context that
  the middleware made to `upgrade` or `setEventStream`. Middleware
  doesn't run for a connection's events, and the handler must still call
  a session's `guard` itself.

**If a group of routes needs more time or memory than the rest, use a
middleware** that calls [`@skate.process.setLimits`](process.md#setLimits) before `next`. The middleware
can raise a limit up to the `maximum` that the profile's `[limits]`
gives in `skate.toml` (`time = { default = '30s', maximum = '2m' }`).
Every other route keeps the default:

```sk8
import @skate.process [setLimits];
import @skate.timestamp [Duration];

type Context = {};

constant allowLongReports = (
    request: Request,
    response: Response,
    next: Handler<Context>,
    context: Context,
): Result<Response, Error> => {
    setLimits(time = Duration.fromMinutes(2));
    return next(request, response, context);
};

constant showReport = (
    request: Request<{ year: integer }>,
    response: Response,
    context: Context,
): Result<Response, Error> => ok(response.setText(`the report for {request.params.year}`));

constant reports = Routes.create(Context).addMiddleware(allowLongReports).add('GET', '/:year', showReport);
```

#### Groups of routes {#route-groups}

[`Routes.addRoutes`](#Routes.addRoutes) adds every route of another table, under a prefix:
`routes.addRoutes(group, prefix = '/admin')`. Each route runs inside
the group's own middleware, and those run inside the middleware above
`addRoutes`.

- The routes are **flattened into the one table**, so the most
  specific route still wins. `finish` refuses two routes that conflict
  (E0692) across groups as it does within one group, and labels each
  `addRoutes` that a route came through. Add a group without finishing
  it: you finish only the table that holds it. The `group` must be
  made for exactly the context that the middleware above `addRoutes`
  passes on (E0728 otherwise).
- **The prefix is fixed segments**, which start with `/` and don't end
  with one. If a group shares middleware but no path, leave the prefix out.
  A parameter, a wildcard, or a group in a prefix is E0765, because a
  route's parameters are checked where the route is added. Write
  `:org` in each route's own pattern instead. Groups can be nested,
  and their prefixes are joined.
- **A group's routes keep its `checkOrigin`**, so
  `Routes.create(Context, checkOrigin = false)` for webhooks stays
  unchecked inside a table that checks.

#### A router of your own {#route-index}

`Routes` is written in Skate, on top of [`RouteIndex`](#RouteIndex), which does the
lookup. You can build a router of your own the same way, with the same
rules and speed: the most specific route wins, two routes that
conflict are refused as the program loads (E0692), and `GET` answers
`HEAD`.

- **[`RouteIndex.add`](#RouteIndex.add) takes a method, a [`Route`](#Route), and a value of the
  router's own**, which is a handler or a position in the router's
  arrays. It also takes the line that added the route. The router's
  own `add` reads that line with `SourceLocation.readCaller()`, so a
  conflict points at the app's code.
- **[`RouteIndex.finish`](#RouteIndex.finish) checks the routes and makes a
  [`RouteMatcher`](#RouteMatcher).** Its [`RouteMatcher.find`](#RouteMatcher.find) gives the value of the
  route that takes a request, or fails with [`NotFound`](#NotFound) or
  [`MethodNotAllowed`](#MethodNotAllowed). `find` doesn't check the origin: call
  `request.checkOrigin()` after a route is found, as `dispatch` does.
- **A handler gets its typed values from `route.match(request)`.**
  Call it in a closure made in the router's generic `add`, where the
  parameters' type is known. `match` reuses what `find` decoded from
  the same path, so a route is matched once per request.

[`RouteIndex`](#RouteIndex) shows a whole router for one app.

#### Cookies {#cookies}

`request.cookies` ([`Request`](#Request)) reads the cookies that a request
carries, [`Response.setCookie`](#Response.setCookie) sets one, and [`Response.removeCookie`](#Response.removeCookie)
tells the browser to forget one. **The defaults are the secure ones,
and you turn each off by name.** A combination that browsers drop
without a message panics, and the panic gives the rule. Both functions
are written in Skate, with `headers` and `addHeader`. They
percent-encode with [`Url.encodeComponent`](#Url.encodeComponent) and [`Url.decodeComponent`](#Url.decodeComponent).
For a session, which is kept on the server under a cookie, use
[`@skate.session.SessionStore`](session.md#SessionStore).

#### Event streams {#event-streams}

**An event stream (server-sent events) is like a WebSocket that
receives nothing from the client.** It's a `text/event-stream`
response that the server keeps open on its own threads. No worker
waits on it, and the server sends what the program sends to it. A
browser needs only `new EventSource(url)` to read one, and reconnects
by itself when the stream ends. That makes it the simplest way to push
data to a page, such as a progress bar, a feed, or a count. The
stream's handler is called when the stream opens and when it closes,
each time in a short, separate call. A group
([`@skate.http.groups.ConnectionGroups`](http/groups.md#ConnectionGroups)) sends to a stream as it sends
to a WebSocket.

```sk8
import @skate.http.groups [ConnectionGroups];

type Context = { groups: ConnectionGroups };

type Progress = { done: integer, total: integer };

// Where the import has got to, then whatever the group sends after it.
constant watch = (stream: EventStream, importId: integer, context: Context): Result<integer, Error> => {
    context.groups.add(stream, `import:{importId}`);
    try stream.sendJson(Progress, Progress({ done: 0, total: 100 }));
    return ok(importId);
};

constant progressFeed = EventStreamHandler.create(onOpen = watch);

// `GET /imports/:id/progress`: an ordinary request that returns.
constant handleProgress = (
    request: Request<{ id: integer }>,
    response: Response,
    context: Context,
): Result<Response, Error> =>
    ok(response.setEventStream(request, progressFeed, context, request.params.id));

// Wherever the import gets on, with no run per page watching it.
constant reportProgress = (context: Context, importId: integer, done: integer): void =>
    context.groups.sendJson(`import:{importId}`, Progress, Progress({ done, total: 100 }));

constant pages = Routes.create(Context)
    .add('GET', '/imports/:id/progress', handleProgress)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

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

- **[`Response.setEventStream`](#Response.setEventStream) answers with an event stream**, and its
  handler is an [`EventStreamHandler`](#EventStreamHandler). The route's handler answers an
  ordinary request and returns, so the stream holds no worker, and
  `[limits] time` needs no exception. To refuse the stream, the
  route's handler fails, as for any request.
- **The state** is any `Data`, or `{}` when `setEventStream` is given
  none. The server keeps it frozen (nothing can change it), with the
  context and the request. Its size is limited by
  **`websockets.state`**, the same limit as for a WebSocket's state.
  A function or a `Database` in the state is
  refused (E0416). A context that contains a `Lock` that is still held
  panics, and the panic names where the lock is.
- **The server writes each message as one event**: a `data:` line for
  each line of the text, then a blank line. The browser's `onmessage`
  therefore gets the whole text, with its line breaks (each written as
  `\n`, and an empty last line kept).
- **The server does the rest of the format.** It first sends a
  `retry:` of one to five seconds, different for each stream, so that
  browsers don't all reconnect at the same moment after a reload. When
  it has written nothing for `eventStreams.ping` (30 seconds), it
  sends a comment line, which the browser ignores. The comment line
  stops a proxy from closing the stream as idle, and lets the server
  find a client that has gone without closing the connection.
- **There is no `id:` and no replay.** The server stores nothing, so
  it couldn't resume from a browser's `Last-Event-ID`. If an app sends
  the messages that a client missed, it does so in `onOpen`, and reads
  what it needs from `stream.request`. An `id` on `sendText` is
  **(later)**.
- **A browser reconnects to a stream that ended**, after the `retry:`
  time. When a page is finished with a stream, it must close its
  `EventSource`.
- **If a client falls more than `eventStreams.buffer` behind**
  (256KB), the server ends the stream and doesn't drop messages from
  it. It does the same if the client reads nothing for
  `eventStreams.ping`. The server drops the connection, and the
  client's `EventSource` reconnects and reads the current state.
- **If a function fails, or a state is over `websockets.state`**, the
  server logs it at `error` with its trace and ends the stream.
  `onClose` still runs. The server logs each end that it chose itself:
  `GET /imports/7/progress closed after 4s: the client fell more than
  eventStreams.buffer (256KB) behind`. With `log.requests`, the log
  has a line when a stream opens (`GET /imports/7/progress 200 2ms`)
  and a line when it ends (`GET /imports/7/progress closed after
  12m31s: 310 sent`).
- **A reload ends the old version's streams, and a shutdown ends every
  stream**, as they close WebSockets. After a reload, the server
  spreads the ends evenly over 10 seconds, and ends each stream after
  the call in progress. `onClose` runs on the version that accepted the
  stream, and the browser reconnects to the version that is serving
  then.
- **Settings:** `[profiles.<name>.eventStreams]` has `maximum = 1024`,
  `buffer = '256KB'`, and `ping = '30s'`. The server reads each one
  once, when it starts, and refuses a reload that changes one. **The
  open-file check at start counts both tables**: it adds
  `websockets.maximum` and `eventStreams.maximum` to
  `server.connections.maximum` and the workers, and compares the total
  with the process's limit (E0735, which names each number and the
  `ulimit -n` or `LimitNOFILE=` line). The startup log gives the worst
  case and the idle figure: `event streams: up to 1024, at most 278MB
  (6MB when idle)`.
- **Origin** needs no check: a page on another site can't read the
  stream unless the app adds CORS headers.
- **To test an event stream**, use `connectEventStream(app, request)`
  from `@skate.test`. It sends `request` to the app and returns an
  `EventStreamClient`:
  `client.response` is what the app answered. If the app answered with
  a stream, `onOpen` has run. `client.received` is the data of every
  message so far, written in the stream's format and read back as a
  browser reads it. `client.close()` disconnects, as a closed tab
  does, and runs `onClose`. `client.closed` says whether either side
  has ended the stream. As for a `WebSocketClient`, the client reads
  what a group sends when the test next uses the client, and
  `[eventStreams] buffer` applies.

#### Cross-origin requests {#cross-origin}

**A `GET` must never change anything.** When a visitor follows a link
from any other site, the browser sends your site's cookies, and that
includes the `SameSite=Lax` session cookie. A page on another site can
therefore trigger a `GET` that deletes, buys, or signs out (cross-site
request forgery). Use a `POST`, `PUT`, `PATCH`, or `DELETE` for a
request that changes something, because the router checks those.

- **[`Router.dispatch`](#Router.dispatch) checks every request that a route takes, before
  the route's handler runs.** It uses [`Request.checkOrigin`](#Request.checkOrigin), and fails
  with [`Forbidden`](#Forbidden) (403) if another site's page sent the request. The
  router finds the route first. So a path that no route has is
  `NotFound`, and a path with no route for the method is
  `MethodNotAllowed`, as for any request. You don't put a token in
  forms: the check reads the headers that browsers send, as Go's
  `CrossOriginProtection` and Rails do.
- **`Routes.create(Context, checkOrigin = false)`** turns the check
  off for a whole table. Use it for an API that clients call with a
  token and not with cookies. You can't turn the check off for one
  route, and a client that isn't a browser already passes.
- A WebSocket's handshake is a `GET`, so
  [`@skate.http.websocket.Response.upgrade`](http/websocket.md#Response.upgrade) checks its `Origin` itself.

#### The client's address {#client-address}

**`request.clientAddress`** ([`Request`](#Request)) is who sent the request, as an
`IpAddress` (see [*IP addresses*](network.md#ip-addresses)). Use it
for a rate limit, a lockout, or a "signed in from" line. Behind a
reverse proxy, the peer (the machine that connected) is the proxy. It
adds the client's address in a header. But a client can write that
header too. If a server reads it unchecked (the leftmost
`X-Forwarded-For`), anyone can choose their own address. So **the
server reads no such header unless `skate.toml` names the proxies**:

- **By default the client is the peer**, and the server ignores
  `X-Forwarded-For` and `Forwarded`, whoever sends them. The first
  time after each start that the server ignores one, it logs a
  `warning`. The warning names the peer and the lines that would trust
  it: ``ignored `x-forwarded-for` from 127.0.0.1, which isn't a
  trusted proxy, so the client is 127.0.0.1; if that's your proxy,
  write `trustedProxies = ['127.0.0.1']` and `forwardedHeader =
  'x-forwarded-for'` under `[profiles.production.http]` (said once)``.
  If every visitor is `127.0.0.1`, this line tells you why.
- **From a trusted peer, the server reads the header from the right.**
  Each proxy appends the address it saw, so the server skips every
  address that is itself a trusted proxy, and takes the first that
  isn't. With `trustedProxies = ['127.0.0.1', '10.0.0.0/8']`,
  `x-forwarded-for: 6.6.6.6, 203.0.113.9, 10.1.2.3` from nginx on
  loopback is `203.0.113.9`; the client itself wrote `6.6.6.6`.
  Repeated header lines are one list, in order.
- **The client is the peer when the header gives no usable address**:
  the header is missing, or the entry is `unknown` or isn't a bare
  address. The value of `for=` can be quoted, bracketed, and carry a
  port: `for="[2001:db8::17]:4711"`. When every entry is a trusted
  proxy, the leftmost is the client. If a peer isn't in the list, the
  server ignores its header, whatever it sends.
- **The scheme comes from the profile, never from a header.** The
  server uses plain HTTP (a proxy terminates TLS), so a request
  straight from a client has `request.url.scheme` `'http'`. A request
  through a trusted proxy has the scheme that
  `[profiles.<name>.http] scheme` gives, `'https'` or `'http'`. That
  key is required beside `trustedProxies`. With `'https'`, the port is
  443 when `host` leaves it out.
- **The server never reads `x-forwarded-proto` or `forwarded`'s
  `proto=`.** A proxy passes on a client's own `x-forwarded-proto`
  unless you tell it to replace the header, and nothing shows who
  wrote one. So the proxy doesn't have to send either.
- **An address can carry the port that the proxy saw**
  (`x-forwarded-for: 203.0.113.9:4711`, `[2001:db8::17]:4711`), as
  some proxies write it. The client is the address without the port.
- **The host comes from the trusted proxy too.** `request.url.host`
  and `port` come from its `x-forwarded-host` (the last value), or,
  with `forwardedHeader = 'forwarded'`, from the `host=` of the
  client's element. They come from `Host` when the proxy sends
  neither, or when the peer isn't trusted. In every case, the server
  answers only a host that the profile lists in `[http] hosts` (421
  for any other, before `onRequest`). A `Secure` cookie or a link in a
  mail can therefore rely on `url`: the client can't choose a host
  that the site doesn't have.
- **A Unix socket has no address**, so `clientAddress` is `null` over
  one, unless `'unix'` is trusted and the proxy names a client. It's
  also `null` when that trusted proxy sends no header. It's never an
  invented address such as `127.0.0.1`, because code would count that
  address as one real client, and every visitor as that client.
- **A mapped peer is read as IPv4.** A dual-stack socket
  (`address = '[::]:8080'`) reports an IPv4 client as
  `::ffff:192.0.2.1`. The server changes this to `192.0.2.1`, for
  `clientAddress` and to match `trustedProxies`, and does the same for
  an address in the header. An `IpAddress` that you parse stays as
  written ([*IP addresses*](network.md#ip-addresses)).
- **In a test**, `Request.create('GET', '/', clientAddress =
  IpAddress.parse('203.0.113.9') ?? panic('an address'))` gives the
  request the address that the server would have worked out. By
  default it's `null`, and a forwarding header in the request is only
  a header. The `socket.request` of a WebSocket and the request of an
  event stream carry the address that their handshake had.
- **The address isn't in the request log**, because it's personal
  data. A proxy in front of the server can log it, where it means
  something.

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

- **A client is for one destination**: a scheme, a host, and a port,
  with no path. [`HttpClient.configure`](#HttpClient.configure) holds what belongs to that
  service, its key included. The key can therefore go only there,
  whatever a request's path says.
- **A request to send is a [`Request`](#Request).** Build it with
  [`Request.create`](#Request.create), as a test does, and give it a body with
  [`Message.setJson`](#Message.setJson), [`Message.setText`](#Message.setText), or [`Message.setForm`](#Message.setForm). The
  client never sends the request's `host` and `cookie` headers, so
  passing a handler's own request to `send` can't leak the visitor's
  cookies. Skate still warns if you pass that request on (L0011),
  because its other headers and its body are the visitor's too.
- **[`HttpClient.send`](#HttpClient.send) gives a `Result<Response, SendError>`**: a reply
  from 200 to 299, or a [`SendError`](#SendError). None of its failures carries an
  HTTP status. `answer` gives each a bare 500, because the service
  that failed isn't the visitor's. [`Response.decodeJson`](#Response.decodeJson) reads a
  reply's body.
- **A timeout is a `Duration`, 10 seconds by default**, for the whole
  exchange. It never goes past the request's own deadline, so an
  outbound call can't outlive the request that it serves. **Retries
  and redirects are off by default.**
- **The client asks for gzip and decompresses it.** A decompressed
  reply has no `content-encoding` or `content-length`, so the
  `Response` describes the body that it holds. A damaged reply is a
  `TransferError`. The client doesn't ask for any other coding. If a
  reply comes in one that it doesn't decode, the reply arrives as
  sent, header included, for `decompress` in `@skate.compression`.
- **The client always verifies TLS**, against the operating system's
  trust store, and you can't turn this off. It doesn't use proxies,
  whatever the environment says. The connection offers the hybrid
  post-quantum key exchange X25519MLKEM768 first. A server without it
  answers with X25519, in the same round trip.
- **Every exchange is logged** with its method, destination, status,
  and duration (`POST https://api.stripe.com 200 312ms`): at `debug`
  for a 2xx, and at `warning` otherwise.
- **Tests never reach the network.** `intercept(client, handler)` from
  `@skate.test` answers a client's requests with the test's own
  handler, `(request, response) => response`, for the rest of that
  test. `readRequests()` lists the requests as they were sent, with
  the client's headers added and the destination in the URL. Under
  `skate test`, a client that isn't intercepted refuses to send.

## Types {#types}

### Method {#Method}

```sk8
type Method = 'GET' | 'HEAD' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'OPTIONS' | 'QUERY'
```

The methods a request can have. `QUERY` (a `GET` with a body) is still
a draft. The server answers any other method with 501 and doesn't call
`onRequest`. `request.method == 'POTS'` is an error when the program
is checked.

### Headers {#Headers}

```sk8
type Headers = native
```

A message's header names and values. A name can repeat (`set-cookie`
must, because its values can't be joined with commas), so `get` gives
the first value and `getAll` gives every value. Names are lowercase,
and lookups ignore case. You read headers here, and change them only
through the message they belong to, with [`Message.setHeader`](#Message.setHeader),
[`Message.addHeader`](#Message.addHeader), and [`Message.removeHeader`](#Message.removeHeader). There is no `[ ]`,
because indexing would give the first of several values and not say
so. Write headers from a record, as you write a `Map`: `Headers({
'content-type': 'application/json' })`. A name or value that
[`Message.setHeader`](#Message.setHeader) refuses panics here too. A header that only a
response can't set doesn't panic here: the server refuses it, answers
500, and logs why.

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

Every name in the headers, lowercase, in the order each first arrived.
It's called `keys`, as a `Map`'s is, because headers are keyed, and
`get` and `has` already read like a map's.

### Query {#Query}

```sk8
type Query = native
```

A URL's query parameters. A name can repeat (`?tag=a&tag=b`), so `get`
gives the first value and `getAll` gives every value. **A trailing
`[]` is removed from a name**, so `?filter[]=a&filter[]=b` and
`?filter=a&filter=b` both give `getAll('filter')` two values. Names
are case-sensitive, unlike header names, so `Query` is a type of its
own. Write a query from a record, as you write a `Map`:
`Query({ tag: 'new' })`.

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

Every name in the query, in the order each first arrived.

#### decode {#Query.decode}

```sk8
constant decode = (self: Query, $Params: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Params> | null = null, maxFields: integer = 1000): Result<$Params, InvalidQuery>
```

The query read into a `$Params`, as a form is. Text is read as the
field's type, and a name given more than once fills an array field. An
`integer` has one spelling, as in a route's path, so that one page has
one URL: `?page=2` fits, and `02`, `2.0`, `2e0`, and `+2` don't. (A
`float` field takes any number.) `decode` reports every parameter that
doesn't fit at once, up to `maxIssues`, in an `InvalidQuery` (400)
whose issues name the parameters: `request.url.query.decode(type {
page: integer })`.

**A form has at most `maxFields` fields, whether it's sent by `GET` or
`POST`.** The limit is 1,000 by default. Here it counts the query's
name/value pairs (an empty one, as in `a=1&&b=2`, isn't a field). A
query with more is an `InvalidQuery` (400) that names `maxFields`,
before any of the query is read into the type. [`Request.decodeForm`](#Request.decodeForm)
refuses a body with too many fields in the same way. If a search form
has many filters, raise the limit for that query alone:
`request.url.query.decode(Filters, maxFields = 5000)`. `maxFields`
must be 1 or more, or the call panics. The server checks only the
query's length, as part of an 8KB target
([*The request's head*](../tools/request-lifecycle.md#head-limits)).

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

A request's address, split into its parts. `path` is decoded, so a
request for `/caf%C3%A9` has a `path` of `/café` and a `rawPath` of
`/caf%C3%A9`. Use `path` only to show the address. To match a path,
use a [`Route`](#Route), which splits `rawPath` into segments before it decodes
each one, so `%2F` stays inside its segment. The server uses HTTP
without TLS, so `scheme` is `'http'`, except for a request through a
trusted proxy ([The client's address](#client-address)). Written as
text, a `Url` is `scheme://host[:port]path[?query]`.

- `scheme: string`: `'http'` or `'https'`.
- `host: string`: The host.
- `port: integer`: The port, or the scheme's own port when the URL names none.
- `path: string`: The path, decoded. Use it to show the path, not to match it.
- `rawPath: string`: The path as it arrived, still percent-encoded.
- `query: Query = Query({})`: The query's parameters, decoded.
- `rawQuery: string = ''`: The query as it arrived, still percent-encoded.
- `getter destination: string`: The URL's scheme, host, and port, without the path:
  `scheme://host[:port]`. The port is left out when it's the
  scheme's own. `HttpClient.configure` takes a destination in this
  form, and `[network] destinations` in `skate.toml` lists them.

#### Url.parse {#Url.parse}

```sk8
constant Url.parse = (text: string): Result<Url, InvalidUrl>
```

`text` read as an absolute `http` or `https` URL, such as a webhook
address that a customer gave:
`try Url.parse(subscription.webhookUrl)`. The host is lowercased, and
the path is `/` when none is given. `Url.parse` refuses a user name or
password in the URL (`https://user:secret@…`), a fragment (`#…`), and
any other scheme. It reads the host as the server reads a request's
`Host`: a name, or an IPv6 address in brackets, then an optional port.
A name has ASCII letters, digits, `-`, `.`, and `_`, with no empty
part between its dots (one dot can end it). A port is 1 to 65535,
written without a sign or a leading zero.

#### Url.encodeComponent {#Url.encodeComponent}

```sk8
constant Url.encodeComponent = (text: string): string
```

`text` made safe for one part of a URL, or for a cookie's value. RFC
3986's unreserved characters (letters, digits, `-`, `.`, `_`, and `~`)
stay as they are, and every other byte of the text's UTF-8 is written
`%XX`. [`Response.setCookie`](#Response.setCookie) encodes a value with this function.

#### Url.decodeComponent {#Url.decodeComponent}

```sk8
constant Url.decodeComponent = (text: string): string | null
```

The text that [`Url.encodeComponent`](#Url.encodeComponent) encoded, decoded again: each `%XX`
is a byte. The result is `null` when an escape is broken or the bytes
aren't UTF-8. A `+` stays a `+`. `request.cookies` decodes a value
with this function.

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

The parts that a request and a response have in common: the headers
and the body. The functions that read the body's format and change a
header are declared once, on `Message`, so both types have them. A
function that needs only these two parts takes a `Message`, and
accepts either type.

- `headers: Headers = Headers({})`: The headers, read with `get` and changed with [`Message.setHeader`](#Message.setHeader).
- `body: bytes = bytes('')`: The body, as bytes. To read text from it, use
  `string(message.body)`, which returns a `Result` because bytes
  might not be UTF-8.
- `getter bodyFormat: BodyFormat | null`: The format of the body, from the message's `content-type`. It's
  `null` when the message names no type, or a type that neither
  reader handles. Media types are compared without case and without
  their parameters, so `Application/JSON` and
  `application/x-www-form-urlencoded; charset=utf-8` are both
  recognised. Use this property so that each app doesn't have to
  parse `headers.get('content-type')` itself.

#### setHeader {#Message.setHeader}

```sk8
constant setHeader = (self: $M extends Message, name: string, value: string): $M
```

A copy with the header `name` set to `value`, in place of any values
it had. The function copies the message and doesn't change it, and the
signature says so: `self`, not `mutable self`.

It returns the type it was called on, so calls chain and a `Response`
stays a `Response`. `self: $M extends Message` declares that once, for
every message type. [`Message.addHeader`](#Message.addHeader) and [`Message.removeHeader`](#Message.removeHeader) do
the same.

**A header that the server couldn't send panics**, and the panic names
the header and says why. A name must have only letters, digits, and
`-` (HTTP allows ``!#$%&'*+.^_`|~`` too). A value can't hold a control
character other than tab, such as a line break. If text from a request
goes in a header, encode it first, with [`Url.encodeComponent`](#Url.encodeComponent).

**A response also panics if it sets a header that the server writes
itself**, because these headers frame the body or describe the
connection: `content-length`, `transfer-encoding`, `trailer`,
`connection`, `keep-alive`, `proxy-connection`, and `te`. When a
client sends a request, it leaves them out.

#### addHeader {#Message.addHeader}

```sk8
constant addHeader = (self: $M extends Message, name: string, value: string): $M
```

A copy with `value` added under the header `name`, after the values it
had. Use it for a header that repeats, such as `set-cookie`. It panics
where [`Message.setHeader`](#Message.setHeader) does.

#### removeHeader {#Message.removeHeader}

```sk8
constant removeHeader = (self: $M extends Message, name: string): $M
```

A copy without the header `name`. The initial response's
`x-content-type-options` can be removed this way, like any header.

#### setJson {#Message.setJson}

```sk8
constant setJson = (self: $M extends Message, $Value: type extends Data, value: $Value): $M
```

A copy with `value` as the body, written as a `$Value` in JSON, as
`Json.encode` writes it, with `application/json`. It works on a
response, or on a request to send. A response keeps its status, as for
`setHtml` and `setText`. To set another, use `setStatus`:
`response.setStatus(Status.created).setJson(Order, order)`.

#### setText {#Message.setText}

```sk8
constant setText = (self: $M extends Message, content: string): $M
```

A copy with `content` as the body, with `text/plain; charset=utf-8`.

#### setForm {#Message.setForm}

```sk8
constant setForm = (self: $M extends Message, $Value: type extends Data, value: $Value): $M
```

A copy with `value` as the body, written as a urlencoded form, with
`application/x-www-form-urlencoded`. Payment and sign-in services
often take this format. The form has the fields of a `$Value`, as
`Json.encode` writes them:
`{ amount: 2000, card: { number: '4242…' } }` is
`amount=2000&card[number]=4242…`. An array repeats its name, and a
`null` field is left out. `value` must be a record. If it holds a
`FormFile`, it's written as `multipart/form-data` instead, as a
browser sends an upload, with each file in a part of its own.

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

A request, with the values its route matched in `params`. A route
`/entries/:id` gives a `Request<{ id: integer }>`, whose
`request.params.id` is an `integer`. A request that no route has
matched is a plain `Request`, which is a `Request<{}>`.

`cookies` holds the cookies that the request carries, by name, with
percent-decoded values: `request.cookies['theme'] ?? 'light'`. A
browser sends the most specific cookie first, and when a name repeats,
`cookies` keeps the first. It leaves out a value that isn't valid
percent-encoding, and every later cookie of that name. The first
cookie is the one that the site set, and a later one can be another
site's, because a subdomain can set a cookie for its parent. It also
leaves out a name that [`Response.setCookie`](#Response.setCookie) couldn't write (letters,
digits, `-`, `_`, and `.` are allowed). The cookies are read once, the
first time the program asks for them.

`clientAddress` is who sent the request: the address that connected.
When that address is a proxy that `trustedProxies` in `skate.toml`
lists, `clientAddress` is the client that the proxy names in its
`forwardedHeader`. The server ignores the header from any other peer,
because anyone can write one. `clientAddress` is `null` when there is
no address to give: over a Unix socket with no trusted proxy, or for a
request made with `Request.create` without one
([The client's address](#client-address) has every rule).

- `method: Method`: The method it was sent with.
- `url: Url`: The address it was sent to.
- `params: $Params`: The values its route matched, read into the handler's type.
- `clientAddress: IpAddress | null = null`: Who sent it, or `null` when there's no address to give.
- `getter cookies: Map<string, string>`: The cookies the request carries, by name, with percent-decoded
  values.

#### Request.create {#Request.create}

```sk8
constant Request.create = (method: Method, path: string, query: Query = Query({}), headers: Headers = Headers({}), body: bytes = bytes(''), params: $Params extends Data = {}, clientAddress: IpAddress | null = null): Request
```

A request that the program builds, to send with an `HttpClient`, or
for a test to call `onRequest` with. `path` is the path as sent,
starting with `/`. It can carry a query (`'/users?page=2'`), which is
split up as the server splits one, and `query` adds parameters after
it.

The path is a URL Pattern, as a route's is. Its parameters are filled
from `params`, each value escaped for its segment, as [`Route.fill`](#Route.fill)
fills them, and the same values are refused: `Request.create('POST',
'/v1/payment_intents/:id/capture', params = { id: intent.id })`.
`skate check` checks the names in a literal path against `params`
(E0691). A query after `?` isn't treated as a pattern.

The host is the `host` header's, if you give one, but a client sends
to its own destination whatever the request says. `clientAddress` is
who a test's request is from, as the server would have worked it out:
`clientAddress = IpAddress.parse('203.0.113.9') ?? panic('an
address')`. A client doesn't send it.

#### decodeForm {#Request.decodeForm}

```sk8
constant decodeForm = (self: Request<$Params>, $Form: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Form> | null = null, maxFields: integer = 1000): Result<$Form, UnsupportedMediaType | InvalidForm | InvalidBody>
```

The body read as an HTML form into a `$Form`. The request must say
that its body is a form: `content-type:
application/x-www-form-urlencoded`, or `multipart/form-data`, which a
form with a file input sends (`<form method="post"
enctype="multipart/form-data">`).

Form values arrive as text. `decodeForm` reads them into the field's
type as `Json.decode` reads text into one: `'42'` fits an `integer`
field, and `'x'` fails with an `InvalidBody` that names the field. A
name given more than once fills an array field. A trailing `[]` is
removed from a name, so `tag[]=a&tag[]=b` and `tag=a&tag=b` are the
same.

A file arrives in a `FormFile` field, from a multipart body only. If
the same field is sent urlencoded (a form without its `enctype`), it's
an issue that says to add the `enctype`. An input left empty is `null`
for a `FormFile | null` (its default). For a `FormFile`, it's an issue
that says to choose a file. It's never a file of no bytes. A file sent
for a text field, and text sent for a file field, are each an issue
that says which was sent.

As for `decodeJson`, every issue is reported, up to `maxIssues`. The
`rules` are checked after the form fits its type.

**A form has at most `maxFields` fields**, 1,000 by default. The limit
counts the name/value pairs of a urlencoded body, or the parts of a
multipart one, where each file is a part. A client can send a field at
little cost, but the server has to keep it. So a body with more fields
is an `InvalidForm` (400), before any of it is read into the type. If
a form sends more, such as an admin page that edits many rows at once,
raise the limit for that form alone:
`request.decodeForm(Prices, maxFields = 5000)`. `maxFields` must be 1
or more, or the call panics. A form sent by `GET` arrives in the query
instead, and [`Query.decode`](#Query.decode) takes the same `maxFields`.

#### decodeJson {#Request.decodeJson}

```sk8
constant decodeJson = (self: Request<$Params>, $Body: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Body> | null = null): Result<$Body, UnsupportedMediaType | InvalidJsonBody | InvalidBody>
```

The body read as JSON into a `$Body`, as `Json.decode($Body, body)`
reads it. The request must say that its body is JSON, with a
`content-type` of `application/json` or any `…+json` type. Otherwise
it's an `UnsupportedMediaType`. Text that isn't JSON is an
`InvalidJsonBody`. Only a request that your app received has these
readers, because their failures are the client's mistakes, and
`answer` sends those back to the client.

A body that doesn't fit is an `InvalidBody` with every issue, up to
`maxIssues` (`null` for every one). If you give `rules` (a
`Validator`), a body that fits is then checked against them. Every
broken rule is an issue of the same `InvalidBody`:
`request.decodeJson(NewEntry, rules = entryRules)`.

#### checkOrigin {#Request.checkOrigin}

```sk8
constant checkOrigin = (self: Request<$Params>): Result<void, Forbidden>
```

Refuses a request that changes something (any method but `GET`,
`HEAD`, and `OPTIONS`) if another site's page sent it. The browser
would attach this site's cookies, so a form on another site could act
as the visitor (cross-site request forgery, or CSRF). These are the rules, in
order:

- An `Origin` listed in `skate.toml`'s `[http] trustedOrigins` passes.
- If the browser sent `Sec-Fetch-Site`, it must say `same-origin` or
  `none` (the address bar or a bookmark).
- If it didn't, `Origin` must be the request's own scheme, host, and
  port (`request.url.destination`). Behind a trusted proxy, the
  scheme is the one that `skate.toml` gives, and the host is the one
  that the proxy forwards. An `http` page therefore can't post to the
  `https` site.
- A request with neither header isn't from a browser (it's a webhook
  or `curl`), so it passes.

The error is logged as a `warning` with the method, the path, and the
header that failed: `refused a cross-origin request: POST /entries
(sec-fetch-site: cross-site)`.

[`Router.dispatch`](#Router.dispatch) calls this for every request that a route takes. If
you dispatch by hand, call it yourself: `try request.checkOrigin();`.
It's written in Skate, and reads the request's headers.

### SameSite {#SameSite}

```sk8
type SameSite = 'Strict' | 'Lax' | 'None'
```

The `SameSite` attribute, which says whether a browser sends a cookie
with a request that another site started. With `Lax`, the default, the
browser sends it with a top-level link, but not with a form posted
from another site.

### Response {#Response}

```sk8
type Response extends Message = {
    status: integer = 200,
}
```

A response: a [`Message`](#Message) with a `status`, 200 by default. The server
gives `onRequest` an initial response, which carries the project's
defaults, and `onRequest` returns a response derived from it. Derive
one with [`Response.setHtml`](#Response.setHtml), [`Message.setJson`](#Message.setJson), [`Message.setText`](#Message.setText),
[`Response.setBody`](#Response.setBody), [`Response.setFile`](#Response.setFile), [`Response.setStatus`](#Response.setStatus),
[`Response.redirect`](#Response.redirect), and the header functions. Each returns a copy.

#### setHtml {#Response.setHtml}

```sk8
constant setHtml = (self: Response, body: Html<{}>): Response
```

A copy with the page as the body, with `text/html; charset=utf-8`.

#### setBody {#Response.setBody}

```sk8
constant setBody = (self: Response, body: bytes, contentType: string): Response
```

A copy with binary content as the body, with the content type given:
an image, a PDF, or a download. `response.setBody(thumbnail.toJpeg(),
'image/jpeg')`. For an XML document, get the bytes from
[`@skate.xml.Xml.toBytes`](xml.md#Xml.toBytes), and send them with the document's own type,
or with `application/xml` when it has none: `response.setBody(try
feed.toBytes(), 'application/atom+xml')`. A content type that holds a
control character panics, as a header's value does in
[`Message.setHeader`](#Message.setHeader).

**A type that a browser would run as a page is sandboxed.** These
types are `text/html`, `application/xhtml+xml`, `image/svg+xml`,
`application/xml`, `text/xml`, and any `…+xml` type, compared without
case and without parameters. For them, the response also carries
`Content-Security-Policy: sandbox`, beside any policy it already has.
The browser shows the body but runs none of its script. It treats the
body as from another site, so the body can't reach the visitor's
cookies.

Bytes given to `setBody` are often a visitor's upload, and a
[`FormFile`](#FormFile)'s `clientType` is whatever the visitor said. Without the
sandbox, an SVG with a script in it, sent back as `image/svg+xml`,
would run as this site. To send a page that the program makes, use
[`Response.setHtml`](#Response.setHtml), which isn't sandboxed. (The development server
warns the first time `text/html` goes through `setBody`.) To send an
embedded file, use [`Response.setFile`](#Response.setFile), which isn't sandboxed either.

#### setFile {#Response.setFile}

```sk8
constant setFile = (self: Response, file: EmbeddedFile, request: Request<$Params>, contentType: string | null = null, immutable: boolean = false): Response
```

A copy with `file` as the body, ready for a browser to keep. `file` is
embedded with `embedFile` or `embedFiles`. If `request` says that the
browser already has this version, the response is `304 Not Modified`
with no body. A route added with [`Routes.addFile`](#Routes.addFile) answers with this
function. Call it yourself in a handler that chooses the file or adds
more to the response, such as a manual sent as a download:

```sk8
import @skate.embed [EmbeddedFile];

constant sendManual = (manual: EmbeddedFile, request: Request, response: Response): Response =>
    response.setHeader('content-disposition', 'attachment').setFile(manual, request);
```

**The content type comes from the file's extension**, from a short
table: `css`, `js`, `html`, `json`, `svg`, `png`, `woff2`, and the
others that a site's pages link to. `skate explain E0693` lists all 25.
The extension is compared without case, and the `text/` types get
`charset=utf-8` (`.css` is `text/css; charset=utf-8`). For an
extension that isn't in the table, or to use another type, give
`contentType`.

**An extension that isn't in the table, with no `contentType`, is an
error from `skate check` when it can trace the file to its
`embedFile`** (E0693). When it can't, because the program chooses the
file while it runs, the file is sent as `application/octet-stream`. A
browser saves that type as a download and doesn't show or run it.
There is no error then, because a response can't fail after the
request has come.

The response carries these headers:

- **An `ETag`**: the first 16 bytes of the file's `hash`, in
  hexadecimal and quotes. Every server and every build of the same
  bytes gives the same tag.
- **`Cache-Control: no-cache`**: the browser keeps a copy, and asks
  each time whether it's current.
- With **`immutable = true`**, `Cache-Control: public,
  max-age=31536000, immutable` instead: the browser keeps the file for
  a year and doesn't ask. Use it for a file whose path changes with
  its contents, such as a build's `app.3f9a1c.css` or the path that
  `file.toHashedPath()` gives. You say it in the call, and `setFile`
  never guesses it from the name.

A request whose `If-None-Match` names the tag (or `W/` and the tag, or
`*`) gets **`304 Not Modified`** with the same headers and no body. A
`HEAD` request gets the same headers, and the server sends no body.
There is no `Last-Modified`, because an embedded file has no reliable
date. There are no ranges: a request for part of the file gets all of
it. An embedded `.html` or `.svg` file isn't sandboxed as in
`setBody`: it's the program's own, so it runs its script. `setFile` is
written in Skate, with `setHeader`, `setStatus`, and a form of
`setBody` that has no sandbox.

#### setStatus {#Response.setStatus}

```sk8
constant setStatus = (self: Response, code: integer): Response
```

A copy of the response with another status. It's named as `setHeader`
is, because `status` is the field it changes.

#### setCookie {#Response.setCookie}

```sk8
constant setCookie = (self: Response, name: string, value: string, maxAge: Duration | null = null, path: string = '/', domain: string | null = null, secure: boolean = true, httpOnly: boolean = true, sameSite: SameSite = 'Lax'): Response
```

A copy that sets a cookie. It adds a `Set-Cookie` header, in place of
one that this response already has for the same name, path, and
domain. The defaults are the secure ones, and you turn each off by
name: the browser sends the cookie over HTTPS only, hides it from the
page's scripts, doesn't send it with a form posted from another site,
and sends it for every path on this host only. `maxAge` is how long
the browser keeps the cookie, and `null` keeps it until the browser
closes. The value is percent-encoded ([`Url.encodeComponent`](#Url.encodeComponent)), so any
text is safe, and `request.cookies` decodes it.

A combination that a browser would drop without a message panics, and
the panic names the rule. These combinations panic:

- A name that isn't a cookie name. Use letters, digits, `-`, `_`, and
  `.`.
- A path that doesn't start with `/`.
- A path or domain that holds `;` or a control character (such as a
  line break, which no header can hold).
- A `__Host-` name without `secure`, with a path other than `/`, or
  with a domain.
- A `__Secure-` name without `secure`.
- Either prefix in other capitals (`__host-`). Some browsers apply the
  prefix's rules to it, and others don't.
- `sameSite = 'None'` without `secure`.
- A `Set-Cookie` line over 4096 bytes, with the name, the encoded
  value, and the attributes together. A browser doesn't promise to
  keep more.

`setCookie` is written in Skate, with `headers` and `addHeader`.

#### removeCookie {#Response.removeCookie}

```sk8
constant removeCookie = (self: Response, name: string, path: string = '/', domain: string | null = null, secure: boolean = true): Response
```

A copy that tells the browser to forget a cookie: it sets the same
cookie with no value and `Max-Age=0`. `path`, `domain`, and `secure`
must be the ones that the cookie was set with, or the browser keeps
it.

#### redirect {#Response.redirect}

```sk8
constant redirect = (self: Response, url: string, status: integer = Status.seeOther, otherSite: boolean = false): Response
```

A copy that sends the browser to `url`. The status is 303 See Other by
default, which is the right answer to a form: the browser follows with
a `GET`. `Status.temporaryRedirect` and `Status.permanentRedirect`
keep the method. Any other status panics. A `url` that's empty or
holds a control character, such as a line break, also panics. If text
from a request goes in the URL, encode it first with
[`Url.encodeComponent`](#Url.encodeComponent), or fill it into a route.

**`url` stays on this site unless `otherSite` is `true`.** Without it,
a URL panics if it has a scheme (`https://…`) or starts with two
slashes (`//host`, or `/\host`, which a browser reads the same). With
it, only `http:` and `https:` URLs are sent, and `javascript:`,
`data:`, and every other scheme panic. So a URL taken from a request,
such as where to go after signing in, can't send visitors to another
site (an *open redirect*). Check such a URL first, so that a bad one
gets a page and not a 500:

```sk8
// After signing in, on to `?next=/orders/7`: a path on this site,
// or else home.
constant afterSignIn = (request: Request, response: Response): Response => {
    constant next = request.url.query.get('next') ?? '/';
    constant local = next.startsWith('/') && next.startsWith('//') == false &&
        next.startsWith('/\\') == false;
    return response.redirect((local) ? next : '/');
};
```

#### answer {#Response.answer}

```sk8
constant answer = (self: Response, failed: Error, format: 'text' | 'json' = 'text'): Response
```

Answers a failure. An `HttpError` gets its status and its message,
because the client caused the error and the message is written for the
client. Any other error gets a bare 500, because its message can say
more than a stranger should read (a query or a path). That message
goes to the log instead, under the request's reference, at the line
that called `answer`.

`format` is `'text'`, which sends the message as plain text, or
`'json'`, which sends RFC 9457 problem details
(`application/problem+json`): `{ "title": "Not Found", "status": 404,
"detail": "no entry 7" }`. For an `InvalidBody`, the JSON also has an
`errors` array, with each issue as `{ "pointer": "/name", "detail":
"can't be empty" }` (`{ "parameter": "page", … }` for an
`InvalidQuery`). A 405 carries an `allow` header that lists the
methods the page answers. A [`TemporaryError`](#TemporaryError) carries a `retry-after`
header that says how many seconds to wait. A 500 never says why: as
text it has no body, and as JSON it's `{ "title": "Internal Server
Error", "status": 500 }`.

The format is a parameter, and `answer` doesn't read it from `Accept`,
because curl and fetch send `*/*`. An app that chooses writes the
condition: `response.answer(error, (request.bodyFormat == 'json') ?
'json' : 'text')`. `answer` takes no status: if a domain error should
be a 404, declare it as an [`HttpError`](#HttpError). Showing the details and the
error return trace in the body under the development profile is
**(later)**. An `'html'` format is also **(later)**.

#### decodeJson {#Response.decodeJson}

```sk8
constant decodeJson = (self: Response, $Body: type extends Data, maxIssues: integer | null = 100): Result<$Body, InvalidJson | DecodeError>
```

The reply's body read as JSON into a `$Body`, as `Json.decode` reads
it, whatever content type the reply was sent with. A body that doesn't
fit is a plain `DecodeError`, and text that isn't JSON is a plain
`InvalidJson`. These are the other service's mistakes, not the
mistakes of this request's client.

#### setEventStream {#Response.setEventStream}

```sk8
constant setEventStream = (self: Response, request: Request<$Params>, handler: EventStreamHandler<$Context, $State extends Data>, context: $Context, state: $State = {}): Response
```

Answers with an event stream: a 200 `text/event-stream` response that
the server keeps open. It has `cache-control: no-store`, and
`x-accel-buffering: no` so that nginx doesn't buffer it. After the
head is sent, the server gives the stream to `handler`, with `context`
and the first `state` (the empty record when there's nothing to keep).
A `GET` handler returns this response like any other, so no worker is
held while the stream is open. If you set the response's body again
afterwards, it's an ordinary response.

The server keeps `context`, `state`, and `request` with the stream,
frozen, for every event of it. The state is limited by
`websockets.state`. A context that holds something only this request can
use (a `Lock` it holds) panics, and the panic names where it is. When
`eventStreams.maximum` streams are open, one more is answered 503.

### BodyFormat {#BodyFormat}

```sk8
type BodyFormat = 'json' | 'form'
```

The reader that a body is for. `'form'` covers both encodings that a
browser sends, urlencoded and `multipart/form-data`, and `decodeForm`
reads both.

### FormFile {#FormFile}

```sk8
type FormFile = {
    clientName: string,
    clientType: string,
    contents: bytes,
}
```

A file sent in a form, `<input type="file" />`, as a field of the type
that [`Request.decodeForm`](#Request.decodeForm) reads. Declare the field as `FormFile`, as
`FormFile | null = null` for an input that can be left empty, or as
`FormFile[]` for `<input multiple />`, in the order sent. The file is
held in memory, within the profile's `limits.body`, which the server
enforces before the app runs (413). [Receiving a file](#uploads) shows
how to store one.

`clientName` and `clientType` are what the visitor's browser said, and
a visitor controls that. They arrive exactly as sent, except that
`%22`, `%0D`, and `%0A`, which are a browser's escapes for `"` and
line breaks, are decoded. Never use `clientName` as a path, because it
can be `../../etc/passwd`. Store the file under a name that the app
makes, and find out what the file is from its `contents`
(`Image.parse`). To limit its size, write a rule on `contents.length`.

- `clientName: string`: The file's name, as the visitor's browser gave it.
- `clientType: string`: The file's media type, as the visitor's browser gave it. Never
  send the file back with this type. If a visitor says `text/html`
  or `image/svg+xml` for a file that holds a script, the script runs
  as this site for whoever opens the file. [`Response.setBody`](#Response.setBody)
  sandboxes those types, but the fix is a type that the app chooses
  from the contents.
- `contents: bytes`: The file's bytes.

### Route {#Route}

```sk8
type Route<$Params> = native
```

A route: a path pattern in URL Pattern syntax (`/entries/:id`,
`:id(\d+)`, `*`, `{/:slug}?`, `:tag+`), whose values are read into
`$Params`. It matches a request's raw path segment by segment, so a
`%2F` stays inside its segment. If a value doesn't fit its type
(`/entries/abc`, or `042`, for an `integer`), the route doesn't match.
Most apps write routes in a `Routes` table. Use a route on its own to
build links (`fill`) or to dispatch by hand (`match`).

#### Route.create {#Route.create}

```sk8
constant Route.create = (pattern: string, $Params: type extends Data): Route<$Params>
```

A route for `pattern`, with its values read into `Params`. The fields
of `Params` are the pattern's names: `Route.create('/entries/:id',
type { id: integer })`.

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

The path for `values`, each percent-encoded:
`entryRoute.fill({ id: 7 })` is `'/entries/7'`. Every parameter needs
a value, except an optional one: `null` leaves it out.

**If a value's link wouldn't lead back to the route, `fill` panics**,
and the panic names the route, the parameter, and the value. For a
parameter, or an item of a repeated one, these values are `''` (an
empty segment), and `.` and `..` (which a browser resolves to another
folder, encoded or not). For `:name+`, it's an empty array. Check such
a value where it's chosen, such as at sign-up, so that it never
reaches a link.

### Handler {#Handler}

```sk8
type Handler<$Context> = (request: Request, response: Response, context: $Context) => Result<Response, Error>
```

A handler's type: a function that answers a request, given the app's
context. `Handler<UserContext>` is `(request: Request, response:
Response, context: UserContext) => Result<Response, Error>`. Any
function of that type is a handler, and you don't construct anything.
A function that leaves off the context,
`(request: Request, response: Response)`, is a handler too: the
context comes last so that a handler that doesn't need it can leave it
out. A middleware, which takes the handler it passes on to, writes
`next: Handler<UserContext>` ([Middleware](#middleware)).

### Routes {#Routes}

```sk8
type Routes<$Given, $Inner = $Given> = opaque(RouteList<$Given, $Inner>)
```

The routes of an app's router while you add them, each with a method,
a pattern, and a handler. Create a table with `Routes.create`, and
build it with `add`, `addFile`, `addMiddleware`, and `addRoutes`. Then
**`finish` it into the [`Router`](#Router) that dispatches**. `$Given` is the
context that `dispatch` is given. `$Inner` is the context that a
handler added now receives, after the middleware above it has run. Code
outside this file can read or build a `Routes` only through these
functions. `Routes` is written in Skate on top of a [`RouteIndex`](#RouteIndex),
which does the lookup, and you can write another router on it in the
same way.

#### Routes.create {#Routes.create}

```sk8
constant Routes.create = ($Context: type = type {}, checkOrigin: boolean = true): Routes<$Context, $Context>
```

An empty router, for handlers that are given a `Context`:
`Routes.create(Context)`. If you leave the context out, it's `{}`:
`Routes.create()` is a table for handlers that take no context, and
its `dispatch` is given none. `dispatch` refuses a request that
another site's page sent (`request.checkOrigin()`).
`checkOrigin = false` turns that off for the table's routes. Use it
for an API that no browser calls with its cookies.

#### finish {#Routes.finish}

```sk8
constant finish = (self: Routes<$Given, $Inner>): Router<$Given>
```

The [`Router`](#Router) that dispatches these routes, after a check of every pair
of routes for a method. Only a `Router` has `dispatch`. Two routes
**conflict** if one path could match both and neither is more
specific. `finish` then refuses the table with a panic that lists
every conflict at once, and names the two lines that added each one
(E0692). In a top-level constant, `constant pages =
Routes.create(Context).add(…).finish();`, that happens as the program
loads: the server doesn't start, a reload keeps the version that is
serving, and `skate test` runs no test. Don't finish a group that you
add with `addRoutes`; finish the table that holds it. The check is
[`RouteIndex.finish`](#RouteIndex.finish)'s: `finish` adds each route to a
`RouteIndex<integer>` at its position in the table.

#### add {#Routes.add}

```sk8
constant add = (self: Routes<$Given, $Inner>, method: Method, pattern: string, handler: (request: Request<$Params extends Data>, response: Response, context: $Inner) => Result<Response, Error>): Routes<$Given, $Inner>
```

A copy of the router with one more route, inside the middleware added
before it. The parameters' type is the handler's: `handleEntry`'s
`request: Request<{ id: integer }>` makes the `:id` of `/entries/:id`
an `integer`. The pattern's names must be the fields of that type
(E0690, E0691, when the program is checked). `add` doesn't look for
conflicts between routes, because `finish` does. If a handler takes a
context that the middleware above it doesn't make, that's E0728, which names
the middleware that makes it.

The handler is given the request that its middleware passes on, with its
route's values in `params`. A middleware can change the request's headers or
body. A middleware that passes on a request for a path the route doesn't
match panics, and the panic names the route and the path.

#### addMiddleware {#Routes.addMiddleware}

```sk8
constant addMiddleware = (self: Routes<$Given, $Inner>, middleware: (request: Request, response: Response, next: Handler<$Next>, context: $Inner) => Result<Response, Error>): Routes<$Given, $Next>
```

A copy in which the routes added after this run inside `middleware`. Middleware
runs in the order it was added. `middleware` is a handler with a `next`.
It's given the context that the routes above it receive, and calls
`next` with the context that the routes below it receive. It can
answer without calling `next`, run code after it, or `.catch` what it
returned. [Middleware](#middleware) has the rules. A middleware that also leaves off
`next` answers every request below it. The routes after it are given
the context that `dispatch` is given, because that's what
`Routes<$Given>` means.

#### addRoutes {#Routes.addRoutes}

```sk8
constant addRoutes = (self: Routes<$Given, $Inner>, group: Routes<$Inner, $Grouped>, prefix: string = ''): Routes<$Given, $Inner>
```

A copy with every route of `group` added, under `prefix`. Each route
runs inside the group's middleware, and those run inside this table's middleware
so far. `/users` in a group added with `prefix = '/admin'` is
`/admin/users`, and the group's `/` is `/admin`. The routes join this
table's, so the most specific still wins, and `finish` refuses two
that conflict across groups as it does within one.

`prefix` is fixed segments, which start with `/` and don't end with
one (a parameter, a wildcard, or a group in it is E0765). To add the
routes at their own paths, leave it out. `group` must be made for
exactly the context that the middleware above passes on (E0728 otherwise),
and its routes keep its `checkOrigin`.
[Groups of routes](#route-groups) has the rules.

#### addFile {#Routes.addFile}

```sk8
constant addFile = (self: Routes<$Given, $Inner>, path: string, file: EmbeddedFile, contentType: string | null = null, immutable: boolean = false): Routes<$Given, $Inner>
```

A copy with one more route, which serves `file`, embedded with
`embedFile`: `Routes.create(Context).addFile('/css/site.css',
stylesheet)`. It's `add` with a handler that calls [`Response.setFile`](#Response.setFile),
so the response is `setFile`'s (content type, `ETag`, `Cache-Control`,
and `304`). If a table needs something else, write the same `add`
yourself:

```sk8
import @skate.embed [EmbeddedFile];

// `routes.addFile('/css/site.css', stylesheet)`, written out.
constant addStylesheet = (
    routes: Routes<$Given, $Inner>,
    stylesheet: EmbeddedFile,
): Routes<$Given, $Inner> => routes.add(
    'GET',
    '/css/site.css',
    (request: Request, response: Response): Result<Response, Error> =>
        ok(response.setFile(stylesheet, request)),
);
```

`addFile` also makes checks when the table is built:

- **The route is at exactly `path`.** A parameter, wildcard, or group
  is refused (E0694). `finish` checks the route for conflicts as a
  `GET` route, which answers `HEAD` too (any other method gets
  `MethodNotAllowed`, with `Allow: GET, HEAD`).
- **A path computed from an embedded file is fixed too.** If every
  interpolation in a text template is a file's `name`, `path`, or
  `toHashedPath(…)`, as in `` addFile(`/{css.name}`, css) ``,
  `skate check` works out the path, such as `/app.3f9a1c.css`. It then
  checks that path for E0694 and for the pattern's syntax.
- **An extension that isn't in `setFile`'s table, with no
  `contentType`, is an error, never a guess.** It's E0693 when
  `skate check` can trace the file to its `embedFile`, and otherwise a
  panic when the table is built. So a top-level table stops the
  program from starting, and doesn't send the file as a download.

**To let a browser keep the file permanently**, serve it at the path
that contains its hash, which changes whenever the bytes do:
`` .addFile(`{css.toHashedPath()}`, css, immutable = true) ``. Link to
it with the same call
([`toHashedPath`](embed.md#EmbeddedFile.toHashedPath)).

#### addFiles {#Routes.addFiles}

```sk8
constant addFiles = (self: Routes<$Given, $Inner>, prefix: string, files: EmbeddedFile[], folder: string, contentTypes: Map<string, string> = Map(), immutable: boolean = false): Routes<$Given, $Inner>
```

A copy with one route for each file of `files`, added with
[`Routes.addFile`](#Routes.addFile). Each route is at the file's path, with `folder` and
its `/` removed from the front, under `prefix`. Use it for a frontend
build's output, because the browser asks for its chunks, fonts, and
source maps by names that the app never writes. With Vite's build in
`dist/`:

```text
import @skate.embed [embedFiles];

constant site = Routes.create(Context)
    .add('GET', '/', handleHome)
    .addFiles('/assets', embedFiles('dist/assets/**'), 'dist/assets', immutable = true)
    .addFiles('/', embedFiles('dist/*'), 'dist')
    .finish();
```

`dist/assets/app.3f9a1c.js` is served at `/assets/app.3f9a1c.js`,
and `dist/favicon.svg` at `/favicon.svg`.

- **Each file gets one exact `GET` route**, which answers `HEAD` too.
  It sends everything that `addFile` sends: the content type, an
  `ETag`, `Cache-Control`, and `304 Not Modified`. Nothing is looked
  up from the request's path, so no request reaches a file that isn't
  in `files`. A folder's own path (`/assets/`) has no route: to serve
  a page there, use `addFile` or `add`.
- **`files` is any array of embedded files**: one `embedFiles`
  pattern, several joined, or some of them, `.filter((file) => …)`.
- **`prefix` is `/`, or fixed segments** that start with `/` and don't
  end with one, as a group's prefix is (E0765).
- **`folder` is the start of every file's path** (E0781). Write it as
  the paths are written (`'dist/assets'`, with no `/` at either end).
  `addFiles` never works it out from the pattern, so the call shows
  where each route comes from. A file outside the folder is refused,
  never skipped.
- **A file's path must be usable as a route as it's written.** It can
  have ASCII letters and digits, `-`, `.`, `_`, `~`, and `/`, and
  build tools use only those (E0782). To serve a file with another
  path, use `add` and [`Response.setFile`](#Response.setFile).
- **The content type comes from each file's extension**, as for
  `addFile`, or from `contentTypes`. That map gives types by
  extension, in lower case and without the `.`: `contentTypes = Map({
  glb: 'model/gltf-binary' })`. It also overrides the table. A key
  that can't be such an extension (`GLB`, `.glb`) is refused, because
  it would never be used. A file whose type comes from neither is also
  refused (E0693), and the type is never guessed.
- **`immutable = true`** sends every file with `Cache-Control: public,
  max-age=31536000, immutable`. Use it for names that contain a
  content hash. A build's hashed `assets/` and its plain top-level
  files therefore need two calls.

`skate check` checks a `prefix` and a `folder` written in quotes. The
rest is checked as the table is built, and every problem is reported
at once, pointing at this call. `finish` checks each route for
conflicts, as for any other (E0692). In a top-level constant, both
happen as the program loads, so a mistake stops the program from
starting.

### Router {#Router}

```sk8
type Router<$Given> = opaque(RouterTable<$Given>)
```

A finished route table, made by [`Routes.finish`](#Routes.finish). The most specific
route takes a request, whatever order the routes were added in, and no
two routes conflict. A `GET` route answers `HEAD` too.
[Routing](#routing) has the rules.

`pages.dispatch(request, response, context)` finds the route, checks
where the request came from (`checkOrigin`), and then runs the handler
inside the middleware added above it. If it can't, it fails with
`NotFound`, `MethodNotAllowed`, or `Forbidden`, for `response.answer`
to send. A request that no route takes runs no middleware.

#### routes {#Router.routes}

```sk8
property routes = (self: Router<$Given>): RouteEntry[]
```

Every route of the table, one [`RouteEntry`](#RouteEntry) each, in the order they
were added. A group's routes are where `addRoutes` added them. A `GET`
route is listed once, though it answers `HEAD` too. The list comes
from the table that dispatches, so it's complete even if a loop or a
function built the table. To see an app's routes, print them from a
script, `skate run src/scripts/routes.sk8`. Your script imports the
app's table (`import index [pages];`), and this example declares a
small one instead:

```sk8
import @skate.io [print];

constant handleHome = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setText('home'));
constant pages = Routes.create().add('GET', '/', handleHome).finish();

/// Prints each of the app's routes, and where it was added.
export constant main = (): void => {
    for (constant route in pages.routes) {
        constant chain = [...route.middleware, route.handler].map((name) => name ?? 'lambda').join(' → ');
        print(`{route.method.padEnd(7)}{route.pattern.padEnd(20)}{chain}  {route.location}`);
    }
};
```

The script prints a line for each route. A route inside a middleware, added
on line 31, prints as
`GET    /account            requireUser → handleAccount  src/index.sk8:31:6`.

#### dispatch {#Router.dispatch}

```sk8
constant dispatch = (self: Router<$Given>, request: Request, response: Response, context: $Given = {}): Result<Response, Error>
```

Runs the handler of the most specific route that matches the request,
inside the middleware added above it. It fails with one of these when it
can't:

- `NotFound`: no route has the path.
- `MethodNotAllowed`: a route has the path, but for other methods.
  `answer` lists those in an `allow` header.
- `Forbidden`: a route has the path, and `request.checkOrigin()`
  refused the request. Routes from a table created with
  `checkOrigin = false` aren't checked.

If a request's values don't fit a route's types, that route doesn't
take the request, and a less specific one can. A request that no route
takes runs no middleware. A `GET` route answers `HEAD`, and the server sends
no body for `HEAD`.

`context` is what the routes are given. Leave it out only for routes
made with `Routes.create()`, whose context is `{}`:
`pages.dispatch(request, response)`. Routes made for a context must
always be given one (E0356 otherwise).

### RouteEntry {#RouteEntry}

```sk8
type RouteEntry = {
    method: Method,
    pattern: string,
    handler: string | null,
    middleware: (string | null)[],
    location: SourceLocation,
}
```

One route of a [`Router`](#Router), as [`Router.routes`](#Router.routes) lists it. It has the
route's `method`, its whole `pattern` (with a group's prefix joined,
`/admin/users/:id`), the name of its `handler`, and the names of the
`middleware` it runs inside, outermost first. `location` is the `add` or
`addFile` that added the route. A lambda has no name, so it's `null`
in `handler` or among `middleware`, and so is the handler that `addFile`
makes.

### RouteIndex {#RouteIndex}

```sk8
type RouteIndex<$Value> = opaque(IndexList<$Value>)
```

The lookup that a router finds its routes in. Use it to write a router
of your own: [`Routes`](#Routes) is the router in this file, and it's written on
a `RouteIndex`. Each route is a method, a [`Route`](#Route), and a value of the
router's own, `$Value`: a handler, or a position in the router's own
arrays. `finish` checks the routes for conflicts and makes the
[`RouteMatcher`](#RouteMatcher). Its `find` gives the value of the most specific route
that takes a request, by the rules that `Routes` follows
([Routing](#routing)).

A router of your own wraps the index's `add` in its own. It gives the
index the line that its `add` was called from, so a conflict points at
the app's code:

```sk8
import @skate.diagnostics [SourceLocation];

type Context = { site: string };
type Page = Handler<Context>;

export type Table = { index: RouteIndex<Page> };

export constant Table.create = (): Table => Table({ index: RouteIndex.create(Page) });

export constant add = (
    self: Table,
    method: Method,
    pattern: string,
    handler: (
        request: Request<$Params extends Data>,
        response: Response,
        context: Context,
    ) => Result<Response, Error>,
): Table => {
    constant route = Route.create(pattern, $Params);
    constant run = (request: Request, response: Response, context: Context): Result<Response, Error> =>
        handler(route.match(request) ?? panic(`{pattern} was found for a request it doesn't take`), response, context);
    return Table({ index: self.index.add(method, route, run, SourceLocation.readCaller()) });
};

export constant serve = (
    matcher: RouteMatcher<Page>,
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant page = try matcher.find(request);
    try request.checkOrigin();
    return page(request, response, context);
};
```

A handler's typed values come from `route.match(request)`. It reuses
what `find` decoded from the same path, so a route is matched once per
request.

#### RouteIndex.create {#RouteIndex.create}

```sk8
constant RouteIndex.create = ($Value: type): RouteIndex<$Value>
```

An empty lookup for a router of your own, where each route has a
`Value`. Use `RouteIndex.create(integer)` for routes found by their
places in the router's own arrays, or `RouteIndex.create(Page)` for a
handler type that the router names.

#### add {#RouteIndex.add}

```sk8
constant add = (self: RouteIndex<$Value>, method: Method, route: Route<$Params extends Data>, value: $Value, location: SourceLocation, related: Label[] = []): RouteIndex<$Value>
```

A copy of the lookup with one more route, for a router's own `add` to
call: `method` and `route` find `value`. A `GET` route answers `HEAD`
too. `location` is the line that added the route, which E0692 points
at. A router's own `add` passes `SourceLocation.readCaller()`, so
`location` is the app's call. `related` labels more lines beside it,
as `Routes` labels each `addRoutes` that a route came through. `add`
doesn't look for conflicts, because `finish` does.

#### finish {#RouteIndex.finish}

```sk8
constant finish = (self: RouteIndex<$Value>): RouteMatcher<$Value>
```

The [`RouteMatcher`](#RouteMatcher) for this lookup's routes, after a check of every
pair for a method. Two routes **conflict** if one path could match
both and neither is more specific. `finish` then refuses the index
with a panic that lists every conflict at once, and names the two
lines that added each one (E0692). This is the same for any router
built on the index. In a top-level constant, it happens as the program
loads, so the server doesn't start.

### RouteMatcher {#RouteMatcher}

```sk8
type RouteMatcher<$Value> = opaque(MatcherTable<$Value>)
```

A finished [`RouteIndex`](#RouteIndex), made by its `finish`. `find` gives the value
of the most specific route that takes a request. This is only the
lookup; [`Router`](#Router) is the finished `Routes`, which runs handlers.

#### find {#RouteMatcher.find}

```sk8
constant find = (self: RouteMatcher<$Value>, request: Request): Result<$Value, NotFound | MethodNotAllowed>
```

The value of the most specific route that takes `request`. A router
calls this before it runs anything. A route takes a request when its
method answers the request's (a `GET` route answers `HEAD`), its
pattern matches the raw path, and its values fit their types. If a
route's values don't fit, a less specific route can take the request.
When no route takes it, `find` fails with a `NotFound`, or with a
`MethodNotAllowed` if a route takes the path for other methods. The
decoded values are kept for `route.match(request)`, which reuses them
for the same route and path.

### HttpClient {#HttpClient}

```sk8
type HttpClient = native
```

A client that sends requests to another service
([Calling other services](#http-client)). A client is for one
destination (a scheme, a host, and a port, `https://api.stripe.com`).
It holds what belongs to that service: its headers (the API key), how
long to wait, and how many times to try. It sends only there, so its
key can't go anywhere else, whatever a path says. `skate.toml` lists
every destination that the program can reach, in
`[network] destinations`. A client for a destination that isn't listed
is refused when it's configured. Configuring does no I/O: the first
`send` connects, and the client keeps connections for the next
request.

#### HttpClient.configure {#HttpClient.configure}

```sk8
constant HttpClient.configure = (destination: string, headers: Headers = Headers({}), timeout: Duration = Duration.fromSeconds(10), retries: integer = 0, redirects: integer = 0, maxResponseBytes: integer = 8_388_608): Result<HttpClient, ConfigurationError>
```

A client for `destination` (`scheme://host[:port]`, no path), or a
`ConfigurationError` that says why not. These are the settings:

- `timeout` limits each exchange. The request's own deadline can cut
  it short, because an outbound call never outlives the request that
  it serves.
- `retries` is how many times to try again, 0 by default. The client
  tries again after a failed connection. It also tries again after a
  timeout or a 429, 502, 503, or 504, but only when the method can
  safely be repeated (`GET`, `HEAD`, `PUT`, `DELETE`, or `OPTIONS`) or
  the request carries an `idempotency-key` header.
- `redirects` is how many redirects to follow within the destination,
  0 by default. A redirect to another destination is a `StatusError`.
- `maxResponseBytes` limits a reply, counted after decompression, as
  `limits.body` counts. It's 8MB (8,388,608 bytes) by default. A
  larger reply is a `TransferError`.

#### send {#HttpClient.send}

```sk8
constant send = (self: HttpClient, request: Request): Result<Response, SendError>
```

Sends `request` to the client's destination: the request's path and
query, its method, headers, and body, and the client's headers. It
never sends the request's `host`, `cookie`, and connection headers. A
reply with a status from 200 to 299 is the result. Any other reply is
a [`StatusError`](#StatusError), which holds the reply. If the client can't connect,
or the certificate isn't trusted, it's a `ConnectError`. If the
exchange breaks after connecting (a timeout, a dropped connection, or
a reply that's too large), it's a [`TransferError`](#TransferError).

### EventStream {#EventStream}

```sk8
type EventStream = native
```

An open event stream, which the server gives to each of its handler's
functions ([Event streams](#event-streams)).

#### sendText {#EventStream.sendText}

```sk8
constant sendText = (self: EventStream, text: string): Result<void, EventStreamClosed>
```

Queues `text` as one message and returns at once, without waiting for
the client. The browser's `onmessage` gets the whole text, with its
line breaks (each written as `\n`). `sendText` fails only when the
stream is closed or closing. If a client falls more than
`eventStreams.buffer` behind, the server ends its stream and doesn't
drop messages from it, and the client's `EventSource` reconnects by
itself.

#### sendJson {#EventStream.sendJson}

```sk8
constant sendJson = (self: EventStream, $Value: type extends Data, value: $Value): Result<void, EventStreamClosed>
```

Sends `value` as text, written as JSON, as `setJson` writes a body.

#### close {#EventStream.close}

```sk8
constant close = (self: EventStream): void
```

Ends the stream after the messages already sent have gone, and then
its handler's `onClose` runs. A second call does nothing. A browser
reconnects to a stream that ended, after a wait of one to five seconds
that the server chose. When a page is finished with a stream, it must
close its `EventSource`.

#### request {#EventStream.request}

```sk8
property request = (self: EventStream): Request
```

The request that opened the stream, as the `GET` handler saw it: its
method, URL, headers, and cookies. A browser that reconnects sends
`last-event-id` only if the server sends ids, and the server doesn't
do that yet. If an app sends the messages that a client missed, it
does so in `onOpen`.

#### id {#EventStream.id}

```sk8
property id = (self: EventStream): string
```

Text that is unique among this process's open connections, WebSockets
included, and that stays the same for every event of the connection. Use
it as a timer's key. It means nothing to a client.

### EventStreamHandler {#EventStreamHandler}

```sk8
type EventStreamHandler<$Context = {}, $State = {}> = {
    onOpen: ((stream: EventStream, state: $State, context: $Context) => Result<$State, Error>) | null = null,
    onClose: ((stream: EventStream, state: $State, context: $Context) => Result<void, Error>) | null = null,
}
```

What a stream does when it opens and when it ends. It's a plain record
of functions, so a library can wrap one in its own. `onOpen` is given
the stream, the state, and the context, and returns the state to keep.
`onClose` returns nothing, because nothing follows it. A function left
`null` does nothing. Both type arguments default to `{}`, the empty
record: an `EventStreamHandler` has no context and no state.

#### EventStreamHandler.create {#EventStreamHandler.create}

```sk8
constant EventStreamHandler.create = (onOpen: ((stream: EventStream, state: $State, context: $Context) => Result<$State, Error>) | null = null, onClose: ((stream: EventStream, state: $State, context: $Context) => Result<void, Error>) | null = null): EventStreamHandler<$Context, $State>
```

A handler from the functions it's given, both of them optional. The
context's type is the one that the functions name, or `{}` when
neither names one. A handler that never reads the context therefore
needs no type written. A `WebSocketHandler` is another type, and
[`Response.setEventStream`](#Response.setEventStream) refuses it.

`onOpen` runs after the client has the response's head. What it sends
arrives before anything that a group sends later, so use it to give a
page the current state before the live messages. `onClose` runs once
for every stream whose `onOpen` ran, however the stream ended, with
the last state that `onOpen` returned. It doesn't run if the process
is killed.

If a function fails (an error, a panic, or the time or memory limit),
or returns a state over `websockets.state`, the server logs it and
ends the stream. `onClose` still runs.

### Application {#Application}

```sk8
type Application<$Context> = {
    context: $Context,
    onRequest: (request: Request, response: Response, context: $Context) => Response,
    onStart: (context: $Context) => Result<void, Error> = (): Result<void, Error> => ok(),
}
```

What `skate serve` serves: the entrypoint's exported constant named
`app`, built with `Application.create`. It holds the functions that
the server calls, and the context that each of them is given. The
server calls `onStart` once when a version of the program begins
serving, then `onRequest` once per request. A test calls them itself,
with a context of its own:
`app.onRequest(request, createResponse(), mine)`.

**The server reads that constant, named exactly `app`, and nothing
else.** Another file can hold applications under any name. An
application is a plain record, and only the server's reading of it is
native.

- `context: $Context`: The context that every function the server calls is given, as its
  last argument.
- `onRequest: (request: Request, response: Response, context: $Context) => Response`: Answers one request, as [`Application.create`](#Application.create) says.
- `onStart: (context: $Context) => Result<void, Error> = (): Result<void, Error> => ok()`: Runs once per version of the program, in each process. By default
  there's nothing to do.

#### Application.create {#Application.create}

```sk8
constant Application.create = (onRequest: (request: Request, response: Response, context: $Context) => Response, context: $Context = {}, onStart: (context: $Context) => Result<void, Error> = (): Result<void, Error> => ok()): Application<$Context>
```

The application to serve. `context` is built once, as the program
loads. The server gives it to `onRequest` and `onStart` as the last
argument, so a function that doesn't need it can leave it off. If you
leave `context` out, it's `{}`, the empty record, for an app that
shares nothing between requests: `Application.create(onRequest =
(request, response) => response.setText('Hello, world!'))`.

`onRequest` answers one request. It's given the request and an initial
response, which carries the project's defaults, and it returns the
response to send. It returns a `Response`, never a `Result`, so that
the program chooses how every failure is answered: `respond(request,
response, context).catch((error) => ok(response.answer(error)))`.

`onStart` runs once per version of the program, in each process. It
runs after the program's top-level constants are computed and
`[limits] shared` is checked, and before the version's first request
(under `skate serve -d`, before the command returns). It runs under
the request limits, `[limits] time` and `memory`, and its locks and
connections go back when it's done. Use it for what a version must do
once: create a table, call `try db.connect()` to refuse to start
without a database, or compute a value in advance. If you leave it
out, it does nothing.

**A failure in `onStart` (an error or a panic) fails the load**, as a
top-level `try` does. `skate serve` doesn't start, and a reload keeps
the version that is already serving. In both cases the log gives the
error, and where it failed, after "the application's `onStart`
failed". The check that `skate serve reload` makes can't see this
failure, as it can't see a top-level constant that fails.

## Errors {#errors}

### InvalidUrl {#InvalidUrl}

```sk8
type InvalidUrl extends Error = {
    reason: string,
    at: integer,
    getter message: string,
}
```

Text that isn't an absolute `http` or `https` URL. `reason` says why,
and `at` is the character where the reader stopped (from 0). The error
doesn't hold the text, because the text can carry a token.

### HttpError {#HttpError}

```sk8
type HttpError extends Error = {
    getter status: integer,
}
```

An error that maps to an HTTP status, such as 404 for a missing page:
`type NotFound extends HttpError = { … };`. It's an `Error` too, so it
has a `message` as well as a `status`. `response.answer(failed)`
answers any `HttpError` with both, whatever its type.

### TemporaryError {#TemporaryError}

```sk8
type TemporaryError extends HttpError = {
    getter retryAfter: Duration,
}
```

An [`HttpError`](#HttpError) for a request that the client can send again after a
while, such as a 429 Too Many Requests or a 503 Service Unavailable.
`retryAfter` says how long to wait. `answer` writes it as
`Retry-After`, in whole seconds rounded up, in either format, as it
writes `allow` for a [`MethodNotAllowed`](#MethodNotAllowed). `RateLimited`
(`@skate.ratelimit`) and `SessionBusy` (`@skate.session`) are
temporary errors, and an app can declare its own:

```sk8
import @skate.http.status [Status];
import @skate.timestamp [Duration];

type Maintenance extends TemporaryError = {
    getter message: string = (self) => 'down for maintenance; back soon',
    getter status: integer = (self) => Status.serviceUnavailable,
    getter retryAfter: Duration = (self) => Duration.fromMinutes(10),
};
```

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

The request's body isn't the kind of content asked for. `contentType`
is what the request said the body is (`null` if it didn't say), and
`contentEncoding` is how the body was compressed, if it was.
[`Request.decodeJson`](#Request.decodeJson) and [`Request.decodeForm`](#Request.decodeForm) fail with this error
unless the request says that its body is what they read. They also
fail with it when the body was sent compressed (a `content-encoding`
other than `identity`). A reader takes the body as it arrived, so
decompress a compressed one first, with `decompress` in
`@skate.compression`.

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
`reason` says why, and `at` is the byte where the reader stopped.
These are the causes:

- **Urlencoded:** a `%` escape that isn't two hex digits, or bytes
  that aren't UTF-8 after the escapes are decoded.
- **Multipart:** a content type with no boundary, a body that doesn't
  start with its boundary, a body that ends before the closing
  boundary, or a part that isn't a form field.
- **Either:** more fields than [`Request.decodeForm`](#Request.decodeForm)'s `maxFields`.

### InvalidBody {#InvalidBody}

```sk8
type InvalidBody extends DecodeError, HttpError = {
    getter status: integer,
}
```

A request's body that was read, but that doesn't fit the type asked
for or breaks the rules it was read with. It's a `DecodeError` with
every issue, at JSON Pointers into the body (`/lines/0/price`), forms
included. It's the client's mistake, so it answers 422. The same
mismatch in a database row is a plain `DecodeError`, which is the
server's mistake.

### InvalidQuery {#InvalidQuery}

```sk8
type InvalidQuery extends DecodeError, HttpError = {
    getter status: integer,
}
```

A URL's query that doesn't fit the type it's read into. It's a 400,
because the address is wrong, not a body. Each issue's `path` is the
parameter's name (`page`), because a query isn't a document that a
JSON Pointer can point into. A query with more fields than
[`Query.decode`](#Query.decode)'s `maxFields` is one issue with an empty `path`, which
means the whole query.

### BadRequest {#BadRequest}

```sk8
type BadRequest extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

The error for a request that's wrong (400). Its `reason` is the message
that the client reads. A handler makes this error itself, as it does
the others named for their status: [`Forbidden`](#Forbidden), [`NotFound`](#NotFound), and
[`Conflict`](#Conflict). A body that doesn't fit its type or its rules is an
[`InvalidBody`](#InvalidBody) instead. A type that extends a client error keeps its status
and its message. For an error with a message of its own, extend
[`HttpError`](#HttpError).

### Forbidden {#Forbidden}

```sk8
type Forbidden extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

The error for a request that the client isn't allowed to make (403).
Its `reason` is the message that the client reads:
``fail Forbidden({ reason: 'sign in first' })``. [`Router.dispatch`](#Router.dispatch)
fails with one for a cross-origin request that changes something.

### NotFound {#NotFound}

```sk8
type NotFound extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

The error for a request for something that isn't there (404). Its
`reason` is the message that the client reads:
``fail NotFound({ reason: `no entry {id}` })``. A type that extends it
keeps its status and its message: `type MissingEntry extends NotFound
= { id: integer }`. [`Router.dispatch`](#Router.dispatch) fails with one when no route has
the path.

### Conflict {#Conflict}

```sk8
type Conflict extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

The error for a request that conflicts with what's there (409), such as
a name that is already taken. Its `reason` is the message that the
client reads.

### MethodNotAllowed {#MethodNotAllowed}

```sk8
type MethodNotAllowed extends HttpError = {
    allowed: Method[],
    getter message: string,
    getter status: integer,
}
```

A request for a page that exists, with a method that the page doesn't
answer (405). `answer` sets the `allow` header from `allowed`, as RFC
9110 requires.

### UpgradeRequired {#UpgradeRequired}

```sk8
type UpgradeRequired extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

A request that [`@skate.http.websocket.Response.upgrade`](http/websocket.md#Response.upgrade) can't accept.
It isn't a WebSocket handshake, or it offers only subprotocols that
the server doesn't support. `answer` sends it as a 426, with the
`upgrade` and `sec-websocket-version` headers that a handshake needs.

### InvalidJsonBody {#InvalidJsonBody}

```sk8
type InvalidJsonBody extends InvalidJson, HttpError = {
    getter status: integer,
}
```

A request's body that isn't JSON at all. It's an `InvalidJson` that is
the client's mistake, so it answers 400. (`Json.decode` of other text
fails with a plain `InvalidJson`, which carries no status.)

### SendError {#SendError}

```sk8
type SendError = ConnectError | TransferError | StatusError
```

What can go wrong with a `send`. None of these errors carries an HTTP
status. `response.answer` gives each a bare 500, because the service
that failed isn't the client's.

### TransferError {#TransferError}

```sk8
type TransferError extends Error = {
    destination: string,
    reason: string,
    getter message: string,
}
```

The exchange broke after connecting: it timed out, the connection
dropped, or the reply was too large or wasn't HTTP.

### StatusError {#StatusError}

```sk8
type StatusError extends Error = {
    destination: string,
    response: Response,
    getter message: string,
}
```

The service answered with a status outside 200 to 299. `response` is
the reply, so you can still read its body:
`failed.response.decodeJson(StripeError)`.

### EventStreamClosed {#EventStreamClosed}

```sk8
type EventStreamClosed extends Error = {
    getter message: string,
}
```

Sending failed, because the stream is closed or closing.

Source: `packages/skate/http.sk8`
