# @skate.broadcast

```sk8
import @skate.broadcast [Broadcast];
```

Needs no [permissions](../tools/permissions.md) of its own. The Redis or
Postgres server that it uses needs them, and you give them to
[`@skate.redis.Redis.configure`](redis.md#Redis.configure) or [`@skate.sql.Database.configure`](sql.md#Database.configure).

Broadcasting: groups of open connections that reach every process on a
channel, or only this process when you give no channel.
`import @skate.broadcast [Broadcast];`

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`Broadcast`](#Broadcast) · [`Broadcast.create`](#Broadcast.create) · [`add`](#Broadcast.add) · [`count`](#Broadcast.count) · [`remove`](#Broadcast.remove) · [`sendJson`](#Broadcast.sendJson) · [`sendText`](#Broadcast.sendText)

**A [`Broadcast`](#Broadcast) does what `ConnectionGroups` does in one process, and
joins it to every other process through a `Channel`.** A message sent
on one server therefore reaches the pages connected to all of them.
Make a `Broadcast` at the top level and pass it in the context, as you
do a `ConnectionGroups`:

```sk8
import @skate.channel [Channel];
import @skate.redis [Redis];

constant cache = Redis.configure('redis://cache.internal') ?? panic('the cache');
constant watchers = Broadcast.create(Channel.configure(cache, 'progress') ?? panic('the channel'));
```

- Call `watchers.add(connection, group)` in a connection's `onOpen`.
  The first call in this process makes the process listen to the
  channel.
- Call `try watchers.sendJson(group, Progress, value)` from anywhere,
  on any server. It costs one publish, and one short run per process
  to forward it, however many connections are in the group.

This file is plain Skate, with no `native` in it (a test checks).
Everything it does uses `ConnectionGroups` from
[`@skate.http.groups`](http/groups.md) and `Channel` from [`@skate.channel`](channel.md),
which any program can call. Its source is short enough to read
completely.

## Recipes {#recipes}

#### When messages may have been lost {#gaps}

The channel's `onMissed` runs when messages may have been lost (a
dropped connection, or a process that fell behind). **It closes every
connection in every group of that `Broadcast` in this process**: a
WebSocket with 1013 (try again later) and the reason
`missed messages`, and a stream by ending it. A browser's
`EventSource` reconnects by itself, and a page's WebSocket code must
reconnect when it's closed with 1013. Each then reads the current
state. So **a connection's `onOpen` must add the connection, then read
the current state, then send it**
([Groups of connections](http/groups.md#connection-groups)). The
client then needs nothing that was sent while it was away.

#### One machine {#one-machine}

One machine needs no channel. One `skate serve` uses every core, so
`Broadcast.create()` reaches every connection there is. With no
channel, a `Broadcast` is a `ConnectionGroups` whose sends return a
`Result`, so you can add a channel later and not change a caller.

#### `ConnectionGroups` alone, or a `Broadcast`? {#choosing}

Use a `Broadcast` when more than one process serves the site and a
message must reach all their connections. Use `ConnectionGroups`
itself in these cases:

- every connection that matters is in this process;
- you want to close a group (`close`, `closeAll`);
- you want other choices than this file's.

A program might not want one of these choices: one channel for every
group; the JSON envelope; sending through the channel even to this
process's own connections; listening from the first `add` and staying
subscribed; or closing every connection when messages may have been
lost. Each is one line of this file. To change one, copy the file and
change the line, or build from the same parts.

#### A design nothing like it, from the same parts {#inbox}

Notifications for one user don't have to go through a channel that
every process listens to. Use one Redis channel per user,
`` `inbox:{user}` ``. Subscribe to it in a connection's `onOpen`, only
while that user has a connection in this process: `count` says when
the last connection has gone, and `unsubscribe` stops listening. Each
notification then reaches only the processes that hold the user's
connections.

"Who is online" can be a Redis key that each connection renews with a
timer (`SET online:{user} 1 EX 60` every 30 seconds). A server that
dies stops renewing it. This design uses `Channel`,
`ConnectionGroups`, `Timers`, and `Lock`, a context that isn't the
app's, and nothing from `@skate.broadcast`. `examples/inbox` builds
it, with tests.

#### Testing {#testing}

Under `interceptChannels()` from [`@skate.test`](test.md), a message sent
through a channel runs this test's forwarding at once. On Postgres,
the forwarding runs when the database delivers the message, so a
message sent inside a transaction arrives at commit. A
`WebSocketClient` or `EventStreamClient` in the group has the message
when the test next uses the client. **`loseMessages(channel)`** acts
as if messages were lost, and closes the connections. A `Broadcast`
with no channel needs neither function.

**(later):** an `except` on a send, for a sender that shouldn't get
its own message; and `channel.forward(groups, …)`, which forwards with
no Skate run per process, where measurements show that it's needed.

## Types {#types}

### Broadcast {#Broadcast}

```sk8
type Broadcast = { … }
```

Groups of this process's open connections, joined to the groups of
every other process that made a `Broadcast` on the same channel.

#### Broadcast.create {#Broadcast.create}

```sk8
constant Broadcast.create = (channel: Channel | null = null): Broadcast
```

A new, empty set of groups for this process's connections. With a
`channel`, on Redis or on a Postgres `Database`, a message sent to a
group reaches the group's connections in every process that made a
`Broadcast` on the same channel. With no channel, it reaches only this
process's connections, which are all the connections when one
`skate serve` serves the site.

**Make it at the top level and pass it in the context**, as you do a
`ConnectionGroups`. A `Broadcast` holds a `ConnectionGroups`, and one
made inside a request ends with the request. **Give each `Broadcast` a
channel of its own.** One channel carries all the groups of a
`Broadcast`, and a program listens to a channel once. A second
`Broadcast` on the same channel would find that the program already
listens to it, and would receive nothing.

#### add {#Broadcast.add}

```sk8
constant add = (self: Broadcast, connection: WebSocket | EventStream, group: string): void
```

Puts `connection`, a `WebSocket` or an `EventStream`, in `group`: from
now on, it receives what is sent to the group, until it closes or is
removed. **The first `add` in a process makes the process listen to
the channel**, and it listens from then on. You add nothing to
`onStart`, and a process that never holds a connection never listens.
After a reload, the new version listens from its own first connection.
The old version's `Broadcast` continues to forward to the old
connections until they've closed.

#### remove {#Broadcast.remove}

```sk8
constant remove = (self: Broadcast, connection: WebSocket | EventStream, group: string): void
```

Takes `connection` out of `group`, if it's in the group.

#### sendText {#Broadcast.sendText}

```sk8
constant sendText = (self: Broadcast, group: string, text: string): Result<void, PublishError>
```

Sends `text` to every connection in `group`. With a channel, the text
is published in one JSON envelope, `{"group":"import:7","text":"…"}`.
Every process that listens, this one included, forwards it to its own
members in one short run, however many there are. So a send costs one
`PUBLISH` (or `pg_notify`) and one call per process, never one per
connection. The text goes through the channel even to this process's
own members, so that every process gets the messages in the same
order. `sendText` fails only when the publish fails, and the text then
reaches nobody. With no channel, the text is sent in this process at
once, and `sendText` can't fail.

On Postgres, the envelope counts toward a notification's 7,900 bytes.
A send inside `db.beginTransaction()` on the channel's own `Database`
is delivered when the transaction commits, in the order of the
commits, and not at all if it rolls back.

#### sendJson {#Broadcast.sendJson}

```sk8
constant sendJson = (self: Broadcast, group: string, $Value: type extends Data, value: $Value): Result<void, PublishError>
```

Sends `value`, written once as JSON, as [`Broadcast.sendText`](#Broadcast.sendText) sends
text.

#### count {#Broadcast.count}

```sk8
constant count = (self: Broadcast, group: string): integer
```

How many of this process's open connections are in `group`. For a
number across processes, the program must keep the count itself, in a
store.

Source: `packages/skate/broadcast.sk8`
