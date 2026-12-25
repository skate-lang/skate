# @skate.http.groups

```sk8
import @skate.http.groups [ConnectionGroups];
```

Needs no [permissions](../../tools/permissions.md).

Connection groups: named groups of this process's open connections,
both WebSockets and event streams. Use them to send one message to
many connections with no run per connection.
`import @skate.http.groups [ConnectionGroups];`

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`ConnectionGroups`](#ConnectionGroups) · [`ConnectionGroups.create`](#ConnectionGroups.create) · [`add`](#ConnectionGroups.add) · [`close`](#ConnectionGroups.close) · [`closeAll`](#ConnectionGroups.closeAll) · [`count`](#ConnectionGroups.count) · [`remove`](#ConnectionGroups.remove) · [`sendJson`](#ConnectionGroups.sendJson) · [`sendText`](#ConnectionGroups.sendText)

WebSockets are in [`@skate.http.websocket`](websocket.md), and event streams in
[`@skate.http`](../http.md) ([Event streams](../http.md#event-streams)).

## Recipes {#recipes}

#### Groups of connections {#connection-groups}

**[`ConnectionGroups`](#ConnectionGroups) sends one message to many connections, with no
run per connection.** A group is a name and the open connections in
it. A group per user (`user:{id}`) reaches all of one user's tabs, and
a group per page reaches everyone who is watching that page. When you
send to a group, the sending run's thread appends the message to each
member's queue, and the server's own threads write it. So sending to
ten thousand connections is ten thousand appends, not ten thousand
runs.

```sk8
import @skate.http [Application, Request, Response, Routes];
import @skate.http.websocket [WebSocket, WebSocketHandler];

type Context = { groups: ConnectionGroups };

// Which order a page is watching.
type Watching = { order: integer };

// Puts the page's connection in its order's group as it opens.
constant follow = (socket: WebSocket, state: Watching, context: Context): Result<Watching, Error> => {
    context.groups.add(socket, `order:{state.order}`);
    return ok(state);
};

constant watcher = WebSocketHandler.create(onOpen = follow);

constant watch = (
    request: Request<{ id: integer }>,
    response: Response,
    context: Context,
): Result<Response, Error> =>
    response.upgrade(request, watcher, context, Watching({ order: request.params.id }));

// An ordinary request, with no connection of its own: every page
// watching the order hears that it shipped.
constant ship = (
    request: Request<{ id: integer }>,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    context.groups.sendJson(`order:{request.params.id}`, type { status: string }, { status: 'shipped' });
    return ok(response.setText('shipped'));
};

constant pages = Routes.create(Context)
    .add('GET', '/orders/:id/watch', watch)
    .add('POST', '/orders/:id/ship', ship)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({ groups: ConnectionGroups.create() }),
    onRequest = respond,
);
```

- **Groups are kept in this process's memory.** They do no I/O, so
  nothing here can fail or returns a `Result`. They share nothing with
  another process: to reach the browsers connected to other processes,
  use a channel, through a [`@skate.broadcast.Broadcast`](../broadcast.md#Broadcast).
- **Make the groups at the top level and pass them in the context.** A
  request's handler, a timer, and a connection's own functions can
  then all reach the same groups. Groups made while a request, a
  timer, or a connection's event runs are gone when it's done, and
  using them after that panics. Two `ConnectionGroups` share no names,
  so two libraries can't use the same group by accident, and a test
  has groups of its own.
- **Each version of the program has its own groups**, as it has its
  own top-level constants. After a reload, the new version's code sends
  to the new version's groups, and the connections that the old
  version accepted stay in the old version's groups.
- **Only the server's code adds a connection to a group.** A client
  can't name a group and listen to it: the client asks, and a handler
  decides.
- **Every member gets the messages in the same order**, and a sender
  that is a member gets its own message. If a handler adds its
  connection, then reads the current state and sends it, it might send
  an update that the state already holds, but it can't miss one.
- **A connection leaves all its groups when it closes**, however it
  closed. So a group holds only open connections, and a message sent
  after a member closed still reaches the others. To count connections
  across processes, the program must keep the count itself, in a
  store.
- **An event stream is a member like a WebSocket**
  ([Event streams](../http.md#event-streams)). `add` and `remove` take
  either, and one group can hold both. A message reaches both kinds
  with no run. `close` and `closeAll` end a stream. A stream has no
  close code, so the code and the reason are only for WebSockets.
- **In a test**, a `WebSocketClient` reads what was sent to it when
  the test next uses the client (`received`, `closed`, `sendText`,
  `close`). That includes messages from its own connection's functions
  and from a group. A close that a group sent also closes the client
  then, and runs `onClose`. So a client that the test doesn't use
  isn't reading, and falls behind as a slow client would. The test's
  own code can send to a group, and can call `app.onRequest(…)` to
  send from a request.

## Types {#types}

### ConnectionGroups {#ConnectionGroups}

```sk8
type ConnectionGroups = native
```

Named groups of this process's open connections, to send one message
to many: a group per user (`user:{id}`), per page, or per import.
Groups are kept in memory and do no I/O, so nothing here can fail, and
they share nothing with another process. Make them at the top level
and pass them in the context, so that a request's handler, a timer,
and a connection's own functions all send to the same groups. Each
version of the program has its own groups, as it has its own top-level
values.

A group's name is any text up to 255 bytes of UTF-8 (a longer one
panics). A connection leaves all its groups when it closes, so a group
holds only open connections. A group with no connections doesn't
exist. Only the server's code puts a connection in a group: a client
can ask, and a handler decides.

#### ConnectionGroups.create {#ConnectionGroups.create}

```sk8
constant ConnectionGroups.create = (): ConnectionGroups
```

A new, empty set of groups, which shares no names with any other. Make
it at the top level and pass it in the context.

#### add {#ConnectionGroups.add}

```sk8
constant add = (self: ConnectionGroups, connection: WebSocket | EventStream, name: string): void
```

Puts `connection`, a WebSocket or an event stream, in the group `name`
until the connection closes or is removed. If you add it again,
nothing changes: it still gets each message once. One group can hold
both kinds.

#### remove {#ConnectionGroups.remove}

```sk8
constant remove = (self: ConnectionGroups, connection: WebSocket | EventStream, name: string): void
```

Takes `connection` out of the group `name`, if it's in the group.

#### sendText {#ConnectionGroups.sendText}

```sk8
constant sendText = (self: ConnectionGroups, name: string, text: string): void
```

Queues `text` as one message for every connection in the group `name`,
and returns at once. It runs no code for the connections: each gets
the message as if you had called `sendText(text)` on it. Every member
gets the messages in the same order, and a sender in the group gets
its own message. If a member is more than its buffer behind
(`websockets.buffer` or `eventStreams.buffer`), the server closes it,
a WebSocket with 1013 (try again later), and the others still get the
message. Sending to a group with no one in it does nothing.

#### sendJson {#ConnectionGroups.sendJson}

```sk8
constant sendJson = (self: ConnectionGroups, name: string, $Value: type extends Data, value: $Value): void
```

Sends `value` to every connection in the group `name`, as `sendText`
does. The value is written once as JSON, as `setJson` writes a body.

#### close {#ConnectionGroups.close}

```sk8
constant close = (self: ConnectionGroups, name: string, code: integer = CloseCode.policyViolation, reason: string = ''): void
```

Closes every connection in the group `name` with `code` and `reason`,
after what was already sent to it, as `socket.close` does. An event
stream has no close code, so it's only ended. Each connection's
`onClose` runs then. A code that can't be sent, or a reason over 123
bytes, is a mistake, as it is for [`WebSocket.close`](websocket.md#WebSocket.close) (E0433, E0434; a
panic when it's built while the program runs).

#### closeAll {#ConnectionGroups.closeAll}

```sk8
constant closeAll = (self: ConnectionGroups, code: integer, reason: string = ''): void
```

Closes every connection in any of these groups, as `close` closes one
group's. Use it when the program must stop serving them.

#### count {#ConnectionGroups.count}

```sk8
constant count = (self: ConnectionGroups, name: string): integer
```

How many of this process's open connections are in the group `name`.
Each counts once, however often it was added. For a number across
processes, the program must keep the count itself, in a store. A
library can use this count to listen for something only while the
group has members, or to see that a group is now empty.

Source: `packages/skate/http/groups.sk8`
