# @skate.http.websocket

```sk8
import @skate.http.websocket [WebSocket, Closed, WebSocketClosed, CloseCode, WebSocketHandler];
```

Needs no [permissions](../../tools/permissions.md).

WebSockets: connections that a `GET` handler accepts with
[`Response.upgrade`](#Response.upgrade), and that the server then keeps open on its own
threads.
`import @skate.http.websocket [WebSocket, WebSocketHandler];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`CloseCode`](#CloseCode) · [`CloseCode.abnormal`](#CloseCode.abnormal) · [`CloseCode.goingAway`](#CloseCode.goingAway) · [`CloseCode.internalError`](#CloseCode.internalError) · [`CloseCode.messageTooBig`](#CloseCode.messageTooBig) · [`CloseCode.noStatus`](#CloseCode.noStatus) · [`CloseCode.normal`](#CloseCode.normal) · [`CloseCode.policyViolation`](#CloseCode.policyViolation) · [`CloseCode.serviceRestart`](#CloseCode.serviceRestart) · [`CloseCode.tryAgainLater`](#CloseCode.tryAgainLater) · [`CloseCode.unauthorized`](#CloseCode.unauthorized) · [`CloseCode.unsupportedData`](#CloseCode.unsupportedData) · [`Closed`](#Closed) · [`Response.upgrade`](#Response.upgrade) · [`WebSocket`](#WebSocket) · [`WebSocketClosed`](#WebSocketClosed) · [`WebSocketHandler`](#WebSocketHandler) · [`WebSocketHandler.create`](#WebSocketHandler.create) · [`close`](#WebSocket.close) · [`id`](#WebSocket.id) · [`protocol`](#WebSocket.protocol) · [`request`](#WebSocket.request) · [`sendBytes`](#WebSocket.sendBytes) · [`sendJson`](#WebSocket.sendJson) · [`sendText`](#WebSocket.sendText)

Event streams, which send to a page and receive nothing back, are in
[`@skate.http`](../http.md) ([Event streams](../http.md#event-streams)). The
groups that send one message to many connections of either kind are in
[`@skate.http.groups`](groups.md). The test client, `connectWebSocket`, is in
[`@skate.test`](../test.md).

## Recipes {#recipes}

#### WebSockets {#websockets}

**An ordinary `GET` handler accepts a WebSocket (RFC 6455). The server
then keeps the connection open on its own threads, with no worker
waiting on it.** Each event of the connection (it opened, a message
arrived, or it closed) is a short, separate call, under the
request limits. The run calls one of the connection's handler
functions, with the context and the state that the connection keeps.
The state that one function returns is given to the next.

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

- **[`Response.upgrade`](#Response.upgrade) accepts a WebSocket.** There's no
  `Routes.addWebSocket`, because the route is an ordinary `GET`. The
  connection's handler is a [`WebSocketHandler`](#WebSocketHandler), a plain record of
  functions.
- **One connection's runs happen one at a time, in order**: `onOpen`,
  each message as it arrived, then `onClose`. Different connections'
  runs happen side by side, on any worker.
- **The state is the connection's own memory**, such as which room
  it's in, a counter, or how far a protocol has got. It's any `Data`,
  or `{}` when `upgrade` is given none. A function or a `Database` in
  it is refused (E0416), because handles belong in the context. The
  state is frozen (nothing can change it) between runs, and gone when the connection ends.
  Don't keep the visitor in it. The visitor is in the session, which
  any run can read as it is now, with
  `context.sessions.read(socket.request)`. **A state over
  `websockets.state`** (16KB by default, counted as the copy of a
  `Shared` value is) fails the function that returned it.
- **The server keeps `context`, `state`, and the request with the
  connection, frozen**, as it keeps a timer's context. A context can't
  hold something that only the accepting run can use, such as a `Lock`
  it holds: `upgrade` panics, and the panic names where it is
  (`context.guard`).
- **Sending queues a message and returns at once**
  ([`WebSocket.sendText`](#WebSocket.sendText), [`WebSocket.sendJson`](#WebSocket.sendJson), [`WebSocket.sendBytes`](#WebSocket.sendBytes)).
  It never waits for the client, and messages of both kinds arrive in
  the order they were sent.
- **Each kind of message has its own function**, as `setText` and
  `setBody` do, because a function can't take `string | bytes`.
  There's no bare `send`. If you give `bytes` to `sendText`, or text
  to `sendBytes`, that's a type error that suggests the other
  function. There's no `bufferedAmount`, and no `binaryType`, because
  Skate has one `bytes`.
- **`websockets.message` limits binary messages as it limits text.** A
  message over it closes the connection with 1009, checked as the
  pieces arrive. A message of either kind counts against its call's
  `[limits] memory`, as a value that the function made would.
- **Two fixed limits stop a client that sends nothing useful from
  using the server's time.** A message's pieces can have 64KB of
  headers beyond the message's own bytes (about 10,000 empty pieces).
  Past that, the connection closes with 1008, `too many pieces`. A
  client can send 64 pings and pongs in one `websockets.ping`. Past
  that, it closes with 1008, `too many pings`. The server logs each as
  a warning.
- **A group sends text only**
  ([`@skate.http.groups.ConnectionGroups.sendText`](groups.md#ConnectionGroups.sendText),
  [`@skate.http.groups.ConnectionGroups.sendJson`](groups.md#ConnectionGroups.sendJson)). A binary message
  goes to one socket.
- **To make a connection last only as long as its session**, wrap its
  handler with [`@skate.session.SessionStore.guard`](../session.md#SessionStore.guard) where you accept
  the connection. When the session ends, the connection closes with
  3000 (`CloseCode.unauthorized`). While the connection is open, the
  session doesn't go idle. An event changes the session with
  [`@skate.session.SessionStore.updateExisting`](../session.md#SessionStore.updateExisting), given
  `socket.request`.
- **If a function fails** (it returns an error, panics, or runs out of
  time or memory), or returns a state over `websockets.state`, the
  server logs it at `error` with its trace, under the handshake's
  reference. It closes the connection with 1011 (internal error).
  `onClose` still runs, with the last state that was returned. The
  server logs each close that it chose itself, with the reason: `GET
  /socket closed 1011 after 4s: an event's run failed`.
- **A reload closes the old version's connections with 1012, and a
  shutdown closes every connection with 1001**, each after the call in
  flight. In both cases, `onClose` runs on the version that accepted
  the connection (see [*Reloading*](../../tools/reloading.md)). The
  client must reconnect, and gets the version that is serving then.
  Nothing moves a connection to the new version. All of a connection's
  log lines carry its handshake's reference (see
  [*The log*](../../tools/log.md)).
