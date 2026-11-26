# @skate.channel

```sk8
import @skate.channel [Channel, ChannelMessage, PublishError];
```

Needs no [grants](../tools/grants.md) of its own: the Redis or
Postgres server it uses needs them, given to
[`@skate.redis.Redis.configure`](redis.md#Redis.configure) or [`@skate.sql.Database.configure`](sql.md#Database.configure).

Channels: a line of text published on a server other processes
share, Redis or Postgres, runs a function in every process subscribed
to it. `import @skate.channel [Channel, ChannelMessage, PublishError];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`Channel`](#Channel) · [`Channel.configure`](#Channel.configure) · [`ChannelMessage`](#ChannelMessage) · [`PublishError`](#PublishError) · [`publish`](#Channel.publish) · [`subscribe`](#Channel.subscribe) · [`subscribed`](#Channel.subscribed) · [`unsubscribe`](#Channel.unsubscribe)

The runtime keeps the connection that listens, **and each message
starts a short, ordinary run**, as a request does, calling the
function the program subscribed with, the context last. A
subscription is made once, usually in the app's `onStart`, and from
then on the runtime calls `onMessage` for each message, as it calls
`onRequest` for each request. Nothing waits for a message: there is
no `next()` to call, and Skate code never waits for anything.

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
  handler**: four servers and one publish are four runs, and a message
  published while nobody listens reaches nobody. So **a subscription
  handler does what every process must each do; work that must happen
  once is a job**: drop this process's cached copy, reload its
  settings, tell its own connections, never send the welcome email. A
  `publish` that a job is waiting is a wake-up; the table it's in
  decides who takes it, and a poll is its `onMissed`. A process's own
  publish reaches it too, in order with everyone else's.
- **A handler that fails** (an error, a panic, time or memory) is
  logged at `error` with its channel, under a reference of its own,
  with the trace:
  ``(`onMessage` for the channel `prices_changed` failed: …)``. The
  next message still runs, and nothing is tried again. A handler runs
  under `[limits] time` as a request does, and holds up every message
  after it on its channel, so it returns quickly.

#### The connection underneath {#connection}

- **Each process holds one connection per Redis server (or Postgres
  database) for its channels**, opened from the `Redis`'s own settings
  (URL, TLS, password, `[network] destinations`) and never one of the
  pooled connections, and **always reads it**, so Redis never sees a
  slow reader. A channel two versions both want is subscribed once.
  When the connection is lost, a warning says so
  (`the subscriber connection to redis://cache.internal was lost: …`,
  or `the listening connection to postgres://…` on Postgres), the
  server reconnects after 100 ms, doubling to 5 s, and subscribes
  again, and each channel's `onMissed` runs once the server has it.
  Redis Cluster and Sentinel aren't supported, as for
  [`@skate.redis.Redis.call`](redis.md#Redis.call).
- **Falling behind:** each channel's messages wait their turn in a
  lane held to **`[profiles.<name>.subscriptions] buffer`** (1MB of
  text). A message that would take it past that drops everything
  waiting, itself too, puts `onMissed` next, and is logged with the
  count; messages after it queue as usual. A message over
  **`message`** (64KB) isn't delivered, and runs `onMissed`; publish
  an id and let the handler read the rest. **`maximum`** (10,000) is
  how many channels a process may subscribe to at once, so a loop that
  subscribes per user and never unsubscribes fails loudly, with a
  panic naming the setting. All three are read as the server starts,
  and a declared profile sets them as it sets every setting.

#### Versions of the program {#versions}

**A subscription belongs to the version of the program that made
it**, as a timer does
([Timers and shared values](process.md#timers-and-shared-values)):
one made in `onStart` (or by the top level) waits until `onStart`
returns `ok`, so a handler never runs before it has, and a failed
`onStart` leaves nothing behind. During a reload both versions'
handlers run for each message, until the old one is released; then
its subscriptions are dropped, named after its timers in the release
line (`version 1: 1 subscription was dropped (prices_changed)`). A
subscription made from a request is memory: a restart forgets it, and
a reload drops it with the old version, so `onStart` makes again, from
the rows, what the program always wants. At shutdown the connections
close first, nothing more runs, and the messages still waiting are
counted in one line.

#### Testing {#testing}

**`interceptChannels()`** from [`@skate.test`](test.md) keeps a test's channels
in the test: for the rest of it, a publish runs this test's
subscribers to that channel at once, before `publish` returns, each as
a run of its own, and nothing reaches a Redis. **On Postgres the
publish still goes through the database**, as `pg_notify` on the
test's own connection, so that the database decides when it's heard,
as it does under a server: at once outside a transaction, when
`db.commit()` returns inside one, never if it rolls back, and once for
the same text twice in one transaction. Such a test needs the database
to be there, as a test of the queries beside the publish does already,
and it hears its own publishes only, even when another test publishes
to the same database at once. Without it, `subscribe` and `publish`
panic, so a test never reaches a real server by accident.

**`loseMessages(channel)`** runs the `onMissed` of this test's
subscription to `channel`, as a lost connection would, since the
function that matters most on a bad day is otherwise the one no test
runs. A test subscribes as the program does, by calling
`app.onStart(context)` with a context of its own, and each test starts
with none.

#### On Postgres {#postgres}

An app already on Postgres gets channels with no other service to
run: `Channel.configure(db, 'jobs')` on a Postgres `Database` is a
`LISTEN`/`NOTIFY` channel, and the database itself can publish to it,
from a trigger, a migration or a hand-typed `NOTIFY`.

```sql
-- Tells every listener when the flags change: the app's own writes, a
-- migration and a hand-typed UPDATE all count.
CREATE FUNCTION tell_flags_changed() RETURNS trigger AS $$
BEGIN PERFORM pg_notify('flags_changed', ''); RETURN NULL; END $$ LANGUAGE plpgsql;
CREATE TRIGGER flags_changed AFTER INSERT OR UPDATE OR DELETE ON flags
    FOR EACH STATEMENT EXECUTE FUNCTION tell_flags_changed();
```

- **The name is taken as written**: each process runs
  `LISTEN "flags_changed"` with the name quoted, so `Jobs` and `jobs`
  are two channels, and a trigger's `pg_notify('Jobs', …)` reaches
  `Channel.configure(db, 'Jobs')`. SQL's own `NOTIFY Jobs` folds an
  unquoted name to `jobs`, as Postgres folds every identifier;
  `pg_notify` takes it as written. A name is at most 63 bytes,
  Postgres's longest identifier, and there are no patterns: a program
  names each channel it listens to.
- **`publish` is `SELECT pg_notify(name, text)` on the request's own
  connection to the `Database`**, so inside `db.beginTransaction()`
  the notification is sent when the transaction commits, and not at
  all if it rolls back: a row and the news of it go together or not at
  all. Two identical publishes (the same channel and text) in one
  transaction arrive once, Postgres's rule; different ones arrive in
  the order published, and transactions in the order they committed.
  The name and the text together may be 7,900 bytes at most (Postgres
  takes under 8,000), and more is a [`PublishError`](#PublishError) before anything is
  sent: publish an id, and let the handler read the rest from the
  database.
- **Each process listens on one connection of its own per database**
  (per URL), opened as any connection from that `Database` is (its TLS
  rules, `[network] destinations`, `[files]` for a socket) and never
  one of the pooled ones. It's always read, since a listener that
  stops holds back the notification queue of the whole Postgres
  server, and it never opens a transaction, inside which a session
  hears nothing. **It must reach Postgres itself**: through PgBouncer
  in transaction mode it hears nothing, and says nothing either;
  session mode works, as does a direct connection beside the pooled
  ones. And since a listener must always be read, a query that runs
  `LISTEN` (or `UNLISTEN`) itself is a `QueryError`: the request's
  connection goes back to the pool when it's done, where nothing reads
  it. `NOTIFY` in SQL is a query like any other.
- **What it costs**: a commit that sent a notification takes a lock
  that serialises such commits across the whole server, so throughput
  is bounded by commits. Delivery is at most once, as on Redis: a
  notification sent while nobody listens reaches nobody. So the table
  is the truth: `onMissed` covers a dropped connection, and a timer
  that polls covers a notification sent while nobody listened.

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

A named channel on a server other processes share: a Redis pub/sub
channel, or a Postgres `LISTEN`/`NOTIFY` one. A description, as a
`Redis` is: making one sends nothing, so one can be made anywhere, its
name computed: ``Channel.configure(cache, `inbox:{user}`)``.

#### Channel.configure {#Channel.configure}

```sk8
constant Channel.configure = (server: Redis | Database, name: string, pattern: boolean = false): Result<Channel, ConfigurationError>
```

The channel `name` on `server`, described as `Redis.configure`
describes a server: it does no I/O, and fails only on a description
that can't be right: an empty name (a literal `''` is refused when the
program is checked, E0688), a SQLite `Database` (nothing else can
listen to it), or on Postgres a pattern or a name over 63 bytes. Two
configured alike are one channel: on Postgres, the same database URL
and the same name. Refusing `pattern = true` on a `Database` when the
program is checked, where the server's type is known, is
**(later)**.

On a Postgres `Database`, the name is taken as written, capitals and
all, so a trigger's `pg_notify('jobs', NEW.id::text)` reaches
`Channel.configure(db, 'jobs')` with no Skate on the sending side
([On Postgres](#postgres)).

With `pattern`, every channel whose name matches `name` as a Redis
glob (`orders.*`, `__keyspace@0__:cart:*`), and `message.channel`
says which. Redis compares every message published on the server,
by anyone, with every pattern anyone holds, so keep patterns few. A
pattern can be subscribed to, not published to (a [`PublishError`](#PublishError)),
and a channel that one of your patterns also matches delivers each
message twice. Redis's own events need its `notify-keyspace-events`
setting, and `__keyevent@0__:expired` is a plain channel whose message
is the key that expired.

#### subscribe {#Channel.subscribe}

```sk8
constant subscribe = (self: Channel, context: $Context, onMessage: (message: ChannelMessage, context: $Context) => Result<void, Error>, onMissed: (channel: string, context: $Context) => Result<void, Error>): void
```

From now on, in this process, `onMessage(message, context)` runs once
per message on the channel, **one at a time, in the order they
arrived**, each as a run of its own; messages on other channels run
side by side. Both functions return `Result<void, Error>`, and take
the context last, so one that doesn't need it leaves it off.

**`onMissed(channel, context)` is required.** It runs whenever
messages may have been lost, and means "anything before now may not
have reached you: put yourself right from the source": a cache
reloads, a page is told to fetch again. It runs when the connection
was lost and is back, when this process fell behind
([The connection underneath](#connection)), when a message was too
large or not UTF-8 text, and when a subscription that wasn't live as
`subscribe` returned becomes live. A subscriber that truly loses
nothing says so where a reader can see it: `() => ok()`, which takes
neither, since a function may leave off the parameters it doesn't
use. Leaving it out is E0401, with that line as the fix.

`context` is kept as it is now, as a timer's is, and one holding a
`Lock` the subscribing request holds panics, naming where it is.
Subscribing again replaces this version's subscription to the
channel. `subscribe` returns nothing and can't fail: it asks the
server and waits for its answer (at most the `Redis`'s `timeout`, or
as long as connecting to the database may take), and when the server
can't be reached it goes on trying, and `onMissed` runs once it is. A
subscription belongs to this version of the program
([Versions of the program](#versions)).

#### unsubscribe {#Channel.unsubscribe}

```sk8
constant unsubscribe = (self: Channel): void
```

Stops this version's subscription: no message that arrives from now
on runs its handler, and the ones still waiting in its lane are
dropped. Does nothing if there is none.

#### subscribed {#Channel.subscribed}

```sk8
property subscribed = (self: Channel): boolean
```

Whether this version of the program is subscribed, in this process.

#### publish {#Channel.publish}

```sk8
constant publish = (self: Channel, text: string): Result<void, PublishError>
```

Sends `text` to every process subscribed to the channel now, this one
included, with `PUBLISH` (or Postgres's `pg_notify`) on the request's
own connection to the server and within its time. Fails with a
[`PublishError`](#PublishError) when the server can't be reached or the channel is a
pattern; nothing is delivered in its place.

A raw `` cache.call(integer, redis`PUBLISH orders {payload}`) `` still
works, and gives the number of subscribers that `publish` drops;
`SUBSCRIBE` through `call` is refused (E0696), since its connection
would be another request's next.

On Postgres, inside `db.beginTransaction()` it's sent when the
transaction commits, and not at all if it rolls back, and the name and
the text together may be 7,900 bytes at most
([On Postgres](#postgres)).

### ChannelMessage {#ChannelMessage}

```sk8
type ChannelMessage = {
    channel: string,
    text: string,
}
```

What arrived, and on which channel: the text as published, and the
channel it came on, so one function can serve several channels with a
`match` on `message.channel`. For a pattern, `channel` is the one that
matched, which is usually the information (a keyspace event's key is
in its channel's name).

## Errors {#errors}

### PublishError {#PublishError}

```sk8
type PublishError extends Error = {
    channel: string,
    reason: string,
    getter message: string,
}
```

A publish that didn't reach the server, or a channel that can't be
published to. `reason` says which.

Source: `packages/skate/channel.sk8`
