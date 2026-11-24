# @skate.http.websocket

```sk8
import @skate.http.websocket [
    WebSocket,
    Closed,
    WebSocketClosed,
    CloseCode,
    WebSocketHandler,
    ConnectionGroups,
];
```

WebSockets: connections a `GET` handler accepts with
[`Response.upgrade`](#Response.upgrade), which the server then holds open on its own
threads, and the [`ConnectionGroups`](#ConnectionGroups) that send one message to many of
them, WebSockets and event streams alike.
`import @skate.http.websocket [WebSocket, WebSocketHandler];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`CloseCode`](#CloseCode) · [`CloseCode.abnormal`](#CloseCode.abnormal) · [`CloseCode.goingAway`](#CloseCode.goingAway) · [`CloseCode.internalError`](#CloseCode.internalError) · [`CloseCode.messageTooBig`](#CloseCode.messageTooBig) · [`CloseCode.noStatus`](#CloseCode.noStatus) · [`CloseCode.normal`](#CloseCode.normal) · [`CloseCode.policyViolation`](#CloseCode.policyViolation) · [`CloseCode.serviceRestart`](#CloseCode.serviceRestart) · [`CloseCode.tryAgainLater`](#CloseCode.tryAgainLater) · [`CloseCode.unauthorized`](#CloseCode.unauthorized) · [`CloseCode.unsupportedData`](#CloseCode.unsupportedData) · [`Closed`](#Closed) · [`ConnectionGroups`](#ConnectionGroups) · [`ConnectionGroups.create`](#ConnectionGroups.create) · [`Response.upgrade`](#Response.upgrade) · [`WebSocket`](#WebSocket) · [`WebSocketClosed`](#WebSocketClosed) · [`WebSocketHandler`](#WebSocketHandler) · [`WebSocketHandler.create`](#WebSocketHandler.create) · [`add`](#ConnectionGroups.add) · [`close` (ConnectionGroups)](#ConnectionGroups.close) · [`close` (WebSocket)](#WebSocket.close) · [`closeAll`](#ConnectionGroups.closeAll) · [`count`](#ConnectionGroups.count) · [`id`](#WebSocket.id) · [`protocol`](#WebSocket.protocol) · [`remove`](#ConnectionGroups.remove) · [`request`](#WebSocket.request) · [`sendBytes`](#WebSocket.sendBytes) · [`sendJson` (ConnectionGroups)](#ConnectionGroups.sendJson) · [`sendJson` (WebSocket)](#WebSocket.sendJson) · [`sendText` (ConnectionGroups)](#ConnectionGroups.sendText) · [`sendText` (WebSocket)](#WebSocket.sendText)

Event streams, which push to a page with nothing coming back, are in
[`@skate.http`](../http.md) ([Event streams](../http.md#event-streams)); the
test client, `connectWebSocket`, is in [`@skate.test`](../test.md).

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

#### Groups of connections {#connection-groups}

**[`ConnectionGroups`](#ConnectionGroups) sends one message to many connections, with no
run per connection.** A group is a name and the open connections in
it: a group per user (`user:{id}`) is how one user's tabs are reached,
a group per page how everyone watching it is. Sending to a group
appends the message to each member's queue on the sending run's
thread, and the server's own threads write it, so sending to ten
thousand connections is ten thousand appends, not ten thousand runs.

```sk8
import @skate.http [Application, Request, Response, Routes];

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
  reached through a channel, by a
  [`@skate.broadcast.Broadcast`](../broadcast.md#Broadcast)). **Make them at the top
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
  ([Event streams](../http.md#event-streams)): `add` and `remove` take either,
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

## Errors {#errors}

### WebSocketClosed {#WebSocketClosed}

```sk8
type WebSocketClosed extends Error = {
    getter message: string,
}
```

Sending on a connection that is closed or closing.

Source: `packages/skate/http/websocket.sk8`