- **To test a WebSocket**, use `connectWebSocket(app, request)` from
  `@skate.test`. It sends `request` to the app as a handshake, and
  adds the handshake's headers (give it `origin` and `host` to test
  the check). It returns a `WebSocketClient`:
  `client.response` is what the app answered (the 101, or the
  refusal). If it upgraded, the connection is open and `onOpen` has
  run. `client.sendText(text)` runs `onTextMessage` immediately, as a
  run of its own, so the next line of the test can read the answer in
  `client.received`, which is every text message that the server sent
  so far. `client.sendBytes(data)` runs `onBinaryMessage` in the same
  way, and `client.receivedBytes` is every binary message, as `bytes`.
  (There are two lists because one list of text and bytes can't be
  typed.) `client.close(code, reason)` closes from the client's side,
  and runs `onClose`. `client.closed` is how the connection ended, by
  either side, or `null`.
- **A test uses no network and no server, and never waits.** The
  profile's `[websockets]` limits apply, with the server's codes: 1009
  for a message over `message`, 1011 for a state over `state`, and
  1013 past `buffer`. A failure is logged as the server logs it, and
  `readLog()` reads it. A handler's functions are ordinary functions
  too, so a test can call them with a context of its own.

## Types {#types}

### WebSocket {#WebSocket}

```sk8
type WebSocket = native
```

An open WebSocket connection, which the server gives to each of its
handler's functions ([WebSockets](#websockets)).

#### sendText {#WebSocket.sendText}

```sk8
constant sendText = (self: WebSocket, text: string): Result<void, WebSocketClosed>
```

Queues `text` as one message and returns at once, without waiting for
the client. Messages of both kinds arrive in the order they were sent.
`sendText` fails only when the connection is closed or closing (in
`onClose` too). If a client falls more than `websockets.buffer`
behind, the server closes its connection with 1013 (try again later),
and doesn't drop messages from it.

#### sendJson {#WebSocket.sendJson}

```sk8
constant sendJson = (self: WebSocket, $Value: type extends Data, value: $Value): Result<void, WebSocketClosed>
```

Sends `value` as text, written as JSON, as `setJson` writes a body.

#### sendBytes {#WebSocket.sendBytes}

```sk8
constant sendBytes = (self: WebSocket, data: bytes): Result<void, WebSocketClosed>
```

Queues `data` as one binary message, byte for byte, and returns at
once. It's like `sendText` for bytes, with the same
`websockets.buffer`. A connection can send both kinds, in any order.

