# @skate.channel

```sk8
import @skate.channel [Channel, ChannelMessage, PublishError];
```

Needs no [permissions](../tools/permissions.md) of its own. The Redis or
Postgres server that it uses needs them, and you give them to
[`@skate.redis.Redis.configure`](redis.md#Redis.configure) or [`@skate.sql.Database.configure`](sql.md#Database.configure).

Channels: a program publishes a line of text on a server that several
processes share, Redis or Postgres, and the text runs a function in
every process subscribed to the channel. `import @skate.channel
[Channel, ChannelMessage, PublishError];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`Channel`](#Channel) · [`Channel.configure`](#Channel.configure) · [`ChannelMessage`](#ChannelMessage) · [`PublishError`](#PublishError) · [`publish`](#Channel.publish) · [`subscribe`](#Channel.subscribe) · [`subscribed`](#Channel.subscribed) · [`unsubscribe`](#Channel.unsubscribe)

The runtime keeps the connection that listens. **Each message starts a
short, ordinary run**, as a request does, which calls the function
that the program subscribed with, with the context last. A program
makes a subscription once, usually in the app's `onStart`. From then
on, the runtime calls `onMessage` for each message, as it calls
`onRequest` for each request. Your code never waits for a message, and
there's no `next()` to call.

```sk8
import @skate.process [Shared];
import @skate.redis [Redis];
import @skate.sql [Database, sql];

type Price = { sku: string, cents: integer };

// Every process keeps the price list in memory, and drops it when any
// process changes a price.
type Prices = { db: Database, cache: Redis, list: Shared<Price[]> };

constant noPrices: Price[] = [];

// Reads the list again: what a message and a loss both call for.
constant reload = (prices: Prices): Result<void, Error> => {
    prices.list.set(try prices.db.fetchAll(Price, sql`SELECT sku, cents FROM prices`));
    return ok();
};

constant changed = (message: ChannelMessage, prices: Prices): Result<void, Error> => reload(prices);

// Some changes may not have reached this process: read from the source.
constant missed = (channel: string, prices: Prices): Result<void, Error> => reload(prices);

// In the app's `onStart`: listen, then fill the list.
constant listen = (prices: Prices): Result<void, Error> => {
    constant pricesChanged = try Channel.configure(prices.cache, 'prices_changed');
    pricesChanged.subscribe(prices, changed, missed);
    return reload(prices);
};

// Wherever a price changes: the row first, then the news, with the sku.
constant setPrice = (prices: Prices, price: Price): Result<void, Error> => {
    try prices.db.execute(sql`UPDATE prices SET cents = {price.cents} WHERE sku = {price.sku}`);
    constant pricesChanged = try Channel.configure(prices.cache, 'prices_changed');
    return pricesChanged.publish(price.sku);
};
```

## Recipes {#recipes}

#### Who runs a message {#delivery}

- **Delivery is at most once, and every subscribed process runs the
  handler.** With four servers, one publish is four runs, and a
  message published while nobody listens reaches nobody. A process's
  own publish reaches it too, in order with everyone else's.
- **Use a subscription handler for what every process must each do**:
  drop this process's cached copy, reload its settings, or tell its
  own connections. **Work that must happen once is a job**, such as
  sending the welcome email. A `publish` that says a job is waiting
  only wakes the processes up. The table that holds the job decides
  which process takes it, and its `onMissed` must poll that table.
- **If a handler fails** (an error, a panic, or the time or memory
  limit), it's logged at `error` with its channel, under a reference
  of its own, with the trace: ``(`onMessage` for the channel
  `prices_changed` failed: …)``. The next message still runs, and
  nothing is tried again. A handler runs under `[limits] time`, as a
  request does. It delays every message after it on its channel, so it
  must return quickly.

#### The connection underneath {#connection}

- **Each process holds one connection per Redis server (or Postgres
  database) for its channels.** The runtime opens it from the
  `Redis`'s own settings (URL, TLS, password, and
  `[network] destinations`), and it's never one of the pooled
  connections. The runtime **always reads it**, so Redis never sees a
  slow reader. If two versions of the program both want a channel, the
  connection subscribes to it once.
- **When the connection is lost**, a warning says so (`the subscriber
  connection to redis://cache.internal was lost: …`, or
  `the listening connection to postgres://…` on Postgres). The server
  reconnects after 100 ms, doubling to 5 s, and subscribes again. Each
  channel's `onMissed` runs once the server has the subscription.
  Redis Cluster and Sentinel aren't supported, as for
  [`@skate.redis.Redis.call`](redis.md#Redis.call).
- **Falling behind:** each channel's messages wait in a queue, which
  holds at most **`[profiles.<name>.subscriptions] buffer`** (1MB of
  text). When a message would take the queue past that, everything
  waiting is dropped, that message too. `onMissed` then runs next, and
  the log gives the count. Messages after it queue as usual.
- **A message over `message`** (64KB) isn't delivered, and runs
  `onMissed`. Publish an id instead, and let the handler read the
  rest.
- **`maximum`** (10,000) is how many channels a process can subscribe
  to at once. A loop that subscribes for each user and never
  unsubscribes therefore panics, and the panic names the setting.
- The server reads all three settings when it starts, and a declared
  profile sets them as it sets every setting.

#### Versions of the program {#versions}

**A subscription belongs to the version of the program that made it**,
as a timer does
([Timers and shared values](process.md#timers-and-shared-values)). A
subscription made in `onStart` (or by the top level) waits until
`onStart` returns `ok`. A handler therefore never runs before
`onStart` has finished, and a failed `onStart` leaves no subscription.

During a reload, both versions' handlers run for each message, until
the old version is released. Its subscriptions are then dropped, and
the log line for the release lists them after its timers (`version 1:
1 subscription was dropped (prices_changed)`). A subscription made
from a request is only in memory: a restart forgets it, and a reload
drops it with the old version. So `onStart` must make again, from the
rows, the subscriptions that the program always needs. At shutdown,
the connections close first, nothing more runs, and one line counts
the messages that are still waiting.

#### Testing {#testing}

**`interceptChannels()`** from [`@skate.test`](test.md) keeps a test's
channels in the test. For the rest of the test, a publish runs this
test's subscribers to that channel at once, before `publish` returns,
each as a separate call. Nothing reaches a Redis server. Without it,
`subscribe` and `publish` panic, so a test never reaches a real server
by accident.

**On Postgres, the publish still goes through the database**, as
`pg_notify` on the test's own connection, so that the database decides
when the message arrives, as it does under a server:

- Outside a transaction, it arrives at once.
- Inside a transaction, it arrives when `db.commit()` returns, and
  never if the transaction rolls back.
- The same text published twice in one transaction arrives once.

Such a test needs the database to be there, as a test of the queries
beside the publish already does. It gets only its own publishes, even
when another test publishes to the same database at once.

**`loseMessages(channel)`** runs the `onMissed` of this test's
subscription to `channel`, as a lost connection would. Otherwise no
test would run that function, and it matters most when something goes
wrong. A test subscribes as the program does, by calling
`app.onStart(context)` with a context of its own. Each test starts
with no subscriptions.

#### On Postgres {#postgres}

An app that already uses Postgres gets channels with no other service
to run. `Channel.configure(db, 'jobs')` on a Postgres `Database` is a
`LISTEN`/`NOTIFY` channel. The database itself can publish to it, from
a trigger, a migration, or a `NOTIFY` that you type by hand.

```sql
-- Tells every listener when the flags change: the app's own writes, a
-- migration and a hand-typed UPDATE all count.
CREATE FUNCTION tell_flags_changed() RETURNS trigger AS $$
BEGIN PERFORM pg_notify('flags_changed', ''); RETURN NULL; END $$ LANGUAGE plpgsql;
CREATE TRIGGER flags_changed AFTER INSERT OR UPDATE OR DELETE ON flags
    FOR EACH STATEMENT EXECUTE FUNCTION tell_flags_changed();
```

- **The name is used exactly as written.** Each process runs
  `LISTEN "flags_changed"` with the name quoted, so `Jobs` and `jobs`
  are two channels, and a trigger's `pg_notify('Jobs', …)` reaches
  `Channel.configure(db, 'Jobs')`. SQL's own `NOTIFY Jobs` changes an
  unquoted name to `jobs`, as Postgres does for every identifier, but
  `pg_notify` uses the name as written. A name is at most 63 bytes,
  which is Postgres's longest identifier. There are no patterns: a
  program names each channel it listens to.
- **`publish` is `SELECT pg_notify(name, text)` on the request's own
  connection to the `Database`.** Inside `db.beginTransaction()`,
  Postgres sends the notification when the transaction commits, and
  not at all if it rolls back. So a row and the message about it are
  sent together or not at all.
- **Postgres delivers two identical publishes in one transaction
  once** (the same channel and text). Different ones arrive in the
  order they were published, and transactions arrive in the order they
  committed.
- **The name and the text together can be 7,900 bytes at most**
  (Postgres takes under 8,000). More is a [`PublishError`](#PublishError) before
  anything is sent. Publish an id, and let the handler read the rest
  from the database.
- **Each process listens on one connection of its own per database**
  (per URL). The runtime opens it as it opens any connection from that
  `Database` (its TLS rules, `[network] destinations`, and `[files]`
  for a socket), and it's never one of the pooled connections. The
  runtime always reads it, because a listener that stops reading holds
  back the notification queue of the whole Postgres server. It never
  opens a transaction on it, because a session receives no
  notifications inside one.
- **The listening connection must reach Postgres itself.** Through
  PgBouncer in transaction mode, it receives nothing, and gives no
  error either. Session mode works, and so does a direct connection
  beside the pooled ones.
- **A query that runs `LISTEN` (or `UNLISTEN`) itself is a
  `QueryError`**, because a listener must always be read. The
  request's connection goes back to the pool when the request is done,
  and nothing reads it there. `NOTIFY` in SQL is a query like any
  other.
- **What it costs**: a commit that sent a notification takes a lock
  that serialises such commits across the whole server, so commits
  limit the throughput.
- **Delivery is at most once, as on Redis**: a notification sent while
  nobody listens reaches nobody. So treat the table as the source of
  truth. `onMissed` covers a dropped connection, and a timer that
  polls covers a notification sent while nobody listened.

| | Redis | Postgres |
|---|---|---|
| Another service to run | Yes | No, for an app already on Postgres |
| Message size | `subscriptions.message` (64KB) | Name and text 7,900 bytes |
| Throughput | Hundreds of thousands a second | Bounded by commits: a server-wide lock on each that notified |
| With the app's transaction | No: sent at once | Yes: sent at commit, dropped on rollback |
| Sent by the database itself (a trigger) | No | Yes |
| Patterns | Yes | No |
| Behind a pooler | Fine | Needs a direct or session-mode connection |
| Connections per process | One more per Redis server | One more per database |

## Types {#types}

### Channel {#Channel}

```sk8
type Channel = native
```

A named channel on a server that several processes share: a Redis
pub/sub channel, or a Postgres `LISTEN`/`NOTIFY` channel. A `Channel`
is only a description, as a `Redis` is. Making one sends nothing, so
you can make one anywhere, with a computed name:
``Channel.configure(cache, `inbox:{user}`)``.

#### Channel.configure {#Channel.configure}

```sk8
constant Channel.configure = (server: Redis | Database, name: string, pattern: boolean = false): Result<Channel, ConfigurationError>
```

The channel `name` on `server`, described as `Redis.configure`
describes a server. It does no I/O, and fails only on a description
that can't be right:

- an empty name (a literal `''` is refused when the program is
  checked, E0688);
- a SQLite `Database`, because nothing else can listen to it;
- on Postgres, a pattern or a name over 63 bytes.

Two channels configured alike are one channel. On Postgres, that means
the same database URL and the same name. Refusing `pattern = true` on
a `Database` when the program is checked, where the server's type is
known, is **(later)**.

On a Postgres `Database`, the name is used exactly as written, with
its capitals. So a trigger's `pg_notify('jobs', NEW.id::text)` reaches
`Channel.configure(db, 'jobs')` with no Skate on the sending side
([On Postgres](#postgres)).

With `pattern`, you get every channel whose name matches `name` as a
Redis glob (`orders.*`, `__keyspace@0__:cart:*`), and
`message.channel` says which channel. Redis compares every message
that anyone publishes on the server with every pattern that anyone
holds, so use few patterns. You can subscribe to a pattern, but not
publish to one (a [`PublishError`](#PublishError)). If one of your patterns also
matches a channel that you subscribe to, that channel delivers each
message twice. Redis's own events need its `notify-keyspace-events`
setting. `__keyevent@0__:expired` is a plain channel, whose message is
the key that expired.

#### subscribe {#Channel.subscribe}

```sk8
constant subscribe = (self: Channel, context: $Context, onMessage: (message: ChannelMessage, context: $Context) => Result<void, Error>, onMissed: (channel: string, context: $Context) => Result<void, Error>): void
```

Subscribes this process to the channel: from now on,
`onMessage(message, context)` runs once per message, **one at a time,
in the order they arrived**, each as a separate call. Messages on
other channels run side by side. Both functions return
`Result<void, Error>` and take the context last, so a function that
doesn't need it leaves it off.

**`onMissed(channel, context)` is required.** It runs whenever
messages may have been lost. It means "anything before now may not
have reached you, so read the source again": a cache reloads, or a
page is told to fetch again. It runs in these cases:

- The connection was lost and is back.
- This process fell behind ([The connection underneath](#connection)).
- A message was too large, or wasn't UTF-8 text.
- A subscription that wasn't live when `subscribe` returned becomes
  live.

If a subscriber really loses nothing, say so where a reader can see
it: `() => ok()`. This function takes neither parameter, because a
function can leave off the parameters it doesn't use. If you leave
`onMissed` out, it's E0401, which suggests that line.

`context` is kept as it is now, as a timer's is. A context that holds
a `Lock` the subscribing request holds panics, and the panic names
where it is. If you subscribe again, the new subscription replaces
this version's subscription to the channel. A subscription belongs to
this version of the program ([Versions of the program](#versions)).

`subscribe` returns nothing and can't fail. It asks the server and
waits for its answer (at most the `Redis`'s `timeout`, or as long as
connecting to the database can take). When the server can't be
reached, the runtime keeps trying, and `onMissed` runs once it's
reached.

#### unsubscribe {#Channel.unsubscribe}

```sk8
constant unsubscribe = (self: Channel): void
```

Stops this version's subscription. A message that arrives from now on
doesn't run its handler, and the messages still waiting in its queue
are dropped. It does nothing if there is no subscription.

#### subscribed {#Channel.subscribed}

```sk8
property subscribed = (self: Channel): boolean
```

Whether this version of the program is subscribed to the channel, in
this process.

#### publish {#Channel.publish}

```sk8
constant publish = (self: Channel, text: string): Result<void, PublishError>
```

Sends `text` to every process that is subscribed to the channel now,
this one included. It uses `PUBLISH` (or Postgres's `pg_notify`) on
the request's own connection to the server, within the request's time.
It fails with a [`PublishError`](#PublishError) when the server can't be reached or the
channel is a pattern, and then nothing is delivered.

A raw `` cache.call(integer, redis`PUBLISH orders {payload}`) `` still
works. It gives the number of subscribers, which `publish` doesn't.
`SUBSCRIBE` through `call` is refused (E0696), because another request
would use its connection next.

On Postgres, inside `db.beginTransaction()`, the message is sent when
the transaction commits, and not at all if it rolls back. The name and
the text together can be 7,900 bytes at most
([On Postgres](#postgres)).

### ChannelMessage {#ChannelMessage}

```sk8
type ChannelMessage = {
    channel: string,
    text: string,
}
```

A message that arrived: the text as published, and the channel it came
on. One function can therefore serve several channels, with a `match`
on `message.channel`. For a pattern, `channel` is the channel that
matched, which is often the information you need (a keyspace event's
key is in its channel's name).

## Errors {#errors}

### PublishError {#PublishError}

```sk8
type PublishError extends Error = {
    channel: string,
    reason: string,
    getter message: string,
}
```

A publish that didn't reach the server, or a publish to a channel that
can't be published to. `reason` says which.

Source: `packages/skate/channel.sk8`
