# @skate.broadcast

## Broadcasting {#broadcasting}

**A `Broadcast` is groups of connections that reach every process on a channel**: what `ConnectionGroups` does in one process, joined to every other process's through a `Channel`, so a send on one server reaches the pages connected to all of them. It's in `@skate.broadcast`, and it's plain Skate with no `native` in it (a test keeps it so), built from `ConnectionGroups` and `Channel` as any program could build it. Here it is, whole:

<!-- example: packages/skate/broadcast.sk8 -->
```sk8
// Broadcasting: groups of open connections that reach every process on
// a channel, or only this one when given none.
// `import @skate.broadcast [Broadcast];`
//
// This file is plain Skate, with no `native` in it: everything it does
// uses `ConnectionGroups` from `@skate.http` and `Channel` from
// `@skate.channel`, which any program can call. Each policy in it is a
// line a program may want otherwise: one channel for every group; the
// JSON envelope; sending through the channel even to this process's own
// connections; listening from the first `add` and staying subscribed;
// closing everyone on a gap. A program that wants another copies the
// file and changes the line, or builds from the same parts.
//
// Make one at the top level and pass it in the context, as a
// `ConnectionGroups` is:
//
//     constant watchers = Broadcast.create(try Channel.configure(cache, 'progress'));
//
// - `watchers.add(connection, group)` in a connection's `onOpen`, and the
//   first one in this process starts it listening to the channel.
// - `try watchers.sendJson(group, Progress, value)` from anywhere, on any server:
//   one publish, and one short run per process to forward it, however
//   many connections are in the group.

import @skate.channel [Channel, ChannelMessage, PublishError];
import @skate.http [CloseCode, ConnectionGroups, EventStream, WebSocket];
import @skate.json [Json];

// Groups of this process's open connections, joined to every other
// process's that made a `Broadcast` on the same channel.
export type Broadcast = { private groups: ConnectionGroups, private channel: Channel | null };

// Groups of this process's connections. With a `channel`, what is sent
// to a group reaches its connections in every process that made a
// `Broadcast` on the same channel; with none, only this process's, which
// is all there is when one `skate serve` serves the site. One channel
// carries every group, so give each `Broadcast` a channel of its own: a
// program listens to a channel once, and a second `Broadcast` on the
// same one would find it listened to already, and hear nothing.
export constant Broadcast.create = (channel: Channel | null = null): Broadcast =>
    Broadcast({ groups: ConnectionGroups.create(), channel });

// What travels on the channel: the group, and the text for it.
type Carried = { group: string, text: string };

// From now on `connection` receives what is sent to `group`, until it
// closes or is removed. The first connection in this process starts it
// listening to the channel, and it listens from then on.
export constant add = (
    self: Broadcast,
    connection: WebSocket | EventStream,
    group: string,
): void => {
    self.groups.add(connection, group);
    constant channel = self.channel;
    if (channel != null && channel.subscribed == false) {
        channel.subscribe(self, forward, resynchronise);
    }
};

// Takes `connection` out of `group`, if it's in it.
export constant remove = (
    self: Broadcast,
    connection: WebSocket | EventStream,
    group: string,
): void => self.groups.remove(connection, group);

// Sends `text` to every connection in `group`. With a channel it's
// published, and every process forwards it to its own members, this one
// included, so every process sees one order; it fails only when the
// publish does, and then reaches nobody. With none it's sent here at
// once, and can't fail.
export constant sendText = (
    self: Broadcast,
    group: string,
    text: string,
): Result<void, PublishError> => {
    constant channel = self.channel;
    if (channel == null) {
        self.groups.sendText(group, text);
        return ok();
    }
    try channel.publish(Json.encode(Carried, Carried({ group, text })));
};

// `value` written once as JSON, and sent as `sendText` sends.
export constant sendJson = (
    self: Broadcast,
    group: string,
    $Value: type extends Data,
    value: $Value,
): Result<void, PublishError> => self.sendText(group, Json.encode($Value, value));

// How many of this process's open connections are in `group`. A number
// across processes is the program's to keep, in a store.
export constant count = (self: Broadcast, group: string): integer => self.groups.count(group);

// A message arrived on the channel: one run in this process, however
// many connections are in its group.
constant forward = (broadcast: Broadcast, message: ChannelMessage): Result<void, Error> => {
    constant carried = try Json.decode(Carried, message.text);
    broadcast.groups.sendText(carried.group, carried.text);
    return ok();
};

// Messages may have been lost. Every connection here is closed with
// "try again later", so each client reconnects and reads where things
// stand.
constant resynchronise = (broadcast: Broadcast, channel: string): Result<void, Error> => {
    broadcast.groups.closeAll(CloseCode.tryAgainLater, 'missed messages');
    return ok();
};
```

