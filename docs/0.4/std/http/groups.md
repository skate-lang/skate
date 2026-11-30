# @skate.http.groups

```sk8
import @skate.http.groups [ConnectionGroups];
```

Needs no [grants](../../tools/grants.md).

Connection groups: named groups of this process's open connections,
WebSockets and event streams alike, for sending one message to many
of them with no run per connection.
`import @skate.http.groups [ConnectionGroups];`

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`ConnectionGroups`](#ConnectionGroups) · [`ConnectionGroups.create`](#ConnectionGroups.create) · [`add`](#ConnectionGroups.add) · [`close`](#ConnectionGroups.close) · [`closeAll`](#ConnectionGroups.closeAll) · [`count`](#ConnectionGroups.count) · [`remove`](#ConnectionGroups.remove) · [`sendJson`](#ConnectionGroups.sendJson) · [`sendText`](#ConnectionGroups.sendText)

WebSockets are in [`@skate.http.websocket`](websocket.md), and event streams in
[`@skate.http`](../http.md) ([Event streams](../http.md#event-streams)).

## Recipes {#recipes}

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
mistake, as it is for [`WebSocket.close`](websocket.md#WebSocket.close) (E0433, E0434; a panic when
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

Source: `packages/skate/http/groups.sk8`
