# @skate.broadcast

```sk8
import @skate.broadcast [Broadcast];
```

Broadcasting: groups of open connections that reach every process on
a channel, or only this one when given none.
`import @skate.broadcast [Broadcast];`

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`Broadcast`](#Broadcast) · [`Broadcast.create`](#Broadcast.create) · [`add`](#Broadcast.add) · [`count`](#Broadcast.count) · [`remove`](#Broadcast.remove) · [`sendJson`](#Broadcast.sendJson) · [`sendText`](#Broadcast.sendText)

Needs no [grants](../tools/grants.md) of its own: the Redis or
Postgres server it uses needs them, given to
[`@skate.redis.Redis.configure`](redis.md#Redis.configure) or [`@skate.sql.Database.configure`](sql.md#Database.configure).

**A [`Broadcast`](#Broadcast) is what `ConnectionGroups` does in one process, joined
to every other process's through a `Channel`**, so a send on one
server reaches the pages connected to all of them. Make one at the top
level and pass it in the context, as a `ConnectionGroups` is:

```sk8
import @skate.channel [Channel];
import @skate.redis [Redis];

constant cache = Redis.configure('redis://cache.internal') ?? panic('the cache');
constant watchers = Broadcast.create(Channel.configure(cache, 'progress') ?? panic('the channel'));
```

- `watchers.add(connection, group)` in a connection's `onOpen`, and the
  first one in this process starts it listening to the channel.
- `try watchers.sendJson(group, Progress, value)` from anywhere, on any
  server: one publish, and one short run per process to forward it,
  however many connections are in the group.

This file is plain Skate, with no `native` in it (a test keeps it so):
everything it does uses `ConnectionGroups` from [`@skate.http.groups`](http/groups.md) and
`Channel` from [`@skate.channel`](channel.md), which any program can call, and its
source is short enough to read whole.

## Recipes {#recipes}

#### When messages may have been lost {#gaps}

When the channel's `onMissed` runs (a dropped connection, a process
that fell behind), **every connection in every group of that
`Broadcast` here is closed**: a WebSocket with 1013 (try again later)
and the reason `missed messages`, a stream ended. A browser's
`EventSource` reconnects by itself, a page's WebSocket code reconnects
when it's closed with 1013, and each reads where things stand. So **a
connection's `onOpen` adds it, then reads the current state, then
sends it** ([Groups of connections](http/groups.md#connection-groups)), and
nothing sent while it was away is needed.

#### One machine {#one-machine}

One machine needs no channel: one `skate serve` uses every core, so
`Broadcast.create()` reaches every connection there is. With no
channel it's a `ConnectionGroups` whose sends return a `Result`, so a
channel can be added later without changing a caller.

#### `ConnectionGroups` alone, or a `Broadcast`? {#choosing}

A `Broadcast` when more than one process serves the site and a send
should reach all their connections. `ConnectionGroups` itself when
every connection that matters is in this process, when closing a
group (`close`, `closeAll`) is wanted, or when the program wants
another policy than the library's. Each policy in it is a line a
program may disagree with: one channel for every group; the JSON
envelope; sending through the channel even to this process's own
connections; listening from the first `add` and staying subscribed;
closing everyone on a gap. A program that wants another copies the
file and changes the line, or builds from the same parts.

#### A design nothing like it, from the same parts {#inbox}

Notifications for one user needn't go through a channel every process
hears. One Redis channel per user, `` `inbox:{user}` ``, subscribed in
a connection's `onOpen` only while that user has a connection in this
process (`count` says when the last one has gone, and `unsubscribe`
stops listening), delivers each notification to the processes that
hold the user and no other; and "who is online" can be a Redis key
each connection renews with a timer (`SET online:{user} 1 EX 60`
every 30 seconds), which a server that dies stops renewing. That uses
`Channel`, `ConnectionGroups`, `Timers` and `Lock`, a context that
isn't the app's, and nothing from `@skate.broadcast`;
`examples/inbox` builds it, with tests.

#### Testing {#testing}

Under `interceptChannels()` from [`@skate.test`](test.md), a send through a
channel runs this test's forwarding at once (on Postgres, when the
database delivers it: a send inside a transaction at commit), so a
`WebSocketClient` or `EventStreamClient` in the group has it when the
test next uses it, and **`loseMessages(channel)`** runs the gap,
closing the connections. A `Broadcast` with no channel needs neither.

**(later):** an `except` on a send, for a sender that shouldn't get
its own message; and `channel.forward(groups, …)`, forwarding with no
Skate run per process, where measured fan-out needs it.

## Types {#types}

### Broadcast {#Broadcast}

```sk8
type Broadcast = { … }
```

Groups of this process's open connections, joined to every other
process's that made a `Broadcast` on the same channel.

#### Broadcast.create {#Broadcast.create}

```sk8
constant Broadcast.create = (channel: Channel | null = null): Broadcast
```

Groups of this process's connections. With a `channel`, on Redis or
on a Postgres `Database`, what is sent to a group reaches its
connections in every process that made a `Broadcast` on the same
channel; with none, only this process's, which is all there is when
one `skate serve` serves the site.

**Make it at the top level and pass it in the context**, as a
`ConnectionGroups` is: it holds one, and one made inside a request
ends with the request. **Give each `Broadcast` a channel of its own**:
one channel carries all its groups, a program listens to a channel
once, and a second `Broadcast` on the same channel would find it
listened to already, and hear nothing.

#### add {#Broadcast.add}

```sk8
constant add = (self: Broadcast, connection: WebSocket | EventStream, group: string): void
```

From now on `connection`, a `WebSocket` or an `EventStream`, receives
what is sent to `group`, until it closes or is removed. **The first
`add` in a process starts it listening** to the channel, and it
listens from then on: nothing is wired in `onStart`, and a process
that never holds a connection never listens. After a reload the new
version listens from its own first connection, while the old
version's `Broadcast` goes on forwarding to the old connections until
they've closed.

#### remove {#Broadcast.remove}

```sk8
constant remove = (self: Broadcast, connection: WebSocket | EventStream, group: string): void
```

Takes `connection` out of `group`, if it's in it.

#### sendText {#Broadcast.sendText}

```sk8
constant sendText = (self: Broadcast, group: string, text: string): Result<void, PublishError>
```

Sends `text` to every connection in `group`. With a channel it's
published in one JSON envelope, `{"group":"import:7","text":"…"}`,
and every listening process, this one included, forwards it to its
own members in one short run, however many there are: a send costs
one `PUBLISH` (or `pg_notify`) and one run per process, never one per
connection. Going through the channel even to this process's own
members is what gives every process one order. It fails only when the
publish does, and then reaches nobody. With no channel it's sent here
at once, and can't fail.

On Postgres the envelope counts toward a notification's 7,900 bytes,
and a send inside `db.beginTransaction()` on the channel's own
`Database` is delivered when the transaction commits, in the order the
commits happened, and not at all if it rolls back.

#### sendJson {#Broadcast.sendJson}

```sk8
constant sendJson = (self: Broadcast, group: string, $Value: type extends Data, value: $Value): Result<void, PublishError>
```

`value` written once as JSON, and sent as [`Broadcast.sendText`](#Broadcast.sendText) sends.

#### count {#Broadcast.count}

```sk8
constant count = (self: Broadcast, group: string): integer
```

How many of this process's open connections are in `group`. A number
across processes is the program's to keep, in a store.

Source: `packages/skate/broadcast.sk8`
