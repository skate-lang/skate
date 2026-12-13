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
[`[network] destinations`](../tools/grants.md#network) for
[`HttpClient.configure`](#HttpClient.configure).

Requests and responses for web mode: the app the server serves, the
routes that answer its requests, event streams that stay open after
the request that opened them, and requests to other services.
`import @skate.http [Application, Routes];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`@toString(Url)`](#@toString(Url)) · [`Application`](#Application) · [`Application.create`](#Application.create) · [`BadRequest`](#BadRequest) · [`BodyFormat`](#BodyFormat) · [`Conflict`](#Conflict) · [`EventStream`](#EventStream) · [`EventStreamClosed`](#EventStreamClosed) · [`EventStreamHandler`](#EventStreamHandler) · [`EventStreamHandler.create`](#EventStreamHandler.create) · [`Forbidden`](#Forbidden) · [`FormFile`](#FormFile) · [`Handler`](#Handler) · [`Headers`](#Headers) · [`HttpClient`](#HttpClient) · [`HttpClient.configure`](#HttpClient.configure) · [`HttpError`](#HttpError) · [`InvalidBody`](#InvalidBody) · [`InvalidForm`](#InvalidForm) · [`InvalidJsonBody`](#InvalidJsonBody) · [`InvalidQuery`](#InvalidQuery) · [`InvalidUrl`](#InvalidUrl) · [`Message`](#Message) · [`Method`](#Method) · [`MethodNotAllowed`](#MethodNotAllowed) · [`NotFound`](#NotFound) · [`Query`](#Query) · [`Request`](#Request) · [`Request.create`](#Request.create) · [`Response`](#Response) · [`Route`](#Route) · [`Route.create`](#Route.create) · [`RouteEntry`](#RouteEntry) · [`RouteIndex`](#RouteIndex) · [`RouteIndex.create`](#RouteIndex.create) · [`RouteMatcher`](#RouteMatcher) · [`Router`](#Router) · [`Routes`](#Routes) · [`Routes.create`](#Routes.create) · [`SameSite`](#SameSite) · [`SendError`](#SendError) · [`StatusError`](#StatusError) · [`TemporaryError`](#TemporaryError) · [`TransferError`](#TransferError) · [`UnsupportedMediaType`](#UnsupportedMediaType) · [`UpgradeRequired`](#UpgradeRequired) · [`Url`](#Url) · [`Url.decodeComponent`](#Url.decodeComponent) · [`Url.encodeComponent`](#Url.encodeComponent) · [`Url.parse`](#Url.parse) · [`add` (RouteIndex)](#RouteIndex.add) · [`add` (Routes)](#Routes.add) · [`addFile`](#Routes.addFile) · [`addFiles`](#Routes.addFiles) · [`addHeader`](#Message.addHeader) · [`addRoutes`](#Routes.addRoutes) · [`addStep`](#Routes.addStep) · [`answer`](#Response.answer) · [`checkOrigin`](#Request.checkOrigin) · [`close`](#EventStream.close) · [`decode`](#Query.decode) · [`decodeForm`](#Request.decodeForm) · [`decodeJson` (Request)](#Request.decodeJson) · [`decodeJson` (Response)](#Response.decodeJson) · [`dispatch`](#Router.dispatch) · [`fill`](#Route.fill) · [`find`](#RouteMatcher.find) · [`finish` (RouteIndex)](#RouteIndex.finish) · [`finish` (Routes)](#Routes.finish) · [`get` (Headers)](#Headers.get) · [`get` (Query)](#Query.get) · [`getAll` (Headers)](#Headers.getAll) · [`getAll` (Query)](#Query.getAll) · [`has` (Headers)](#Headers.has) · [`has` (Query)](#Query.has) · [`id`](#EventStream.id) · [`keys` (Headers)](#Headers.keys) · [`keys` (Query)](#Query.keys) · [`match`](#Route.match) · [`redirect`](#Response.redirect) · [`removeCookie`](#Response.removeCookie) · [`removeHeader`](#Message.removeHeader) · [`request`](#EventStream.request) · [`routes`](#Router.routes) · [`send`](#HttpClient.send) · [`sendJson`](#EventStream.sendJson) · [`sendText`](#EventStream.sendText) · [`setBody`](#Response.setBody) · [`setCookie`](#Response.setCookie) · [`setEventStream`](#Response.setEventStream) · [`setFile`](#Response.setFile) · [`setForm`](#Message.setForm) · [`setHeader`](#Message.setHeader) · [`setHtml`](#Response.setHtml) · [`setJson`](#Message.setJson) · [`setStatus`](#Response.setStatus) · [`setText`](#Message.setText)

Requests share nothing, and web mode is fully synchronous. WebSockets
are in [`@skate.http.websocket`](http/websocket.md), the groups that send one message
to many connections in [`@skate.http.groups`](http/groups.md), and status codes by
name in [`@skate.http.status`](http/status.md).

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

- **The entrypoint exports `app`, an [`Application`](#Application)**, and that's what
  the server serves: `export constant app = Application.create(onRequest
  = respond, context = context, onStart = prepare);`. It's a plain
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
  [`Response.setBody`](#Response.setBody), [`Response.setFile`](#Response.setFile), [`Response.setStatus`](#Response.setStatus) and
  [`Response.redirect`](#Response.redirect), and for headers [`Message.setHeader`](#Message.setHeader),
  [`Message.addHeader`](#Message.addHeader) and [`Message.removeHeader`](#Message.removeHeader). Each gives back the
  type it was called on, so they chain.
- **There is no `send`:** returning the response is what makes
  exactly one response per request a matter of the type rather than of
  the paths through the code. **`onRequest` returns a `Response`, never
  a `Result`**: the functions it calls can return a `Result`, and it
  answers the failure (`respond(request, response, context).catch((error)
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
- **Status codes have names** as associated constants on [`Status`](http/status.md#Status),
  from [`@skate.http.status`](http/status.md):
  `response.setStatus(Status.notImplemented)`; they're plain
  `integer`s (every standard code, named after its RFC 9110 reason
  phrase).
- **Errors become responses** through [`Response.answer`](#Response.answer): an
  `HttpError` with its status and its message, anything else as a bare
  500, as text or as RFC 9457 problem details.

#### Routing {#routing}

A [`Routes`](#Routes) table, `Routes.create(Context).add('GET', '/entries/:id',
handleEntry)…`, holds a method, a pattern and a handler per route.
**`.finish()` ends it** in the [`Router`](#Router) that dispatches, once it has
checked the table as a whole, and `pages.dispatch(request, response,
context)` runs the handler of the route that takes the request:
`constant pages = Routes.create(Context).add(…).add(…).finish();`.
Only a `Router` has `dispatch`, and a `Routes` passed where one is
needed is refused with `.finish()` as the fix. Neither has fields
anything outside `@skate.http` can read, so a table is built only by
its own functions.

- **Routes whose handlers need no context are `Routes.create()`**:
  the context's type is left to its default, `{}`, and their
  `dispatch(request, response)` is given none. A step can still make
  one for the routes below it, and a group made the same way joins
  them; a group made with `Routes.create()` can't join routes given a
  context (E0728), since a table is made for exactly one.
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
  stays inside its segment. A literal beyond ASCII is matched as a
  browser sends it, percent-encoded as UTF-8 in NFC: `/café` takes
  `/caf%C3%A9`, and [`Route.fill`](#Route.fill) writes it so. A client that sends
  the decomposed form (`e` and a combining accent) gets a 404.
- **Two routes for one method that a path could match with neither
  more specific conflict**, two parameters of different kinds at one
  position included. **`finish` checks every pair**, however the table
  was built (written out, in a loop, from groups), and refuses the
  table with every conflict at once, each naming both routes and the
  lines that added them (E0692). In a top-level constant that happens
  as the program loads: the server doesn't start, a reload keeps the
  version serving, and `skate test` runs no test. So build a table in
  a top-level constant, where it's finished once, rather than in a
  function a request runs. Each route's label points at the `add`
  that added it, so the routes of one chain each get their own line
  and column.
- **[`Router.dispatch`](#Router.dispatch) fails with [`NotFound`](#NotFound)**, or with
  [`MethodNotAllowed`](#MethodNotAllowed) (405) when a route has the path for other
  methods, and refuses a cross-origin request that changes something
  once a route has taken it ([Cross-origin requests](#cross-origin)).
  A `GET` route answers `HEAD`, and the server sends `HEAD` no body.
- **[`Router.routes`](#Router.routes) lists the finished table**, a [`RouteEntry`](#RouteEntry) per
  route: its method, whole pattern, handler and steps by name, and
  the line that added it. Print it from a script to see an app's
  routes.
- **An embedded file is served by [`Routes.addFile`](#Routes.addFile)** at a fixed path,
  `.addFile('/css/site.css', stylesheet)`: it's `add` with a handler
  that calls [`Response.setFile`](#Response.setFile), which sends the file with its content
  type, an `ETag` and `Cache-Control`, or `304 Not Modified` to a
  browser that holds it. A handler that chooses the file from the
  path, or adds a header, calls `response.setFile(file, request)`
  itself. **At the path `file.toHashedPath()` gives**, which has the
  file's hash in it, the browser can keep it for good:
  `` .addFile(`{css.toHashedPath()}`, css, immutable = true) ``
  ([`toHashedPath`](embed.md#EmbeddedFile.toHashedPath)).
- **A set of embedded files, such as a frontend build's output, is
  served by [`Routes.addFiles`](#Routes.addFiles)**, one exact `GET` route per file, at
  its path with a folder cut from the front, under a prefix:
  `.addFiles('/assets', embedFiles('dist/assets/**'), 'dist/assets')`
  serves `dist/assets/app.3f9a1c.js` at `/assets/app.3f9a1c.js`. No
  route looks a file up from the request's path, so nothing outside
  the set can be reached. The guide
  [Serve a frontend build](../guides/serve-a-frontend-build.md) puts
  it together with Vite.
- **A route on its own** is a [`Route`](#Route), for building links and for a
  router of an app's own ([A router of your own](#route-index)). A
  helper that takes any matched request takes a `Message` (headers
  and body) or is generic, `Request<$Params>`. [`Handler`](#Handler) names a
  handler's type.

#### Steps {#steps}

Code that runs around handlers (signing in, timing, catching a
failure) is a **step**: a handler with a `next` before its context,
the handler it hands on: `(request: Request, response: Response, next:
Handler<UserContext>, context: Context): Result<Response, Error>`. A
step that doesn't read the context leaves it off, as a handler does. It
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
  `next(request, response, UserContext({ ...context, user }))`; with
  `extends`, a handler written for a `Context` still takes one. A check
  that adds no field still makes a type of its own (`type AdminContext
  extends UserContext = {};`, `next(…, AdminContext({ ...context }))`),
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
  A step generic in its context, `(…, next: Handler<$Context>,
  context: $Context)`, hands on whatever it's given; one written for a
  `Context` hands on a `Context`, and E0728 says so below it.
- **The handler's `params` are its route's match of the request a
  step hands on**: a step may change the headers or the body, or the
  path to another its route takes, whose values the handler gets. A
  step that hands on a path its route doesn't match panics, naming
  the route and the path: answer another path with a redirect.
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

**A group of routes that needs more time or memory than the rest gets
it from a step** that calls [`@skate.process.setLimits`](process.md#setLimits) before `next`,
up to the `maximum` the profile's `[limits]` gives in `skate.toml`
(`time = { default = '30s', maximum = '2m' }`); every other route
keeps the default:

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

constant reports = Routes.create(Context).addStep(allowLongReports).add('GET', '/:year', showReport);
```

#### Groups of routes {#route-groups}

[`Routes.addRoutes`](#Routes.addRoutes) adds every route of another table, each inside the
group's own steps and then the steps above `addRoutes`, under a
prefix: `routes.addRoutes(group, prefix = '/admin')`.

- The routes are **flattened into the one table**, so the most
  specific still wins, and `finish` refuses two that conflict (E0692)
  across groups as within one, labelling each `addRoutes` a route came
  through. A group is added unfinished: only the table that holds it
  is finished. `group` is made for exactly the context the steps
  above `addRoutes` hand on (E0728 otherwise).
- **The prefix is fixed segments**, starting with `/` and not ending
  with one; leave it out for a group that shares steps but no path. A
  parameter, a wildcard or a group in a prefix is E0765, since a
  route's parameters are checked where it's added: write `:org` in each
  route's own pattern instead. Groups nest, their prefixes joining.
- **A group's routes keep its `checkOrigin`**, so `Routes.create(Context,
  checkOrigin = false)` for webhooks stays unchecked inside a table that
  checks.

#### A router of your own {#route-index}

`Routes` is written in Skate over [`RouteIndex`](#RouteIndex), the lookup under it,
and a router of an app's own is built the same way, with the same
rules and speed: the most specific route wins, two that conflict are
refused as the program loads (E0692), and `GET` answers `HEAD`.

- **[`RouteIndex.add`](#RouteIndex.add) takes a method, a [`Route`](#Route) and a value of the
  router's own**, a handler or a place in the router's arrays, and
  the line that added the route, which the router's own `add` reads
  with `SourceLocation.readCaller()` so a conflict points at the
  app's code.
- **[`RouteIndex.finish`](#RouteIndex.finish) checks the routes and makes a [`RouteMatcher`](#RouteMatcher)**,
  whose [`RouteMatcher.find`](#RouteMatcher.find) gives the value of the route that takes
  a request, or fails with [`NotFound`](#NotFound) or [`MethodNotAllowed`](#MethodNotAllowed). It
  doesn't check the origin: call `request.checkOrigin()` once a
  route is found, as `dispatch` does.
- **A handler gets its typed values from `route.match(request)`**,
  called in a closure made in the router's generic `add`, where the
  parameters' type is known. `match` reuses what `find` decoded from
  the same path, so a route is matched once a request.

[`RouteIndex`](#RouteIndex) has a whole router for one app.

#### Cookies {#cookies}

`request.cookies` ([`Request`](#Request)) reads the cookies a request carries,
[`Response.setCookie`](#Response.setCookie) sets one and [`Response.removeCookie`](#Response.removeCookie) tells the
browser to forget one. **The defaults are the secure ones and are
switched off by name**, and a combination browsers drop without a word
panics with the rule. Both are written in Skate over `headers` and
`addHeader`, and [`Url.encodeComponent`](#Url.encodeComponent) and [`Url.decodeComponent`](#Url.decodeComponent) are
the percent-encoding they use. A session, kept on the server under a
cookie, is [`@skate.session.SessionStore`](session.md#SessionStore)'s.

#### Event streams {#event-streams}

**An event stream (server-sent events) is a WebSocket with nothing
coming in**: a `text/event-stream` response the server keeps open on
its own threads, with no worker waiting on it, sending what the
program sends to it. A browser reads one with `new EventSource(url)`
and nothing else, reconnecting by itself when the stream ends, so it's
the simplest way to push to a page: a progress bar, a feed, a count.
Its handler hears that it opened and that it closed, each a short run
of its own, and a group
([`@skate.http.groups.ConnectionGroups`](http/groups.md#ConnectionGroups)) feeds it as it feeds a
WebSocket.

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
  `eventStreams.maximum` together, with `server.connections.maximum`
  and the workers, against the process's limit (E0735, naming each
  number and the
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

- **[`Router.dispatch`](#Router.dispatch) checks every request a route takes, before its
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
- A WebSocket's handshake is a `GET`, so [`@skate.http.websocket.Response.upgrade`](http/websocket.md#Response.upgrade) checks its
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

- **By default the client is the peer**, and `X-Forwarded-For` and
  `Forwarded` are ignored, whoever sends them.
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
- **The scheme is the profile's, never a header's.** The server
  speaks plain HTTP (a proxy terminates TLS), so a request straight
  from a client has `request.url.scheme` `'http'`. A request through
  a trusted proxy has the scheme `[profiles.<name>.http] scheme`
  says, `'https'` or `'http'`, required beside `trustedProxies`, and
  with `'https'` the port `host` leaves out is 443.
  `x-forwarded-proto` and `forwarded`'s `proto=` are never read: a
  proxy passes a client's own `x-forwarded-proto` on unless it's told
  to replace it, and nothing shows who wrote one, so the proxy needn't
  send either.
- **An address may carry the port the proxy saw**
  (`x-forwarded-for: 203.0.113.9:4711`, `[2001:db8::17]:4711`), as
  some proxies write it: the client is the address.
- **So does the host.** `request.url.host` and `port` are the trusted
  proxy's `x-forwarded-host` (its last value), or the client's
  element's `host=` with `forwardedHeader = 'forwarded'`, and `Host`
  when it sends neither, or the peer isn't trusted. Whichever is read,
  the server answers only a host the profile lists in `[http] hosts`
  (421 for any other, before `onRequest`), so a `Secure` cookie or a
  link in a mail can rely on `url`: the client can't choose a host the
  site doesn't have.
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
  environment says. The connection offers the hybrid post-quantum key
  exchange X25519MLKEM768 first, and a server without it answers with
  X25519, in the same round trip.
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
`Headers({ 'content-type': 'application/json' })`. A name or value
[`Message.setHeader`](#Message.setHeader) refuses panics here too; a header only a
response can't set is refused by the server instead, which answers
500 and logs why.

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
constant decode = (self: Query, $Params: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Params> | null = null, maxFields: integer = 1000): Result<$Params, InvalidQuery>
```

The query read into a `$Params`, as a form is: text read as the
field's type, a name given more than once filling an array field.
An `integer` has one spelling, as in a route's path: `?page=2`, not
`02`, `2.0`, `2e0` or `+2`, which don't fit, so one page has one URL
(a `float` field takes any number). Every parameter that doesn't fit is reported at once, up to
`maxIssues`, in an `InvalidQuery` (400) whose issues name the
parameters: `request.url.query.decode(type { page: integer })`.

**A form has at most `maxFields` fields, whether it's sent by `GET`
or `POST`**: 1,000 unless given, counted here as the query's
name/value pairs (an empty one, as in `a=1&&b=2`, isn't a field). A
query with more is an `InvalidQuery` (400) naming `maxFields`, before
any of it is read into the type, as [`Request.decodeForm`](#Request.decodeForm) refuses a
body with more. A search form with many filters raises it for that
query alone: `request.url.query.decode(Filters, maxFields = 5000)`.
It must be 1 or more, or the call panics. The server checks only the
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
(`#…`) are refused, and so is any other scheme. The host is read as
a request's `Host` is: a name of ASCII letters, digits, `-`, `.` and
`_` with no empty part between its dots (one dot may end it), or an
IPv6 address in brackets, then a port of 1 to 65535 written without a
sign or a leading zero.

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

**A header the server couldn't send panics**, naming it and why: a
name that isn't letters, digits and `-` (HTTP allows
``!#$%&'*+.^_`|~`` too), or a value holding a control character
other than tab, such as a line break. Text from a request that goes
in a header is encoded first, with [`Url.encodeComponent`](#Url.encodeComponent). **So does
a response setting a header the server writes itself**, since it
frames the body or describes the connection: `content-length`,
`transfer-encoding`, `trailer`, `connection`, `keep-alive`,
`proxy-connection` and `te`. A request leaves them out when a client
sends it.

#### addHeader {#Message.addHeader}

```sk8
constant addHeader = (self: $M extends Message, name: string, value: string): $M
```

A copy with `value` added under the header `name`, after the values it
had: for a header that repeats, such as `set-cookie`. It panics where
[`Message.setHeader`](#Message.setHeader) does.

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
kept. A value that isn't valid percent-encoding is left out, and so
is every later cookie of its name: the one a browser sent first is
the one the site set, and a later one may be another site's (a
subdomain can set a cookie for its parent). A name [`Response.setCookie`](#Response.setCookie)
couldn't write (letters, digits, `-`, `_` and `.`) is left out too.
They're read once, the first time they're asked for.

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
for its segment as [`Route.fill`](#Route.fill) fills it, refusing the same values:
`Request.create('POST', '/v1/payment_intents/:id/capture',
params = { id: intent.id })`; a literal path's names are checked
against `params` by `skate check` (E0691), and a query after `?`
passes through. The host is the `host` header's, if
given; a client sends to its own destination whatever the request says.
`clientAddress` is who a test's request is from, as the server would
have worked it out: `clientAddress = IpAddress.parse('203.0.113.9') ?? panic('an address')`.
A client sending the request doesn't send it.

#### decodeForm {#Request.decodeForm}

```sk8
constant decodeForm = (self: Request<$Params>, $Form: type extends Data, maxIssues: integer | null = 100, rules: Validator<$Form> | null = null, maxFields: integer = 1000): Result<$Form, UnsupportedMediaType | InvalidForm | InvalidBody>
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

**A form has at most `maxFields` fields**, 1,000 unless given: the
name/value pairs of a urlencoded body, or the parts of a multipart one,
each file a part. A field costs a client little to send and the
server something to keep, so a body with more is an `InvalidForm`
(400) before any of it is read into the type. A form that sends more,
such as an admin page editing many rows at once, raises it for that
form alone: `request.decodeForm(Prices, maxFields = 5000)`. It must be
1 or more, or the call panics. A form sent by `GET` arrives in the
query instead, and [`Query.decode`](#Query.decode) takes the same `maxFields`.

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
without one, `Origin` must be the request's own scheme, host and port
(`request.url.destination`, so behind a trusted proxy the scheme and
host it forwards): an `http` page can't post to the `https` site. A
request with neither header isn't from a browser (a webhook, `curl`),
so it passes. A refusal is logged as a `warning` with the method, path
and the header that failed: `refused a cross-origin request: POST
/entries (sec-fetch-site: cross-site)`.

[`Router.dispatch`](#Router.dispatch) calls this for every request a route takes; call it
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
[`Response.setFile`](#Response.setFile), [`Response.setStatus`](#Response.setStatus), [`Response.redirect`](#Response.redirect) and the
header functions, each of which gives back a copy.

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
An XML document's bytes come from [`@skate.xml.Xml.toBytes`](xml.md#Xml.toBytes), sent with
the type of what it is, or `application/xml` when it has none of its
own: `response.setBody(try feed.toBytes(), 'application/atom+xml')`.
A content type holding a control character panics, as a header's
value does in [`Message.setHeader`](#Message.setHeader).

**A type a browser would run as a page is sandboxed**: with
`text/html`, `application/xhtml+xml`, `image/svg+xml`,
`application/xml`, `text/xml` or any `…+xml` type (compared whatever
its capitals and parameters), the response also carries
`Content-Security-Policy: sandbox`, beside any policy it already
has. The browser shows the body but runs none of its script, and
treats it as from another site, so it can't reach the visitor's
cookies. Bytes given to `setBody` are often a visitor's upload, and a
[`FormFile`](#FormFile)'s `clientType` is whatever the visitor said: an SVG with a
script in it, sent back as `image/svg+xml`, would otherwise run as
this site. Send a page the program makes with [`Response.setHtml`](#Response.setHtml),
which isn't sandboxed (the development server warns the first time
`text/html` goes through `setBody`), and an embedded file with
[`Response.setFile`](#Response.setFile), which isn't either.

#### setFile {#Response.setFile}

```sk8
constant setFile = (self: Response, file: EmbeddedFile, request: Request<$Params>, contentType: string | null = null, immutable: boolean = false): Response
```

`file`, embedded with `embedFile` or `embedFiles`, as the body, ready
for a browser to keep, or `304 Not Modified` with no body when
`request` says it already holds this version. A route added with
[`Routes.addFile`](#Routes.addFile) answers with it; call it yourself in a handler that
chooses the file or wants more on the response, such as a manual sent
as a download:

```sk8
import @skate.embed [EmbeddedFile];

constant sendManual = (manual: EmbeddedFile, request: Request, response: Response): Response =>
    response.setHeader('content-disposition', 'attachment').setFile(manual, request);
```

**The content type comes from the file's extension**, from a short
table (`css`, `js`, `html`, `json`, `svg`, `png`, `woff2` and the rest
a site's pages link to; `skate explain E0693` lists all 25), compared
whatever its capitals, with `charset=utf-8` on the `text/` types
(`.css` is `text/css; charset=utf-8`). Give `contentType` for an
extension not in it, or to say otherwise. **An extension not in it,
with no `contentType`, is an error from `skate check` when it can
trace the file to its `embedFile`** (E0693); otherwise, a file chosen
while the program runs, it's sent as `application/octet-stream`,
which a browser saves as a download rather than show or run, since a
response can't fail once the request has come.

The response carries **an `ETag`** (the first 16 bytes of the file's
`hash`, in hexadecimal and quotes, so every server and every build of
the same bytes agrees), and **`Cache-Control: no-cache`** (the browser
keeps a copy and asks each time), or with **`immutable = true`**,
`Cache-Control: public, max-age=31536000, immutable` (the browser keeps
it a year without asking, for a file whose path changes with its
contents, such as a build's `app.3f9a1c.css` or the path
`file.toHashedPath()` gives; said in the call, never guessed from the
name). A request whose `If-None-Match` names the tag
(or `W/` it, or `*`) gets **`304 Not Modified`** with the same headers
and no body. A `HEAD` request gets the same headers, and the server
sends it no body. No `Last-Modified` (an embedded file has no honest
date), no ranges: a request for part of the file gets all of it. It's
written in Skate over `setHeader`, `setStatus` and `setBody`'s
unsandboxed twin: an embedded `.html` or `.svg` file is the program's
own, so it runs its script.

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
are), a path not starting with `/`, a path or domain holding `;` or
a control character (a line break, which no header can hold), a
`__Host-` name without `secure` and path `/` or with a domain, a
`__Secure-` name without `secure`, either prefix in other capitals
(`__host-`, which some browsers hold to the rule and others don't),
`sameSite = 'None'` without `secure`, and a `Set-Cookie` line over
4096 bytes, name, encoded value and attributes together, which is
as much as a browser promises to keep. It's written in Skate over
`headers` and `addHeader`.

#### removeCookie {#Response.removeCookie}

```sk8
constant removeCookie = (self: Response, name: string, path: string = '/', domain: string | null = null, secure: boolean = true): Response
```

A copy that tells the browser to forget a cookie: the same cookie with
no value and `Max-Age=0`. `path`, `domain` and `secure` must be what it
was set with, or the browser keeps it.

#### redirect {#Response.redirect}

```sk8
constant redirect = (self: Response, url: string, status: integer = Status.seeOther, otherSite: boolean = false): Response
```

Sends the browser to `url`: 303 See Other by default, the right answer
to a form (the browser follows with a `GET`). `Status.temporaryRedirect`
and `Status.permanentRedirect` keep the method; any other status panics.
So does a `url` that's empty or holds a control character, such as a
line break: text from a request that goes in it is encoded first,
with [`Url.encodeComponent`](#Url.encodeComponent), or filled into a route.

**`url` stays on this site unless `otherSite` is `true`:** a URL with
a scheme (`https://…`) or starting with two slashes (`//host`, or
`/\host`, which a browser reads the same) panics without it. Even
with it, only `http:` and `https:` URLs are sent; `javascript:`,
`data:` and every other scheme panic. So a URL taken from a request,
such as where to go after signing in, can't send visitors to another
site (an *open redirect*); check it first, so a bad one gets a page
rather than a 500:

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
methods the page answers, and a [`TemporaryError`](#TemporaryError) a `retry-after`
header saying how many seconds to wait. A 500 never says why: as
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

A file sent in a form, `<input type="file" />`, as a field of the type
[`Request.decodeForm`](#Request.decodeForm) reads: `FormFile`, `FormFile | null = null` for
an input that may be left empty, or `FormFile[]` for `<input
multiple />`, in the order sent. It's held in memory, within the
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
- `clientType: string`: The file's media type, as the visitor's browser said it. Never
  send the file back with it: a visitor who says `text/html` or
  `image/svg+xml` for a file holding a script has it run as this
  site for whoever opens it ([`Response.setBody`](#Response.setBody) sandboxes those
  types, but a type the app chose from the contents is the fix).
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

**A value whose link wouldn't lead back to the route panics**, naming
the route, the parameter and the value: `''` (an empty segment), `.`
or `..` (which a browser resolves to another folder, encoded or
not), for a parameter or an item of a repeated one, and an empty
array for `:name+`. Check such a value where it's chosen, at
sign-up say, so it never reaches a link.

### Handler {#Handler}

```sk8
type Handler<$Context> = (request: Request, response: Response, context: $Context) => Result<Response, Error>
```

A handler's type: what answers a request, given the app's context.
`Handler<UserContext>` is `(request: Request, response: Response,
context: UserContext) => Result<Response, Error>`, so any function of
that type is one, with nothing to construct, and so is one that leaves
off the context, `(request: Request, response: Response)`: the context
comes last so that a handler that doesn't need it doesn't take it. A
step, which takes the handler it hands on, writes `next:
Handler<UserContext>` ([Steps](#steps)).

### Routes {#Routes}

```sk8
type Routes<$Given, $Inner = $Given> = opaque(RouteList<$Given, $Inner>)
```

The routes of an app as they're added, each a method, a pattern and
a handler: `Routes` is the router, and [`RouteIndex`](#RouteIndex) is the lookup
under it, for writing another. Build one with `Routes.create`, `add`,
`addFile`, `addStep` and `addRoutes`, then **`finish` it into the
[`Router`](#Router) that dispatches**: `$Given` is the context `dispatch` is
given, and `$Inner` the one a handler added now receives, once the
steps above it have run. Nothing outside this file reads or builds
one but through these functions. It's written in Skate over a
`RouteIndex`, as a router of an app's own would be.

#### Routes.create {#Routes.create}

```sk8
constant Routes.create = ($Context: type = type {}, checkOrigin: boolean = true): Routes<$Context, $Context>
```

An empty router for handlers given a `Context`: `Routes.create(Context)`.
Left out, the context is `{}`, nothing: `Routes.create()` is a table
for handlers that take no context, whose `dispatch` is given none. Its
`dispatch` refuses a request another site's page sent
(`request.checkOrigin()`); `checkOrigin = false` turns that off for the
table's routes, for an API no browser calls with its cookies.

#### finish {#Routes.finish}

```sk8
constant finish = (self: Routes<$Given, $Inner>): Router<$Given>
```

The [`Router`](#Router) that dispatches these routes, the only value with
`dispatch`, once every pair of routes for a method has been checked: two that a path
could match with neither more specific **conflict**, and `finish`
refuses the table with a panic naming each conflict and the two lines
that added it (E0692), every one of them at once. In a top-level
constant, `constant pages = Routes.create(Context).add(…).finish();`,
that happens as the program loads, so the server doesn't start, a
reload keeps the version serving, and `skate test` runs no test. A
group added with `addRoutes` is added unfinished; finish the table
that holds it. The check is [`RouteIndex.finish`](#RouteIndex.finish)'s: each route is
added to a `RouteIndex<integer>` at its place in the table.

#### add {#Routes.add}

```sk8
constant add = (self: Routes<$Given, $Inner>, method: Method, pattern: string, handler: (request: Request<$Params extends Data>, response: Response, context: $Inner) => Result<Response, Error>): Routes<$Given, $Inner>
```

A copy of the router with one more route, inside the steps added
before it. The parameters' type is the handler's: `handleEntry`'s
`request: Request<{ id: integer }>` makes `/entries/:id`'s `:id` an
`integer`, and the pattern's names must be its fields (E0690, E0691,
when the program is checked). Conflicts between routes are `finish`'s
to find. A handler that takes a context the steps above it don't make
is E0728, which names the steps that make it.

The handler is given the request its steps hand on, with its route's
values in `params`: a step may change the request's headers or body,
but a step that hands on a request for a path the route doesn't
match panics, naming the route and the path.

#### addStep {#Routes.addStep}

```sk8
constant addStep = (self: Routes<$Given, $Inner>, step: (request: Request, response: Response, next: Handler<$Next>, context: $Inner) => Result<Response, Error>): Routes<$Given, $Next>
```

A copy whose routes added after this run inside `step`, steps in the
order they were added. `step` is a handler with a `next`: it is given
the context the routes above it receive, and calls `next` with the one
those below it do. It can answer without calling `next`, run code
after it, or `.catch` what it returned. [Steps](#steps) has the rules.
A step that leaves off `next` as well answers every request below it,
and the routes after it are given what `dispatch` is, since that's
what `Routes<$Given>` means.

#### addRoutes {#Routes.addRoutes}

```sk8
constant addRoutes = (self: Routes<$Given, $Inner>, group: Routes<$Inner, $Grouped>, prefix: string = ''): Routes<$Given, $Inner>
```

A copy with every route of `group` added, each inside the group's
steps and then this table's steps so far, at its pattern under
`prefix`: `/users` in a group added with `prefix = '/admin'` is
`/admin/users`, and its `/` is `/admin`. The routes join this table's,
so the most specific still wins, and `finish` refuses two that
conflict across groups as within one.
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
`Routes.create(Context).addFile('/css/site.css', stylesheet)`. It's
`add` with a handler that calls [`Response.setFile`](#Response.setFile), so the response is
`setFile`'s (content type, `ETag`, `Cache-Control`, `304`), and a
table that needs something else writes the same `add` itself:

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

What `addFile` adds to that is checked when the table is built. The
route is at **exactly `path`**: a parameter, wildcard or group is
refused (E0694), and `finish` checks the route for conflicts as a
`GET` route, which answers `HEAD` too (any other method gets
`MethodNotAllowed`, with `Allow: GET, HEAD`). **A path computed from
an embedded file is fixed too**: a text template whose every
interpolation is a file's `name`, `path`, or `toHashedPath(…)`,
`` addFile(`/{css.name}`, css) ``, is folded when the program is
checked, so E0694 and the pattern's syntax are checked then, as
`/app.3f9a1c.css`. **To let a browser keep the file for good**, serve
it at the path with its hash in it, which changes whenever the bytes
do: `` .addFile(`{css.toHashedPath()}`, css, immutable = true) ``,
and link to it with the same call
([`toHashedPath`](embed.md#EmbeddedFile.toHashedPath)). **An
extension not in `setFile`'s table, with no `contentType`, is an
error, never a guess**: E0693 when
`skate check` can trace the file to its `embedFile`, a panic when
the table is built otherwise, so a top-level table stops the program
starting rather than send the file as a download.

#### addFiles {#Routes.addFiles}

```sk8
constant addFiles = (self: Routes<$Given, $Inner>, prefix: string, files: EmbeddedFile[], folder: string, contentTypes: Map<string, string> = Map(), immutable: boolean = false): Routes<$Given, $Inner>
```

A copy with one route per file of `files`, each added with
[`Routes.addFile`](#Routes.addFile) at its path with `folder` and its `/` cut from the
front, under `prefix`: for a frontend build's output, whose chunks,
fonts and source maps the browser asks for by names the app never
writes. With Vite's build in `dist/`:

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

- **Each file gets one exact `GET` route**, which answers `HEAD` too,
  with everything `addFile` sends: its content type, an `ETag`,
  `Cache-Control` and `304 Not Modified`. Nothing is looked up from
  the request's path, so no request reaches a file that isn't in
  `files`, and a folder's own path (`/assets/`) has no route: serve a
  page there with `addFile` or `add`.
- **`files` is any array of embedded files**: one `embedFiles`
  pattern, several joined, or some of them, `.filter((file) => …)`.
- **`prefix` is `/`, or fixed segments** that start with `/` and don't
  end with one, as a group's prefix is (E0765).
- **`folder` is the start of every file's path** (E0781): written as
  the paths are (`'dist/assets'`, with no `/` at either end), and
  never worked out from the pattern, so the call shows where each
  route comes from. A file outside it is refused, never skipped.
- **A file's path must be usable as a route as it's written**: ASCII
  letters and digits, `-`, `.`, `_`, `~` and `/`, which build tools
  keep to (E0782). Serve another with `add` and
  [`Response.setFile`](#Response.setFile).
- **The content type comes from each file's extension**, as for
  `addFile`, or from `contentTypes`, by extension, in lower case and
  without its `.`: `contentTypes = Map({ glb: 'model/gltf-binary' })`,
  which also overrides the table. A key that can't be such an
  extension (`GLB`, `.glb`) is refused, since it would never be used,
  and so is a file whose type neither gives (E0693): never guessed.
- **`immutable = true`** sends every file with `Cache-Control: public,
  max-age=31536000, immutable`, for names with a content hash in
  them, so a build's hashed `assets/` and its plain top-level files
  are two calls.

`prefix` and `folder` written in quotes are checked by `skate check`.
The rest is checked as the table is built, every problem at once,
pointing at this call; and `finish` checks each route for conflicts
as any other (E0692). In a top-level constant, both happen as the
program loads, so a mistake stops it starting.

### Router {#Router}

```sk8
type Router<$Given> = opaque(RouterTable<$Given>)
```

A finished table of routes, made by [`Routes.finish`](#Routes.finish): the most
specific route takes a request, whatever order they were added in,
and none of them conflict. A `GET` route answers `HEAD` too.
[Routing](#routing) has the rules.

`pages.dispatch(request, response, context)` finds the route, checks
where the request came from (`checkOrigin`), then runs the handler
inside the steps added above it, or fails with `NotFound`,
`MethodNotAllowed` or `Forbidden`, for `response.answer` to send; a
request no route takes runs no step.

#### routes {#Router.routes}

```sk8
property routes = (self: Router<$Given>): RouteEntry[]
```

Every route of the table, one [`RouteEntry`](#RouteEntry) each, in the order they
were added: a group's routes where `addRoutes` added them, and a
`GET` route once, though it answers `HEAD` too. It reads the table
that dispatches, so it's complete however the table was built, in a
loop or by a function. To see an app's routes, print them from a
script, `skate run src/scripts/routes.sk8`, which imports the app's
table (`import index [pages];`) where this one declares a small one:

```sk8
import @skate.io [print];

constant handleHome = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setText('home'));
constant pages = Routes.create().add('GET', '/', handleHome).finish();

/// Prints each of the app's routes, and where it was added.
export constant main = (): void => {
    for (constant route in pages.routes) {
        constant chain = [...route.steps, route.handler].map((name) => name ?? 'lambda').join(' → ');
        print(`{route.method.padEnd(7)}{route.pattern.padEnd(20)}{chain}  {route.location}`);
    }
};
```

which prints a line per route; one inside a step, added on line 31,
prints as
`GET    /account            requireUser → handleAccount  src/index.sk8:31:6`.

#### dispatch {#Router.dispatch}

```sk8
constant dispatch = (self: Router<$Given>, request: Request, response: Response, context: $Given = {}): Result<Response, Error>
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

`context` is what the routes are given, and is left out only for
routes made with `Routes.create()`, whose context is `{}`:
`pages.dispatch(request, response)`. Routes made for a context are
always handed one (E0356 otherwise).

### RouteEntry {#RouteEntry}

```sk8
type RouteEntry = {
    method: Method,
    pattern: string,
    handler: string | null,
    steps: (string | null)[],
    location: SourceLocation,
}
```

One route of a [`Router`](#Router), as [`Router.routes`](#Router.routes) lists it: its `method`,
its whole `pattern` (a group's prefix joined, `/admin/users/:id`),
the name of its `handler`, the names of the `steps` it runs inside,
outermost first, and the `location` of the `add` or `addFile` that
added it. A function with no name, a lambda, is `null`, in `handler`
or among `steps`; so is the handler `addFile` makes.

### RouteIndex {#RouteIndex}

```sk8
type RouteIndex<$Value> = opaque(IndexList<$Value>)
```

The lookup under a router, for writing another: [`Routes`](#Routes) is the
router, and `RouteIndex` is what it finds its routes in. Each route
is a method, a [`Route`](#Route) and a value of the router's own, `$Value`: a
handler, or a place in the router's own arrays. `finish` checks the
routes for conflicts and makes the [`RouteMatcher`](#RouteMatcher) whose `find` gives
the value of the most specific route that takes a request, by the
rules `Routes` follows ([Routing](#routing)).

A router of an app's own wraps its own `add`, which gives the index
the line it was called from, so a conflict points at the app's code:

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

A handler's typed values come from `route.match(request)`, which
reuses what `find` decoded from the same path, so a route is
matched once a request.

#### RouteIndex.create {#RouteIndex.create}

```sk8
constant RouteIndex.create = ($Value: type): RouteIndex<$Value>
```

An empty lookup for a router of an app's own, each route with a
`Value`: `RouteIndex.create(integer)`, for routes found by their
places in the router's own arrays, or `RouteIndex.create(Page)`, for
a handler type the router names.

#### add {#RouteIndex.add}

```sk8
constant add = (self: RouteIndex<$Value>, method: Method, route: Route<$Params extends Data>, value: $Value, location: SourceLocation, related: Label[] = []): RouteIndex<$Value>
```

A copy of the lookup with one more route, for a router's own `add` to
call: `method` and `route` find `value`. A `GET` route answers `HEAD`
too. `location` is the line that added the
route, which E0692 points at: a router's own `add` passes
`SourceLocation.readCaller()`, so it's the app's call. `related`
labels more lines beside it, as `Routes` labels the `addRoutes` a
route came through. Conflicts are `finish`'s to find.

#### finish {#RouteIndex.finish}

```sk8
constant finish = (self: RouteIndex<$Value>): RouteMatcher<$Value>
```

The [`RouteMatcher`](#RouteMatcher) for this lookup's routes, once every pair for a
method has been checked: two that a path could match with neither more
specific **conflict**, and `finish` refuses the index with a panic
naming each conflict and the two lines that added it (E0692), every
one of them at once, for any router over it. In a top-level constant
that happens as the program loads, so the server doesn't start.

### RouteMatcher {#RouteMatcher}

```sk8
type RouteMatcher<$Value> = opaque(MatcherTable<$Value>)
```

A finished [`RouteIndex`](#RouteIndex), the lookup under a router, made by its
`finish`: `find` gives the value of the most specific route that
takes a request. [`Router`](#Router) is the finished `Routes`, the router.

#### find {#RouteMatcher.find}

```sk8
constant find = (self: RouteMatcher<$Value>, request: Request): Result<$Value, NotFound | MethodNotAllowed>
```

The value of the most specific route that takes `request`, found as a
router finds it before running anything: its method answers the request's (a `GET` route answers `HEAD`), its
pattern matches the raw path, and its values fit their types, so a
route whose values don't fit is passed over and a less specific one
may take the request. Otherwise a `NotFound`, or a
`MethodNotAllowed` when a route takes the path for other methods.
The values decoded are kept for `route.match(request)`, which reuses
them for the same route and path.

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
type EventStreamHandler<$Context = {}, $State = {}> = {
    onOpen: ((stream: EventStream, state: $State, context: $Context) => Result<$State, Error>) | null = null,
    onClose: ((stream: EventStream, state: $State, context: $Context) => Result<void, Error>) | null = null,
}
```

What a stream does when it opens and when it ends: a plain record of
functions, so a library can wrap one in its own. `onOpen` is given the
stream, the state and the context, and returns the state to keep;
`onClose` returns nothing, since nothing follows it. One left `null`
does nothing. Both type arguments default to `{}`, the empty record:
an `EventStreamHandler` has no context and no state.

#### EventStreamHandler.create {#EventStreamHandler.create}

```sk8
constant EventStreamHandler.create = (onOpen: ((stream: EventStream, state: $State, context: $Context) => Result<$State, Error>) | null = null, onClose: ((stream: EventStream, state: $State, context: $Context) => Result<void, Error>) | null = null): EventStreamHandler<$Context, $State>
```

A handler from the functions it has; both are optional. The
context's type is the one the functions that take it name, and `{}`
when neither does, so a handler that never reads the context needs no
type written. A `WebSocketHandler` is another type, refused at
[`Response.setEventStream`](#Response.setEventStream).

`onOpen` runs once the client has the response's head: what it sends
arrives before anything a group sends after it, so it's where a page
gets the current state before the live messages. `onClose` runs once
for every stream whose `onOpen` ran, however it ended, with the last
state `onOpen` returned; it doesn't run if the process is killed.

A function that fails (an error, a panic, the time or memory limit),
or returns a state over `websockets.state`, is logged, and the stream
is ended; `onClose` still runs.

### Application {#Application}

```sk8
type Application<$Context> = {
    context: $Context,
    onRequest: (request: Request, response: Response, context: $Context) => Response,
    onStart: (context: $Context) => Result<void, Error> = (): Result<void, Error> => ok(),
}
```

What `skate serve` serves: the entrypoint's exported constant named
`app`, built with `Application.create`. It holds the context every
function the server calls is given, and those functions. The server
calls `onStart` once when a version of the program begins serving,
then `onRequest` once per request. A test calls them itself, with a
context of its own: `app.onRequest(request, createResponse(), mine)`.

**The server reads that constant, named exactly `app`, and nothing
else**: another file may hold applications under any name. It's a
plain record; only the server's reading of it is native.

- `context: $Context`: What every function the server calls is given last.
- `onRequest: (request: Request, response: Response, context: $Context) => Response`: Answers one request, as [`Application.create`](#Application.create) says.
- `onStart: (context: $Context) => Result<void, Error> = (): Result<void, Error> => ok()`: Runs once per version of the program, in each process. By default
  there's nothing to do.

#### Application.create {#Application.create}

```sk8
constant Application.create = (onRequest: (request: Request, response: Response, context: $Context) => Response, context: $Context = {}, onStart: (context: $Context) => Result<void, Error> = (): Result<void, Error> => ok()): Application<$Context>
```

The application to serve. `context` is built once, as the program
loads, and handed to `onRequest` and `onStart`, last, so a function
that doesn't need it leaves it off. Left out, it's `{}`, the empty
record, for an app that shares nothing between requests:
`Application.create(onRequest = (request, response) =>
response.setText('Hello, world!'))`.

`onRequest` answers one request: it's given the request and a seed
response carrying the project's defaults, and returns the response to
send. It returns a `Response`, never a `Result`, so every failure is
answered the way the program chose: `respond(request, response,
context).catch((error) => ok(response.answer(error)))`.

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

### TemporaryError {#TemporaryError}

```sk8
type TemporaryError extends HttpError = {
    getter retryAfter: Duration,
}
```

An [`HttpError`](#HttpError) the client may send again after a while, such as a
429 Too Many Requests or a 503 Service Unavailable: `retryAfter` says
how long to wait, and `answer` writes it as `Retry-After`, in whole
seconds rounded up, in either format, as it writes `allow` for a
[`MethodNotAllowed`](#MethodNotAllowed). `RateLimited` (`@skate.ratelimit`) and
`SessionBusy` (`@skate.session`) are ones; an app's own may be:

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
before the one that closes it, or a part that isn't a form field.
Either: more fields than [`Request.decodeForm`](#Request.decodeForm)'s `maxFields`. `reason`
says which, and `at` is the byte the reader stopped at.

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
parameter's name (`page`), since a query is no document to point into;
a query with more fields than [`Query.decode`](#Query.decode)'s `maxFields` is one
issue with an empty `path`, the whole query.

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
reason: 'sign in first' })``. [`Router.dispatch`](#Router.dispatch) fails with one for a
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
[`Router.dispatch`](#Router.dispatch) fails with one when no route has the path.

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

### UpgradeRequired {#UpgradeRequired}

```sk8
type UpgradeRequired extends HttpError = {
    reason: string,
    getter message: string,
    getter status: integer,
}
```

A request [`@skate.http.websocket.Response.upgrade`](http/websocket.md#Response.upgrade) can't accept: not a WebSocket handshake,
or one offering only subprotocols the server doesn't speak. `answer`
sends it as a 426, with the `upgrade` and `sec-websocket-version`
headers a handshake needs.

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

### EventStreamClosed {#EventStreamClosed}

```sk8
type EventStreamClosed extends Error = {
    getter message: string,
}
```

Sending on a stream that is closed or closing.

Source: `packages/skate/http.sk8`
