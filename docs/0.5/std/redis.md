# @skate.redis

```sk8
import @skate.redis [redis, RedisCommand, Redis, CommandError, RedisError];
```

Needs the server in
[`[network] destinations`](../tools/permissions.md#network), or its
socket in [`[files] write`](../tools/permissions.md#files), for
[`Redis.configure`](#Redis.configure), with a `rootCertificate` file in `read`.

Commands for a Redis server, written as templates,
`` redis`SET page:{path} {body} EX 300` ``. You send them one at a
time or several together, and each reply is read into the type that
the call names. [`Redis.lock`](#Redis.lock) takes a lock that every process using
the server sees. Sessions and rate limits can be kept there too
([`@skate.session.SessionBackend.fromRedis`](session.md#SessionBackend.fromRedis),
[`@skate.ratelimit.RateBackend.fromRedis`](ratelimit.md#RateBackend.fromRedis)).
`import @skate.redis [redis, Redis, RedisCommand, RedisError];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`@toString(RedisCommand)`](#@toString(RedisCommand)) · [`CommandError`](#CommandError) · [`Redis`](#Redis) · [`Redis.configure`](#Redis.configure) · [`RedisCommand`](#RedisCommand) · [`RedisError`](#RedisError) · [`call`](#Redis.call) · [`connect`](#Redis.connect) · [`lock`](#Redis.lock) · [`redis`](#redis) · [`sendPipeline`](#Redis.sendPipeline)

```sk8
import @skate.errors [DecodeError];
import @skate.timestamp [Duration];

// The password comes from the environment, as a `Secret<string>`.
constant cacheAt = (password: Secret<string>): Redis =>
    Redis.configure('rediss://cache.example.com', password = password) ?? panic('the cache');

// A page kept five minutes: the path joined into the key, the body one argument whatever it holds.
constant keep = (path: string, body: bytes, ttl: Duration): RedisCommand =>
    redis`SET page:{path} {body} EX {ttl.toSeconds()}`;

// A hash read as a record: each field from the entry of its name, its text read as the field's type.
type Profile = { name: string, visits: integer };

constant profileOf = (cache: Redis, id: string): Result<Profile, RedisError | DecodeError> =>
    cache.call(Profile, redis`HGETALL profile:{id}`);

// A rate limit in one round trip: this visit counted, and how long the window has left.
type Window = { count: integer, remaining: integer };

constant visit = (cache: Redis, visitor: string): Result<Window, RedisError | DecodeError> =>
    cache.sendPipeline(
        Window,
        { count: redis`INCR rate:{visitor}`, remaining: redis`PTTL rate:{visitor}` },
        atomic = true,
    );
```

List the server in `skate.toml`:

```toml
[network]
destinations = ['rediss://cache.example.com']
```

## Recipes {#recipes}

#### Writing a command {#commands}

- **A command is a `redis` template**, a [`RedisCommand`](#RedisCommand), in Redis's
  own words: `` redis`SET page:{path} {body} EX 300` `` is the line
  on `SET`'s page in Redis's documentation. Words are split at
  spaces and line breaks. One template covers every command, and
  there's no function for each command.
- **An interpolation on its own is one argument, whatever it
  holds.** So a value with a space or a line break in it can't
  become two arguments or a second command, and `bytes` go as they
  are. It takes text, `bytes`, any integer, `float`, or `decimal`
  (written as a text template writes them), or a `Secret` of one.
  **An array is one argument for each item**
  (`` redis`DEL {keys}` ``, none for an empty one). **A
  `RedisCommand` is inserted as code**, and its words follow as arguments
  of their own.
- **An interpolation inside a word joins it**: `page:{path}`,
  `rate:{visitor}:{minute}`. It takes text and whole numbers only
  (E0698). **Quotes make one argument of literal text with spaces**,
  `"hello there"` or `'it is'`. A quote starts a word, and its
  closing quote ends it. An interpolation inside quotes is an error,
  and its fix takes the quotes away (E0695).
- **An interpolation refuses these, and each error gives the
  conversion to write (E0698):** a `boolean` (Redis says yes or no
  with `1` and `0`, or with a word such as `NX`), `null` (every
  argument is sent, so write the command without it), a `Duration`
  or `Timestamp` (the word before it gives the unit:
  `{ttl.toSeconds()}` after `EX`, `{at.toMilliseconds()}` after
  `PXAT`), and records and maps (write them field by field: `name
  {profile.name} visits {profile.visits}`). A placeholder is an
  error (E0699).
- **The command's name is written out** (E0697). So when the program
  is checked, a command that would change the connection for the
  other requests that share it is refused, and the error says what
  to write instead (E0696). These are subscribing, `MULTI`, `EXEC`,
  `DISCARD`, `WATCH`, `SELECT` (the database is in the URL), `AUTH`
  and `HELLO` (they're `configure`'s), `RESET`, `QUIT`, `MONITOR`,
  `SYNC`, `PSYNC`, `CLIENT REPLY`, `CLIENT TRACKING`, and
  `CLIENT CACHING`. The server finds a command it doesn't know, or a
  misspelt option, as a database finds a query's mistakes.
- **In a text template, a command shows its words with `?` for each
  value**, one for each argument: `SET page:? ? EX 300`, or
  `DEL ? ? ?` for an array of three. That is what a log line or an
  error carries, never a key or a value.

#### How a reply is read {#replies}

[`Redis.call`](#Redis.call) reads its reply as the type it's given, and
[`Redis.sendPipeline`](#Redis.sendPipeline) reads each of its replies the same way:

- Text reads as a `string` or as `bytes`, as sent. A `string` must
  be UTF-8. If it isn't, that's a [`DecodeError`](errors.md#DecodeError) that names the first
  byte that's wrong, with `bytes` as the fix.
- A number reads as an integer type, `float`, or `decimal`. A number
  out of an integer type's range is an issue, and is never wrapped.
  A `decimal` keeps its decimal places (`1.50`), and `inf` isn't one.
- `T | null` reads a reply that may be null, as `GET` of a missing
  key is. `T[]` or `Set<T>` reads an array or a set. `Map<K, V>`
  reads a map, with its keys read as `K`. A literal type such as
  `'OK'` reads text that's equal to it. A `Secret<T>` reads as `T`,
  and is never shown in an issue.

**There are three conversions:**

- A bulk string is text, and it's read into the declared type,
  because Redis stores and sends numbers as strings (`GET counter`
  is an `integer`; `"42a"` isn't one).
- The integers 0 and 1 read as a `boolean`, because that's how Redis
  answers yes or no (`SISMEMBER`, `EXISTS`).
- **A record reads from a map by its fields' names.** An extra entry
  is ignored. A missing field takes its default, and is an issue
  when it has none. **A record also reads from an array of exactly
  one item for each field, by position.** That gives names to pairs
  such as `ZRANGE … WITHSCORES` (`type Scored = { member: string,
  score: float }`). **This is the one place in Skate where a
  record's field order matters**, and only for an array reply: Redis
  fixes the order of the pair's parts, and Skate has no tuples to
  name them by. A pipeline doesn't do it: `sendPipeline` matches its
  replies to a record's fields by name.

A reply that doesn't fit is a [`DecodeError`](errors.md#DecodeError) with every issue's path
into the reply (`/0/score`). Give a literal or generic type a name
before you pass it, as for any generic type (`type Done = 'OK';`,
`type Tags = Set<string>;`). `HGETALL` of a key that isn't there is
an empty map, not `null`, so a record reads as its defaults, or as
its missing fields. Attributes are read and dropped. A push that the
server sends unasked is skipped. An error inside an array (as a
script can give) fails the call, as one at the top does.

**The checker refuses these types for a reply (E0416):**

- A `Timestamp` or a `Duration`, alone or as a field. The reply
  holds only the number, and the command says its unit. Read an
  `integer` and convert it, as `Duration.fromMilliseconds` reads
  `PTTL`'s.
- `Json`, because a value stored as JSON is text. Read a `string`
  and pass it to `Json.decode`.

#### Connections {#connections}

- **Connections belong to the request**, as a database's do. The
  first command checks one out ([`Redis.connect`](#Redis.connect) does it sooner, and
  calling that again does nothing), and it's given back when the
  request is done. At most 16 wait for each set of settings. So a
  `Redis` that's configured again with the same settings (in every
  request, say) takes the connections that the last one gave back. A
  connection idle for over a minute is pinged before it's used, and
  one idle for over ten is closed. **A connection whose call failed
  is closed, never reused, and no command is sent twice**: a command
  that failed partway may have run.
- **Connecting** takes one round trip. It sends `HELLO 3` (with
  `AUTH` and the user, `default` when the URL names none, and
  `SETNAME skate`), the library's name and version
  (`CLIENT SETINFO`, whose errors are ignored), and `SELECT` when
  the database isn't 0. **Skate speaks only RESP3**, so a server
  older than Redis 6 is a [`ConnectError`](errors.md#ConnectError) that says so. So are
  `NOPROTO`, a wrong password (`WRONGPASS`), a password that the
  server needs and didn't get (`NOAUTH`), a database that the server
  doesn't have, a Cluster node, and a Sentinel. A user named without
  a password is sent with an empty one, which a `nopass` user
  accepts. A server with no password accepts any, so a successful
  connection doesn't prove that the server checks passwords.
- **`timeout`** (5 seconds by default) limits connecting and each
  call. It never runs past the request's own deadline, which stops
  the request with its own timeout. A blocking command waits no
  longer: `BLPOP jobs 0` ends at `timeout` as a failed call.
- **`maxReplyBytes`** (8MB, 8,388,608 bytes, by default) limits one
  reply, counted as it arrives. A longer one is a [`CommandError`](#CommandError),
  refused before the rest is read. A reply also counts against the
  request's memory limit as it arrives.
- **Skate logs every command** with its name, the server, and how
  long it took, never a key or a value
  (`GET redis://cache.internal 1ms`). The level is `debug` for a
  reply, and `warning` for an error reply (with its code) or a
  failed call. A pipeline is one line, with its commands' names
  joined by commas (`INCR,PTTL`), between `MULTI` and `EXEC` when
  it's atomic.

#### Under `skate test` {#testing}

Under `skate test`, a `Redis` connects, as a `Database` does,
because it's the app's own store. The profile's
`[network] destinations` still apply.

#### Other servers {#other-servers}

Skate is tested against Redis 8.10. Servers that speak Redis's
protocol, such as Valkey, are expected to work with `redis://`, but
Skate promises nothing for them.

Redis is a registered trademark of Redis Ltd. Any rights therein are
reserved to Redis Ltd. Any use by Skate is for referential purposes
only and does not indicate any sponsorship, endorsement or affiliation
between Redis and Skate.

## Types {#types}

### RedisCommand {#RedisCommand}

```sk8
type RedisCommand = opaque(RedisParts)
```

A command, from a `redis` template. In a text template it shows its
words with `?` for each value, never the values themselves: that is
what a log line or an error carries.

#### @toString(RedisCommand) {#@toString(RedisCommand)}

```sk8
constant @toString = (self: RedisCommand): string
```

The command's words, with `?` for each value: `SET page:? ? EX 300`.

### Redis {#Redis}

```sk8
type Redis = native
```

A Redis server to send commands to. [`Redis.configure`](#Redis.configure) says where it
is and does no I/O. The first command of a request connects, and the
connection is released when the request or test is done. A handle
shows where it connects (`<Redis redis://app@cache.internal/2>`),
never the password.

#### Redis.configure {#Redis.configure}

```sk8
constant Redis.configure = (url: string, password: Secret<string> | null = null, rootCertificate: string | null = null, timeout: Duration = Duration.fromSeconds(5), maxReplyBytes: integer = 8_388_608): Result<Redis, ConfigurationError>
```

A server by URL. It does no I/O, and fails with a
[`ConfigurationError`](errors.md#ConfigurationError).

The URL is `redis://[user@]host[:port][/database]`, or `rediss://`
for TLS, with port 6379 and database 0 when they aren't written. For
a socket on the same machine, it's
**`unix:///path/to/redis.sock?db=2`** (the form that most clients
read). Every other key after `?` is refused by name. `valkey://` is
refused with `redis://` as the scheme to write, and `redis+unix://`
and `redis-socket://` with `unix://`.

**The password is best given as `password`**, a `Secret<string>`
from the environment. The URL can then be a literal, which
`skate check` compares with `skate.toml`. A password inside the URL
(`redis://app:…@cache.internal`) is accepted too, but both at once
is a [`ConfigurationError`](errors.md#ConfigurationError).

**The server must be listed:** a host in `[network] destinations`
(`'redis://cache.internal'`, `'rediss://cache.example.com:6380'`),
or a socket in `[files] write` (connecting to one writes to it).
`https://*` never covers one. Plain `redis://` to a host that isn't
on this machine is allowed when it's listed, because the scheme and
the entry both say it. `redis://` and `rediss://` are two
destinations: listing one doesn't allow the other. `skate check`
finds a literal URL that isn't listed under every profile (E0716),
and offers the line to add.

**TLS is always verified**, against the operating system's trust
store, or only `rootCertificate`'s authority when you give one.
`rootCertificate` names a PEM file under `[files] read`, for a
server whose certificate a private authority signed. It's only for
`rediss://`, and the file is read when a connection opens.

A certificate that's refused is a [`ConnectError`](errors.md#ConnectError) that says why in
plain words, and what to do. These are the reasons:

- It isn't signed by an authority that this machine trusts (name
  yours with `rootCertificate`).
- It isn't signed by the one that `rootCertificate` names.
- It's for another name.
- It's out of its dates.

If a port doesn't answer the handshake within `timeout`, it's most
often one that doesn't speak TLS, and the error says to check it.
The connection offers the hybrid post-quantum key exchange
X25519MLKEM768 first. A server without it answers with X25519, in
the same round trip.

`timeout` limits connecting and each command, and `maxReplyBytes`
limits the size of one reply ([Connections](#connections)).
Configuring needs the `network` and `files` permissions, as
[`@skate.sql.Database.configure`](sql.md#Database.configure) does. [`Redis.connect`](#Redis.connect), [`Redis.call`](#Redis.call),
[`Redis.sendPipeline`](#Redis.sendPipeline), and [`Redis.lock`](#Redis.lock) need none, because they use a
handle that the program made.

#### connect {#Redis.connect}

```sk8
constant connect = (self: Redis): Result<void, ConnectError>
```

Connects now, rather than on the first command; calling it again does
nothing.

#### call {#Redis.call}

```sk8
constant call = (self: Redis, $Reply: type extends Data, command: RedisCommand): Result<$Reply, RedisError | DecodeError>
```

Sends `command` and reads the reply as a `$Reply`:

- text as `string` or `bytes`;
- a number, or text that holds one, as an integer type, `float`, or
  `decimal`;
- a boolean, or the integers 0 and 1, as `boolean`;
- a reply that may be null as `T | null`;
- an array or a set as `T[]` or `Set<T>`;
- a map as `Map<K, V>`, or as a record by its fields' names;
- an array of one item for each field, in order, as a record.

[How a reply is read](#replies) has every rule. A reply that doesn't
fit is a [`DecodeError`](errors.md#DecodeError) that says where. An error reply, or one
inside an array, is a [`CommandError`](#CommandError).

It waits no longer than `timeout`, nor past the request's own time.
If a command runs out of time, or its reply can't be read, its
connection is closed rather than reused, and the command is never
sent again.

#### sendPipeline {#Redis.sendPipeline}

```sk8
constant sendPipeline = (self: Redis, $Replies: type extends Data, commands: RedisCommand[], atomic: boolean = false): Result<$Replies, RedisError | DecodeError>
```

Sends every command in one write, and reads their replies as a
`$Replies`, **in the shape the commands went in**. An array of
commands (written in the call, or built while the program runs) is
read as an array type, `integer[]`, with each reply as its item
type.

**Commands named in a record written in the call are read as a
record type, by name.** Each reply goes to the field with its
command's name, whatever order the type declares its fields in
(`` cache.sendPipeline(Window, { count: redis`INCR rate:{visitor}`, remaining: redis`PTTL rate:{visitor}` }) ``
for `type Window = { remaining: integer, count: integer }`). The
commands are sent in the order they're written, so you have to write
the record in the call. A record that's held in a constant, or
spread in, is an error (E0762), because a stored record keeps its
fields by name and that order is gone.

These are errors when the program is checked:

- a command named for no field, or a field that no command is named
  for (E0721);
- an array of commands for a record, or named commands for an array
  (E0761, whose fix names an array's commands after the record's
  fields).

If a generic function passes on a record type with an array of
commands, the call fails with a [`DecodeError`](errors.md#DecodeError) before anything is
sent. Each reply is read as [`Redis.call`](#Redis.call) reads one.

Without `atomic`, other clients' commands may run between the
pipeline's. **`atomic = true` is isolated, not rolled back.** The
commands go between `MULTI` and `EXEC`, in the same write, so no
other client's command runs between them. But when one fails, the
others still run, and what they did stays done. It isn't a database
transaction.

**Any error reply fails the whole call** with that command's
[`CommandError`](#CommandError). Its `reason` says which command it was
(`it was the 2nd of 3 commands`) and that the others ran. Redis can
also refuse a command as an atomic pipeline is queued (an unknown
command, or the wrong number of arguments). Then `reason` says that
none of them ran. **An empty `commands` panics**, because there's
nothing to send.

`timeout`, `maxReplyBytes`, and the request's memory limit apply to
the replies together, as to one call's. A pipeline that fails
without the server's answer is a `CommandError` with no `code`. It
names all of the commands, which may have run.

#### lock {#Redis.lock}

```sk8
constant lock = (self: Redis, key: string, wait: Duration, queue: integer = 4): Result<Lock, LockBusy | RedisError>
```

Takes the lock on `key` among every process that uses this server.
It waits up to `wait` while another request holds the lock, and
never past this request's own deadline. It's the same [`Lock`](lock.md#Lock) as
[`@skate.lock.Lock.acquire`](lock.md#Lock.acquire)'s. `release` gives it back, or it's given
back when the request is done, however the request ends.

The request takes the key in its own process first, so requests
there wait in the order they came, at most `queue` of them for one
key. Then it sets a Redis key that holds 20 random bytes, only if
the key isn't set (`SET key token NX PX lease`). It asks again every
10 to 50 ms until `wait` or the request's deadline. Between
processes, there's no order.

The lease is the request's remaining time plus five seconds. When it
runs out, Redis frees the key by itself, even if the process died. A
request that runs past its deadline by more than that loses the lock
too. To give the lock back, a script deletes the key only if it still
holds this request's token. So a request whose lease ran out can't
delete the next holder's.

`Duration.fromSeconds(0)` takes the lock only if it's free, and a
key that this request already holds isn't. Waiting for a key that
this request holds panics, as it does for `Lock.acquire`.

The key is a Redis key, so start it with what it's for:
`` `lock:payment/{id}` ``. **The lock holds while that one server
stays up and keeps its clock.** After a failover to a replica that
hadn't received the key, or a restart without persistence, two
requests may each hold it. So if a change must never happen twice,
make it conditional in Redis itself too. Skate doesn't offer one
lock spread over several servers (Redlock).

## Functions and constants {#functions-and-constants}

### redis {#redis}

```sk8
constant redis
```

The `redis` template: `` redis`SET page:{path} {body} EX 300` `` is
a [`RedisCommand`](#RedisCommand), in Redis's own words. Each interpolation is one
argument ([Writing a command](#commands) has the rules).

## Errors {#errors}

### CommandError {#CommandError}

```sk8
type CommandError extends Error = {
    code: string | null = null,
    reason: string,
    command: string,
    getter message: string,
}
```

Redis answered a command with an error, or the exchange broke.
`code` is Redis's word for the kind of error (`'WRONGTYPE'`,
`'NOSCRIPT'`, or `'ERR'` when the reply has none), so that code can
tell one failure from another. It's `null` when the failure isn't
the server's answer: there was no reply within `timeout`, the
connection dropped, or a reply was too large or unreadable. Then the
command may or may not have run.

`command` is the command's text form, with `?` for each value. Redis
repeats the arguments after an unknown command, and `reason` leaves
them out, so neither holds a key or a value. The error carries no
HTTP status: `response.answer` gives a bare 500.

### RedisError {#RedisError}

```sk8
type RedisError = ConnectError | CommandError
```

What running a command can fail with. A [`ConnectError`](errors.md#ConnectError) means nothing
was sent.

Source: `packages/skate/redis.sk8`
