# @skate.http.websocket

```sk8
import @skate.http.websocket [WebSocket, Closed, WebSocketClosed, CloseCode, WebSocketHandler];
```

Needs no [grants](../../tools/grants.md).

WebSockets: connections a `GET` handler accepts with
[`Response.upgrade`](#Response.upgrade), which the server then holds open on its own
threads.
`import @skate.http.websocket [WebSocket, WebSocketHandler];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`CloseCode`](#CloseCode) · [`CloseCode.abnormal`](#CloseCode.abnormal) · [`CloseCode.goingAway`](#CloseCode.goingAway) · [`CloseCode.internalError`](#CloseCode.internalError) · [`CloseCode.messageTooBig`](#CloseCode.messageTooBig) · [`CloseCode.noStatus`](#CloseCode.noStatus) · [`CloseCode.normal`](#CloseCode.normal) · [`CloseCode.policyViolation`](#CloseCode.policyViolation) · [`CloseCode.serviceRestart`](#CloseCode.serviceRestart) · [`CloseCode.tryAgainLater`](#CloseCode.tryAgainLater) · [`CloseCode.unauthorized`](#CloseCode.unauthorized) · [`CloseCode.unsupportedData`](#CloseCode.unsupportedData) · [`Closed`](#Closed) · [`Response.upgrade`](#Response.upgrade) · [`WebSocket`](#WebSocket) · [`WebSocketClosed`](#WebSocketClosed) · [`WebSocketHandler`](#WebSocketHandler) · [`WebSocketHandler.create`](#WebSocketHandler.create) · [`close`](#WebSocket.close) · [`id`](#WebSocket.id) · [`protocol`](#WebSocket.protocol) · [`request`](#WebSocket.request) · [`sendBytes`](#WebSocket.sendBytes) · [`sendJson`](#WebSocket.sendJson) · [`sendText`](#WebSocket.sendText)

Event streams, which push to a page with nothing coming back, are in
[`@skate.http`](../http.md) ([Event streams](../http.md#event-streams)); the
groups that send one message to many connections of either kind are
in [`@skate.http.groups`](groups.md); the test client, `connectWebSocket`, is
in [`@skate.test`](../test.md).

## Recipes {#recipes}

#### WebSockets {#websockets}

**A WebSocket (RFC 6455) is accepted by an ordinary `GET` handler,
and then held by the server on its own threads, with no worker
waiting on it.** Each thing that happens to the connection (it opened,
a message arrived, it closed) is a short, ordinary run of its own,
under the request limits, calling one of its handler's functions with
the context and the state the connection keeps. The state a function
returns is the one the next is given.

```sk8
import @skate.http [Application, Request, Response, Routes];
import @skate.log [log];

type Context = { greeting: string };

// What this connection remembers between its messages.
type Count = { seen: integer };

constant answer = (
    socket: WebSocket,
    state: Count,
    text: string,
    context: Context,
): Result<Count, Error> => {
    constant seen = state.seen + 1;
    try socket.sendText(`{context.greeting}, message {seen}: {text}`);
    return ok(Count({ seen }));
};

constant goodbye = (
    socket: WebSocket,
    state: Count,
    closed: Closed,
    context: Context,
): Result<void, Error> => {
    log('info', `closed {closed.code} after {state.seen} messages`);
    return ok();
};

constant counter = WebSocketHandler.create(onTextMessage = answer, onClose = goodbye);

constant handleSocket = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => response.upgrade(request, counter, context, Count({ seen: 0 }));

constant pages = Routes.create(Context).add('GET', '/socket', handleSocket).finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = Context({ greeting: 'hello' }));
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
  would. **Two fixed limits keep a client sending nothing from holding
  the server's time**: a message's pieces may spend 64KB on their
  headers beyond its own bytes (about 10,000 empty pieces; past it:
  1008, `too many pieces`), and a client may send 64 pings and pongs
  in one `websockets.ping` (past it: 1008, `too many pings`), each
  logged as a warning. A group sends text only
  ([`@skate.http.groups.ConnectionGroups.sendText`](groups.md#ConnectionGroups.sendText),
  [`@skate.http.groups.ConnectionGroups.sendJson`](groups.md#ConnectionGroups.sendJson)): a binary message
  goes to one socket.
- **A connection that lasts as long as its session** is the handler
  wrapped by [`@skate.session.SessionStore.guard`](../session.md#SessionStore.guard), where the connection
  is accepted: ending the session closes it with 3000
  (`CloseCode.unauthorized`), and while it's open the session doesn't
  go idle. An event changes the session with
  [`@skate.session.SessionStore.updateExisting`](../session.md#SessionStore.updateExisting), given `socket.request`.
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
  connection (see [*Reloading*](../../tools/reloading.md)): a client
  reconnects on either, to the version serving then. Nothing moves a
  connection to the new version. A connection's log lines all carry
  its handshake's reference (see [*The log*](../../tools/log.md)).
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

## Types {#types}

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
[`@skate.http.status.Status`](status.md#Status) gives HTTP's. A program's own go from 4000 to 4999.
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

A message broke the program's rules: what
[`@skate.http.groups.ConnectionGroups.close`](groups.md#ConnectionGroups.close) sends by default.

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
type WebSocketHandler<$Context = {}, $State = {}> = {
    onOpen: ((socket: WebSocket, state: $State, context: $Context) => Result<$State, Error>) | null = null,
    onTextMessage: ((socket: WebSocket, state: $State, text: string, context: $Context) => Result<$State, Error>) | null = null,
    onBinaryMessage: ((socket: WebSocket, state: $State, data: bytes, context: $Context) => Result<$State, Error>) | null = null,
    onClose: ((socket: WebSocket, state: $State, closed: Closed, context: $Context) => Result<void, Error>) | null = null,
}
```

What a connection does when something happens to it: a plain record
of functions, so a library can wrap one in its own. Each is given the
connection, the state, what happened (the message's text or bytes,
or how it closed), and the context last, which one that doesn't need
it leaves off; it returns the next state;
`onClose` returns nothing, since nothing follows it. One left `null`
does nothing, except that a message of a kind with no function closes
the connection with 1003 (unsupported data): a text message with no
`onTextMessage`, a binary message with no `onBinaryMessage`. The
warning names the function to add, and messages of the other kind had
worked until then.

Both type arguments default to `{}`, the empty record: a
`WebSocketHandler` has no context and no state, and a
`WebSocketHandler<Context>` has no state. [`WebSocketHandler.create`](#WebSocketHandler.create)
takes them from its functions, and a handler none of whose functions
takes the context has `{}` for it, which any context fits.

#### WebSocketHandler.create {#WebSocketHandler.create}

```sk8
constant WebSocketHandler.create = (onOpen: ((socket: WebSocket, state: $State, context: $Context) => Result<$State, Error>) | null = null, onTextMessage: ((socket: WebSocket, state: $State, text: string, context: $Context) => Result<$State, Error>) | null = null, onBinaryMessage: ((socket: WebSocket, state: $State, data: bytes, context: $Context) => Result<$State, Error>) | null = null, onClose: ((socket: WebSocket, state: $State, closed: Closed, context: $Context) => Result<void, Error>) | null = null): WebSocketHandler<$Context, $State>
```

A handler from the functions it has. Each is optional, so a
connection the server only pushes to needs only `onOpen`. The
context's type is the one the functions that take it name; when none
does, it's `{}`, so a handler that never reads the context needs no
type written: `WebSocketHandler.create(onTextMessage = echo)`.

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

## Functions and constants {#functions-and-constants}

### Response.upgrade {#Response.upgrade}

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
trustedOrigins` passes; otherwise it must be the request's own
scheme, host and port (`request.url.destination`, without case); a
request with no `Origin` isn't from a browser, and passes. A
refusal is logged as a warning: `refused a cross-origin WebSocket:
GET /socket (origin: https://elsewhere.example)`.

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

## Errors {#errors}

### WebSocketClosed {#WebSocketClosed}

```sk8
type WebSocketClosed extends Error = {
    getter message: string,
}
```

Sending on a connection that is closed or closing.

Source: `packages/skate/http/websocket.sk8`