- **`Broadcast.create(channel = null)`** makes one. With a `Channel`, on Redis or on a Postgres `Database`, a send reaches the group's connections in every process that made a `Broadcast` on the same channel; with none, only this process's. **Make it at the top level and pass it in the context**, as a `ConnectionGroups` is: it holds one, and one made inside a run ends with the run. **Give each `Broadcast` a channel of its own**: one channel carries all its groups, a program listens to a channel once, and a second `Broadcast` on the same channel would find it listened to already, and hear nothing.
- **`add(connection, group)` and `remove(connection, group)`** are the groups' own, for a `WebSocket` or an `EventStream`. **The first `add` in a process starts it listening** to the channel, and it listens from then on: nothing is wired in `onStart`, and a process that never holds a connection never listens. After a reload the new version listens from its own first connection, while the old version's `Broadcast` goes on forwarding to the old connections until they've closed.
- **`sendText(group, text)` and `sendJson(group, Type, value)` return `Result<void, PublishError>`.** With a channel, the text is published in one JSON envelope, `{"group":"import:7","text":"…"}`, and every listening process, this one included, forwards it to its own members in one short run, however many there are: a send costs one `PUBLISH` (or `pg_notify`) and one run per process, never one per connection. Going through the channel even to this process's own members is what gives every process one order. A send fails only when the publish does, and then reaches nobody; with no channel it's sent here at once and can't fail. On Postgres the envelope counts toward a notification's 7,900 bytes, and a send inside `db.beginTransaction()` on the channel's own `Database` is delivered when the transaction commits, in the order the commits happened, and not at all if it rolls back.
- **`count(group)`** is how many of this process's open connections are in the group. A count across processes is the program's to keep, in a store.
- **When messages may have been lost** (the channel's `onMissed`: a dropped connection, a process that fell behind), **every connection in every group of that `Broadcast` here is closed**: a WebSocket with 1013 (try again later) and the reason `missed messages`, a stream ended. A browser's `EventSource` reconnects by itself, a page's WebSocket code reconnects when it's closed with 1013, and each reads where things stand. So **a connection's `onOpen` adds it, then reads the current state, then sends it** ([*Groups of connections*](http.md#connection-groups)), and nothing sent while it was away is needed.
- **One machine needs no channel**: one `skate serve` uses every core, so `Broadcast.create()` reaches every connection there is. With no channel it's a `ConnectionGroups` whose sends return a `Result`, so a channel can be added later without changing a caller.
- **`ConnectionGroups` alone, or a `Broadcast`?** A `Broadcast` when more than one process serves the site and a send should reach all their connections. `ConnectionGroups` itself when every connection that matters is in this process, when closing a group (`close`, `closeAll`) is wanted, or when the program wants another policy than the library's. Each policy in it is a line a program may disagree with: one channel for every group, the envelope, sending through the channel even to itself, listening from the first `add` and staying subscribed, closing everyone on a gap. A program that wants another copies the file and changes the line, or builds from the same parts.
- **A design nothing like it, from the same parts:** notifications for one user needn't go through a channel every process hears. One Redis channel per user, `` `inbox:{user}` ``, subscribed in a connection's `onOpen` only while that user has a connection in this process (`count` says when the last one has gone, and `unsubscribe` stops listening), delivers each notification to the processes that hold the user and no other; and "who is online" can be a Redis key each connection renews with a timer (`SET online:{user} 1 EX 60` every 30 seconds), which a server that dies stops renewing. That uses `Channel`, `ConnectionGroups`, `Timers` and `Lock`, a context that isn't the app's, and nothing from `@skate.broadcast`; `examples/inbox` builds it, with tests.
- **Testing:** under `interceptChannels()`, a send through a channel runs this test's forwarding at once (on Postgres, when the database delivers it: a send inside a transaction at commit), so a `WebSocketClient` or `EventStreamClient` in the group has it when the test next uses it, and **`loseMessages(channel)`** runs the gap, closing the connections. A `Broadcast` with no channel needs neither.
- **(later):** an `except` on a send, for a sender that shouldn't get its own message; and `channel.forward(groups, …)`, forwarding with no Skate run per process, where measured fan-out needs it.