#### close {#WebSocket.close}

```sk8
constant close = (self: WebSocket, code: integer = CloseCode.normal, reason: string = ''): void
```

Closes the connection with `code` and `reason` after the messages
already sent have gone, and then its handler's `onClose` runs. A
second call does nothing. `close` returns `void`, so you can defer it.
The client has 5 seconds to answer the close. A code that can't be
sent (1004, 1005, 1006, 1015, 1016 to 2999, or outside 1000 to 4999)
is a mistake in the program. So is a reason over 123 bytes of UTF-8,
which is the most a close frame holds. It's an error when it's written
in the code (E0433, E0434), and a panic when it's built while the
program runs.

#### protocol {#WebSocket.protocol}

```sk8
property protocol = (self: WebSocket): string | null
```

The subprotocol that [`Response.upgrade`](#Response.upgrade) chose from the client's offer,
or `null` when it chose none.

#### request {#WebSocket.request}

```sk8
property request = (self: WebSocket): Request
```

The request that opened the connection, as the `GET` handler saw it:
its method, URL, headers, and cookies. Read a session from it:
`context.sessions.read(socket.request)`.

#### id {#WebSocket.id}

```sk8
property id = (self: WebSocket): string
```

Text that is unique among this process's open connections, and that
stays the same for every event of the connection. Use it as the key of a
timer or a presence record. It means nothing to a client.

### Closed {#Closed}

```sk8
type Closed = {
    code: integer,
    reason: string,
}
```

How a connection ended, as `onClose` is told: the code and reason that
the client sent, or the server's when the server closed first. The
code is 1005 for a close that carried no code, and 1006 for a
connection that dropped without a close.

- `code: integer`: The close code, one of [`CloseCode`](#CloseCode)'s or one of the program's own.
- `reason: string`: The reason sent with the code, often empty.

### CloseCode {#CloseCode}

```sk8
type CloseCode = integer
```

The codes that a WebSocket closes with: plain `integer`s with names,
like HTTP's in [`@skate.http.status.Status`](status.md#Status). A program's own codes go
from 4000 to 4999. Your code can read `noStatus` (1005) and `abnormal`
(1006) in `onClose`, but nothing sends them.

#### CloseCode.normal {#CloseCode.normal}

```sk8
constant CloseCode.normal
```

The connection has finished its work. [`WebSocket.close`](#WebSocket.close) sends this
code by default.

#### CloseCode.goingAway {#CloseCode.goingAway}

```sk8
constant CloseCode.goingAway
```

The server is shutting down, or the page is going away.

#### CloseCode.unsupportedData {#CloseCode.unsupportedData}

```sk8
constant CloseCode.unsupportedData
```

A message arrived of a kind that the handler has no function for.

#### CloseCode.noStatus {#CloseCode.noStatus}

```sk8
constant CloseCode.noStatus
```

The client's close carried no code. You only read this code, in
`onClose`.

#### CloseCode.abnormal {#CloseCode.abnormal}

```sk8
constant CloseCode.abnormal
```

The connection dropped without a close. You only read this code, in
`onClose`.

#### CloseCode.policyViolation {#CloseCode.policyViolation}

```sk8
constant CloseCode.policyViolation
```

A message broke the program's rules.
[`@skate.http.groups.ConnectionGroups.close`](groups.md#ConnectionGroups.close) sends this code by
default.

#### CloseCode.messageTooBig {#CloseCode.messageTooBig}

```sk8
constant CloseCode.messageTooBig
```

A message was over `websockets.message`.

#### CloseCode.internalError {#CloseCode.internalError}

```sk8
constant CloseCode.internalError
```

One of the handler's functions failed.

#### CloseCode.serviceRestart {#CloseCode.serviceRestart}

```sk8
constant CloseCode.serviceRestart
```

A reload: the client must reconnect, and gets the version that is
serving then.

#### CloseCode.tryAgainLater {#CloseCode.tryAgainLater}

```sk8
constant CloseCode.tryAgainLater: integer
```

The client fell too far behind, or sessions are being checked again.
The client must reconnect.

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

What a connection does when something happens to it. It's a plain
record of functions, so a library can wrap one in its own. Each
function is given the connection, the state, what happened (the
message's text or bytes, or how the connection closed), and the
context. The context is last, so a function that doesn't need it
leaves it off. Each returns the next state, except `onClose`, which
returns nothing, because nothing follows it.

A function left `null` does nothing, with one exception. A message of
a kind with no function closes the connection with 1003 (unsupported
data): a text message with no `onTextMessage`, or a binary message
with no `onBinaryMessage`. The warning names the function to add.
Messages of the other kind work until then.

Both type arguments default to `{}`, the empty record: a
`WebSocketHandler` has no context and no state, and a
`WebSocketHandler<Context>` has no state. [`WebSocketHandler.create`](#WebSocketHandler.create)
takes both types from its functions. If none of the functions takes
the context, its type is `{}`, which any context fits.

#### WebSocketHandler.create {#WebSocketHandler.create}

```sk8
constant WebSocketHandler.create = (onOpen: ((socket: WebSocket, state: $State, context: $Context) => Result<$State, Error>) | null = null, onTextMessage: ((socket: WebSocket, state: $State, text: string, context: $Context) => Result<$State, Error>) | null = null, onBinaryMessage: ((socket: WebSocket, state: $State, data: bytes, context: $Context) => Result<$State, Error>) | null = null, onClose: ((socket: WebSocket, state: $State, closed: Closed, context: $Context) => Result<void, Error>) | null = null): WebSocketHandler<$Context, $State>
```

A handler from the functions it's given. Each is optional, so a
connection that the server only sends to needs only `onOpen`. The
context's type is the one that the functions name, or `{}` when none
names one. A handler that never reads the context therefore needs no
type written: `WebSocketHandler.create(onTextMessage = echo)`.

- `onOpen` runs after the client has its 101, before the first
  message.
- `onTextMessage` runs for each text message, and is given its text,
  already checked to be UTF-8. Text that isn't UTF-8 closes the
  connection with 1007.
- `onBinaryMessage` runs for each binary message, and is given its
  bytes as they came. If they came in pieces, the server joins them
  into one. It never checks them as text.
- `onClose` runs once for every connection whose `onOpen` ran, however
  the connection ended, with the last state that a function returned.
  It doesn't run if the process is killed, so anything that it cleans
  up must also expire without it.

A connection can carry both text and binary messages (such as a text
control channel beside binary media). Each message goes to the
function for its kind, in the order they arrived, and the state passes
from one to the next.

If a function fails (an error, a panic, or the time or memory limit),
or returns a state over `websockets.state`, the server logs it and
closes the connection with 1011 (internal error). `onClose` still
runs.

A function of the wrong type is a type error here. If you give a
function that takes a `string` as `onBinaryMessage`, the error
suggests `onTextMessage`, and the other way round. A state that isn't
the handler's is a type error at [`Response.upgrade`](#Response.upgrade).

## Functions and constants {#functions-and-constants}

### Response.upgrade {#Response.upgrade}

```sk8
constant upgrade = (self: Response, request: Request<$Params>, handler: WebSocketHandler<$Context, $State extends Data>, context: $Context, state: $State = {}, protocols: string[] = []): Result<Response, UpgradeRequired | Forbidden>
```

Accepts a WebSocket: a 101 response that gives the connection to
`handler` after it's sent, with `context` and the first `state` (the
empty record when there's nothing to keep). A `GET` handler returns it
like any other response. So authentication, the route's values, and
the first state come from the request. To refuse a connection, the
`GET` handler fails (`fail Forbidden(…)`). There's no
`Routes.addWebSocket`, because the route is an ordinary `GET`.

`upgrade` fails with `UpgradeRequired` (426) when `request` isn't a
WebSocket handshake, and with `Forbidden` (403) when another site's
page sent it. A handshake carries the visitor's cookies, so `upgrade`
always checks its `Origin` (`checkOrigin` passes every `GET`). An
`Origin` in `[http] trustedOrigins` passes. Any other must be the
request's own scheme, host, and port (`request.url.destination`,
compared without case). A request with no `Origin` isn't from a
browser, and passes. A refusal is logged as a warning: `refused a
cross-origin WebSocket: GET /socket (origin:
https://elsewhere.example)`.

`protocols` lists the subprotocols that the server supports, best
first. `upgrade` chooses the first of them that the client offered,
and names it in the 101. `socket.protocol` says which one it chose. A
client that offered only others is refused with `UpgradeRequired`.

The server keeps `context`, `state`, and `request` with the
connection, frozen, for every event of it. A context that holds
something only this request can use (a `Lock` it holds) panics, and the
panic names where it is (`context.guard`). The state is any `Data` (a
function or a `Database` is refused, E0416), and its size is limited
by `websockets.state`.

## Errors {#errors}

### WebSocketClosed {#WebSocketClosed}

```sk8
type WebSocketClosed extends Error = {
    getter message: string,
}
```

Sending failed, because the connection is closed or closing.

Source: `packages/skate/http/websocket.sk8`
