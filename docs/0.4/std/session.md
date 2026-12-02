# @skate.session

```sk8
import @skate.session [
    SessionStore,
    Session,
    SessionBusy,
    SessionTooLarge,
    SessionEnded,
    SessionBackend,
    DatabaseBackend,
    RedisBackend,
];
```

Needs no [grants](../tools/grants.md) of its own: the Redis or
Postgres server it uses needs them, given to
[`@skate.redis.Redis.configure`](redis.md#Redis.configure) or [`@skate.sql.Database.configure`](sql.md#Database.configure).

Sessions: what a site remembers about a visitor between requests, a
typed value kept on the server under a random identifier the
visitor's browser holds in a cookie. `import @skate.session
[SessionStore];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`DatabaseBackend`](#DatabaseBackend) · [`RedisBackend`](#RedisBackend) · [`Session`](#Session) · [`SessionBackend`](#SessionBackend) · [`SessionBusy`](#SessionBusy) · [`SessionEnded`](#SessionEnded) · [`SessionStore`](#SessionStore) · [`SessionStore.create`](#SessionStore.create) · [`SessionTooLarge`](#SessionTooLarge) · [`guard`](#SessionStore.guard) · [`guardStream`](#SessionStore.guardStream) · [`load` (DatabaseBackend)](#DatabaseBackend.load) · [`load` (RedisBackend)](#RedisBackend.load) · [`lock` (DatabaseBackend)](#DatabaseBackend.lock) · [`lock` (RedisBackend)](#RedisBackend.lock) · [`lock` (SessionStore)](#SessionStore.lock) · [`read`](#SessionStore.read) · [`release`](#Session.release) · [`remove` (DatabaseBackend)](#DatabaseBackend.remove) · [`remove` (RedisBackend)](#RedisBackend.remove) · [`remove` (Session)](#Session.remove) · [`removeExpired` (DatabaseBackend)](#DatabaseBackend.removeExpired) · [`removeExpired` (RedisBackend)](#RedisBackend.removeExpired) · [`save` (DatabaseBackend)](#DatabaseBackend.save) · [`save` (RedisBackend)](#RedisBackend.save) · [`save` (Session)](#Session.save) · [`update`](#SessionStore.update) · [`updateExisting`](#SessionStore.updateExisting)

A session is opted into in code, and a project that never creates a
[`SessionStore`](#SessionStore) has none. This file is plain Skate, with no `native` in
it (a test checks): everything it does uses functions any program can
call (`request.cookies`, `setCookie`, `Lock`, `bytes.generateRandom`,
`hash`, `Json`, `Database`, `Redis`), so a scheme of your own, such as
signed tokens, is built from the same parts.

**(later):** encryption at rest, a cookie store, saving, locking or
removing a session from a WebSocket's or an event stream's event (a
save with no response), and a lint for a route that reads a session
and upgrades with an unguarded handler. Ending every session of one
user isn't provided: it's the app's, with a `userId` column in a store
of its own.

## Recipes {#recipes}

#### Reading and changing a session {#sessions}

```sk8
import @skate.http [Request, Response];

type Visitor = { name: string };

// Kept in `sessions.sqlite`, which `[files] write` must list.
constant sessions = try SessionStore.create(Visitor);

// A page that reads: never waits, `null` when there's no session.
constant greet = (request: Request, response: Response): Result<Response, Error> => {
    constant visitor = try sessions.read(request);
    return ok(response.setText(`Hello, {visitor?.name ?? 'stranger'}`));
};

// A handler that writes, in one call.
constant remember = (request: Request, response: Response, name: string): Result<Response, Error> =>
    sessions.update(request, response, (current) => Visitor({ name }));

// At sign-in, with `lock` and `save`, which `update` is made of.
constant signIn = (request: Request, response: Response, name: string): Result<Response, Error> => {
    constant session = try sessions.lock(request);
    return session.save(response, Visitor({ name }), renew = true);
};
```

- [`SessionStore.read`](#SessionStore.read) gives the visitor's data, or `null`. It never
  waits, so pages that only read run side by side.
- [`SessionStore.update`](#SessionStore.update) waits until no other request is changing this
  session, reads it, stores what `change` makes of it and lets the
  next one in, all in one call: the usual way to write.
- For a change around slow work, [`SessionStore.lock`](#SessionStore.lock) holds the session
  until [`Session.save`](#Session.save) or [`Session.remove`](#Session.remove); [`Session.release`](#Session.release) lets the
  next request in without a change, and to change it after that,
  `lock` it again, which reads it fresh. A request can lock, save,
  work, then lock and save again: the second `lock` sees what other
  requests saved in between.
- **`renew = true` at sign-in** moves the session to a new identifier
  and removes the old one, so an identifier planted before sign-in is
  worthless.

In tests, `SessionStore.create(Visitor, Database.configure('sqlite::memory:') ?? panic(…))`
is empty per test. There is no in-memory store, since one would lose
every session on deploy and split them across workers.

#### How a session is kept {#keeping}

- **The identifier is 32 random bytes, base64url, and the store keeps
  only its SHA-512**, so a copy of the store opens no session, and an
  identifier the store never issued reads as no session; saving then
  issues a new one rather than adopting it.
- **A session ends `lifetime` (14 days) after it began**, however
  active, and `idle` (1 day) after its last use, a read included;
  either may be `null`. Use is recorded at most every tenth of `idle`,
  so pages that only read rarely write. **A read records it under the
  session's lock, taken only if it's free**, and reads the session
  again first, so it never puts back what a request changing the
  session meanwhile replaced; when the lock is busy (another request,
  or this one, holds it) the use is skipped, and the next read records
  it.
- **The cookie is `__Host-session; Path=/; Secure; HttpOnly;
  SameSite=Lax`**: sent over HTTPS only, to this host only, hidden
  from scripts. It's set only when a session is created or renewed,
  and those responses get `cache-control: no-store`, unless they
  already say how they're cached. **`secure` follows the profile:** on
  in every profile but `development`, which runs on plain HTTP on
  localhost, where the cookie has no `Secure` and no `__Host-` prefix,
  which needs it. `secure = true` or `false` says so whatever the
  profile. `readProfileName()` in `@skate.process` names the profile
  the program runs under.
- **Data that no longer fits `$Data`** (the type changed since it was
  saved) reads as no session, with a warning naming the paths that
  didn't fit; the row is kept. Saved data over 64 KB fails with
  [`SessionTooLarge`](#SessionTooLarge).
- **Only another request holding the session is [`SessionBusy`](#SessionBusy)** (429),
  which tells the client to try again; a backend that can't be reached
  fails with its own error (a `ConnectError`, say), a 500, since
  trying again won't help.
- A form another site posts can't ride the session cookie:
  `SameSite=Lax` keeps it off, and the cross-origin check refuses the
  request anyway ([Cross-origin requests](http.md#cross-origin)).

#### Sessions on a WebSocket {#websockets}

**A session is read as in a request, from the handshake's request:**
`context.sessions.read(socket.request)`, in any of the connection's
events, gives the session as it is now, so a name changed in another
tab is the name the next message sees; nothing about the visitor is
copied into the connection's state. After the session has ended
there's nothing to read, so what a goodbye in `onClose` needs, it
keeps in the state on purpose. [`SessionStore.updateExisting`](#SessionStore.updateExisting) changes a
session from an event, where no cookie can be sent.

[`SessionStore.guard`](#SessionStore.guard) wraps a `WebSocketHandler` so each connection
lasts only as long as the session its handshake carried, and keeps
that session from going idle while it's open. It's used where the
connection is accepted:

```sk8
import @skate.http [Forbidden, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];

type Visitor = { name: string };
type Context = { sessions: SessionStore<Visitor> };

constant say = (socket: WebSocket, state: {}, text: string, context: Context): Result<{}, Error> => {
    constant visitor = try context.sessions.read(socket.request);
    try socket.sendText(`{visitor?.name ?? 'someone'}: {text}`);
    return ok(state);
};

constant chat = WebSocketHandler.create(onTextMessage = say);

constant join = (request: Request, response: Response, context: Context): Result<Response, Error> => {
    // Strangers are refused here; a handshake with no session cookie isn't watched.
    try context.sessions.read(request) ?? fail Forbidden({ reason: 'sign in first' });
    return response.upgrade(request, context.sessions.guard(chat), context);
};
```

[`SessionStore.guardStream`](#SessionStore.guardStream) does the same for an event stream's
`EventStreamHandler` ([Event streams](http.md#event-streams)). Both
are plain Skate over `ConnectionGroups`, `Timers` and a `Channel`, so
a scheme of your own can do the same.

- **Ending the session closes its connections with 3000**
  (`CloseCode.unauthorized`), reason `session ended`, and `onClose`
  runs as for any close, with `Closed({ code: 3000, reason: 'session
  ended' })`; an event already running finishes first.
  [`Session.remove`](#Session.remove) (sign-out) and [`Session.save`](#Session.save) with `renew = true`
  (sign-in) close the old session's connections in this process at
  once and announce the end on the store's `endedChannel`, which
  closes them in every process listening; the `lifetime` running out
  closes them at that moment; a session that goes from the backend
  some other way (an administrator's `DELETE`, a `$Data` that no
  longer fits) is found at the connection's next check, within the
  hour. A page treats 3000 as "don't come back". Events aren't checked
  one by one: a handler that mustn't act for a visitor who has just
  signed out reads the session.
- **An open guarded connection keeps its session from going idle**,
  whether anything is said on it or not: each connection is checked
  at the soonest of a tenth of `idle` from then, the end of
  `lifetime`, and an hour, and a check records a use as a read does
  (under the lock, only if it's free). **`lifetime` is never
  extended.** A check that can't reach the backend keeps the
  connection, tries again in 30 seconds, and logs one warning until a
  check reaches it again. A backend that can't be reached as a
  connection opens fails its `onOpen`, closing it 1011, and the client
  tries again. Closing the connection cancels its check.
- **A handshake with no session cookie isn't watched**: the connection
  is anonymous, and `read(socket.request)` is `null`. A cookie for a
  session that has already ended gets as far as `onOpen`, where the
  first check closes it with 3000 before the handler's own `onOpen`
  runs (which still runs, and whose sends then fail); an app that
  reads the session in the route, as most do to learn who is
  connecting, refuses it there.
- **Ended sessions reach other processes through `endedChannel`**
  ([`SessionStore.create`](#SessionStore.create) says which channel). The store listens in a
  process once it first watches a connection there, and a process
  that never holds one never listens. Without a channel, other
  processes' connections close at their next check, within the hour,
  and the store logs once, as it first watches a connection:
  `sessions: connections are closed when a session ends in this
  process only (give SessionStore.create an endedChannel to reach the
  others)`. An announcement that can't be sent doesn't fail the
  sign-out: this process's connections still close, and a warning says
  the others close at their next check. When announcements may have
  been lost (the channel's `onMissed`), every guarded connection in
  the process closes with 1013, reconnects, and reads its session
  afresh at the handshake. Under `skate test`, a sign-out on a store
  with a channel publishes to it, so the test calls
  `interceptChannels()` first, as for any channel.

## Types {#types}

### SessionStore {#SessionStore}

```sk8
type SessionStore<$Data> = { … }
```

Where a program's sessions are kept, each holding a `$Data`, with
their settings, fixed for the program, and what this process keeps for
the connections [`SessionStore.guard`](#SessionStore.guard) watches: made once by
[`SessionStore.create`](#SessionStore.create), at the top level, so every request, script or
test reaches the same one.

#### SessionStore.create {#SessionStore.create}

```sk8
constant SessionStore.create = ($Data: type extends Data, backend: Database | Redis | SessionBackend | null = null, lifetime: Duration = Duration.fromDays(14), idle: Duration | null = Duration.fromDays(1), cookie: string = 'session', secure: boolean | null = null, lockWait: Duration = Duration.fromSeconds(5), endedChannel: Channel | null = null): Result<SessionStore<$Data>, Error>
```

Sessions holding a `$Data` each. `backend` is where they're kept: by
default the SQLite file `sessions.sqlite` in the working directory (it
must be in `skate.toml`'s `[files] write`), or a `Database` (another
file: `try Database.configure('sqlite:visitors.sqlite')`, or
Postgres), kept as a [`DatabaseBackend`](#DatabaseBackend) keeps it, or a `Redis`, kept
as a [`RedisBackend`](#RedisBackend) keeps it, or a [`SessionBackend`](#SessionBackend) of your own.

**Making the store does no I/O**, as `Database.configure` does none:
the file is opened, and its table made, by the first request that
reads or saves a session, so loading the program (`skate serve`,
`skate test`) touches no file, and a file that can't be opened fails
that request with a `ConnectError` saying why. What can fail here is
a setting, such as a file `skate.toml` doesn't list, so it's meant
for the top level with `try`.

A session lasts `lifetime` from when it began, however busy (14 days
by default), and ends sooner after `idle` unused (a day; `null` for no
limit). The cookie is named `cookie` with the `__Host-` prefix,
`__Host-session`: sent over HTTPS only, to this host only, hidden from
scripts. `secure` is that (without it, the prefix is left off), and is
on in every profile but `development`, which runs on
`http://localhost`; `true` or `false` says so whatever the profile. A
request that wants to change a session waits up to `lockWait` for
another one to finish.

`endedChannel` is the `Channel` a session that ends is announced on,
so that the connections [`SessionStore.guard`](#SessionStore.guard) watches in other
processes close at once. **A `Redis` backend announces on that
server, on `skate:session-ended`, with nothing written**, unless
given another. Any other backend announces nowhere unless given one:
on Postgres, `endedChannel = try Channel.configure(db,
'session_ended')`; one SQLite file is served by one process, which
needs none.

#### read {#SessionStore.read}

```sk8
constant read = (self: SessionStore<$Data extends Data>, request: Request<$Params>, waitForWriter: boolean = false): Result<$Data | null, Error>
```

The visitor's data from the session the request carries, or `null`
when it carries none, or one that has ended. It reads what's stored
and doesn't wait: a write in flight may finish after this reads. With
`waitForWriter`, it waits for one (up to `lockWait`, then
[`SessionBusy`](#SessionBusy), a 429), for the page right after a change that must
show it, such as the one after "add to cart". A read records the
session's use, as [How a session is kept](#keeping) says.

On a WebSocket or an event stream, `read(socket.request)` reads the
session as it is now, in any of the connection's events.

#### lock {#SessionStore.lock}

```sk8
constant lock = (self: SessionStore<$Data extends Data>, request: Request<$Params>): Result<Session<$Data>, Error>
```

Waits until no other request is changing the session (up to
`lockWait`, 5 s by default, then [`SessionBusy`](#SessionBusy)), then reads it: a
[`Session`](#Session) whose `data` is the value or `null`. The lock is held until
[`Session.save`](#Session.save), [`Session.remove`](#Session.remove) or [`Session.release`](#Session.release), or until the
request is done.

#### update {#SessionStore.update}

```sk8
constant update = (self: SessionStore<$Data extends Data>, request: Request<$Params>, response: Response, change: (current: $Data | null) => $Data): Result<Response, Error>
```

Changes the session in one call: waits until no other request is
changing it, reads it, stores what `change` makes of its data (`null`
when there's none yet), and lets the next request in: the usual way to
write. The response comes back with the cookie when the session is
new. [`SessionStore.lock`](#SessionStore.lock), [`Session.save`](#Session.save) and [`Session.release`](#Session.release), which
it's made of, are for changes around slow work.

#### updateExisting {#SessionStore.updateExisting}

```sk8
constant updateExisting = (self: SessionStore<$Data extends Data>, request: Request<$Params>, change: (current: $Data) => $Data): Result<void, Error>
```

Changes a session that exists, where no cookie can be sent, such as a
WebSocket's event given `socket.request`: waits until no other request
is changing it (up to `lockWait`, then [`SessionBusy`](#SessionBusy)), as
[`SessionStore.update`](#SessionStore.update) does, gives `change` its data (never `null`),
stores what it returns, and lets the next one in. It works in a
request handler too.

When the request carries no session, or one that has ended, it fails
with [`SessionEnded`](#SessionEnded) and `change` isn't called: starting, renewing and
removing a session need a `Set-Cookie`, which only a request's
response carries, so signing in and out stay requests. In an event, a
`SessionBusy` passed on with `try` closes the connection with 1011, so
`.catch` it there; a session holds who the visitor is, and what
changes with every message belongs in the connection's state or the
database.

#### guard {#SessionStore.guard}

```sk8
constant guard = (self: SessionStore<$Data extends Data>, handler: WebSocketHandler<$Context, $State>): WebSocketHandler<$Context, $State>
```

`handler`, for connections that last only as long as the session
their handshake carried, given where the connection is accepted:
`response.upgrade(request, context.sessions.guard(chat), context)`.

Ending the session (`remove`, `save` with `renew`, its `lifetime`
running out, or its going from the backend some other way) closes its
connections with 3000 (`CloseCode.unauthorized`), reason `session
ended`, and `onClose` runs as for any close. That's at once in this
process and in the others `endedChannel` reaches; a session removed
behind the store's back is found within the hour. While a connection
is open its session doesn't go idle, said anything or not, but it
still ends at its `lifetime`.

A handshake with no session cookie isn't watched. One whose session
has already ended is closed as it opens, before `handler`'s `onOpen`
runs, so a send there fails: refuse it in the route, with the `read`
that says who is connecting. Each event reads the session afresh with
`read(socket.request)`, which is `null` once it has ended.
[Sessions on a WebSocket](#websockets) has the rest.

#### guardStream {#SessionStore.guardStream}

```sk8
constant guardStream = (self: SessionStore<$Data extends Data>, handler: EventStreamHandler<$Context, $State>): EventStreamHandler<$Context, $State>
```

`handler`, for event streams that last only as long as the session
their request carried, as `guard` does for a WebSocket, given where
the stream is answered: `response.setEventStream(request,
context.sessions.guardStream(feed), context)`. Ending the session ends
the stream, `onClose` running (a stream has no close code; the page's
`EventSource` reconnects, and its new request is refused or unwatched
like any other), and an open stream keeps its session from going idle
as a connection does, but not past its `lifetime`. It's a name of its
own because the two handlers are two types, and Skate has no
overloading.

### Session {#Session}

```sk8
type Session<$Data> = {
    data: $Data | null,
    getter held: boolean,
    …
}
```

A session a request has locked, from [`SessionStore.lock`](#SessionStore.lock): its data,
and what saving it needs.

**A `Session` is saved, removed or released once:** each gives the
lock back, which is otherwise given back when the request, script or
test is done. Saving or removing a session whose lock is gone panics,
since another request may have changed the session since; `lock` it
again, which waits and reads it fresh. A new session (no cookie yet)
holds a lock of its own too, so it can't be saved twice either.

- `data: $Data | null`: The visitor's data as it was when the lock was taken, or `null`
  when there's no session yet.
- `getter held: boolean`: Whether this session still keeps other requests out: `false` once
  `save`, `remove` or `release` gave the lock back.

#### save {#Session.save}

```sk8
constant save = (self: Session<$Data extends Data>, response: Response, data: $Data, renew: boolean = false): Result<Response, Error>
```

Stores `data` and gives the lock back. A new session, or one renewed
(`renew = true`, at sign-in, so an identifier from before can't follow
the visitor in), gets a new identifier: the response comes back with
its cookie, and the old session is removed and its guarded
connections closed. Data over 64 KB fails with [`SessionTooLarge`](#SessionTooLarge).

#### remove {#Session.remove}

```sk8
constant remove = (self: Session<$Data>, response: Response): Result<Response, Error>
```

Ends the session: removes it, gives the lock back, tells the browser
to forget the cookie (at sign-out), and closes its guarded
connections.

#### release {#Session.release}

```sk8
constant release = (self: Session<$Data>): void
```

Gives the lock back without saving, so other requests can change the
session while this one goes on with something slow. The data this
session read may then be out of date: to change the session later,
`lock` it again, which waits and reads it fresh. Does nothing if the
lock was already given back.

### SessionBackend {#SessionBackend}

```sk8
type SessionBackend = {
    load: (self: Self, key: string) => Result<string | null, Error>,
    save: (self: Self, key: string, text: string, expires: Timestamp) => Result<void, Error>,
    remove: (self: Self, key: string) => Result<void, Error>,
    removeExpired: (self: Self, at: Timestamp) => Result<void, Error>,
    lock: (self: Self, key: string, wait: Duration) => Result<Lock, Error>,
}
```

Where sessions are kept, for a backend of your own. `key` is the hash
of a session's identifier, never the identifier itself, so a copy of
the backend opens no session. `text` is the session as JSON; `expires`
when it stops being one. `lock` keeps two requests from changing one
session at once, among every process that shares the backend: a
`Lock`, waiting up to `wait`, and `LockBusy` when another request
still held it then (any other failure is the backend's, and a 500).
One process's lock, `` Lock.acquire(`session/{key}`, wait) ``, will do
for a backend only one process uses. Give one to [`SessionStore.create`](#SessionStore.create)
as its `backend`.

- `load: (self: Self, key: string) => Result<string | null, Error>`: The text kept under `key`, or `null` when there's none.
- `save: (self: Self, key: string, text: string, expires: Timestamp) => Result<void, Error>`: Keeps `text` under `key`, replacing what was there, until `expires`.
- `remove: (self: Self, key: string) => Result<void, Error>`: Forgets what's kept under `key`, if anything is.
- `removeExpired: (self: Self, at: Timestamp) => Result<void, Error>`: Forgets every session that expired at or before `at`.
- `lock: (self: Self, key: string, wait: Duration) => Result<Lock, Error>`: The lock on the session under `key`, waiting up to `wait` for it,
  then `LockBusy`.

### DatabaseBackend {#DatabaseBackend}

```sk8
type DatabaseBackend extends SessionBackend = {
    db: Database,
}
```

A backend in a database table, `skate_sessions`: `DatabaseBackend({ db })`,
or a `Database` given to [`SessionStore.create`](#SessionStore.create) as its `backend`. Give
it a `Database` of its own (a second `Database.configure`), so a
handler that rolls back its own transaction can't undo a session's
save, and sessions don't contend with the app's writes. Making one
does no I/O: the table is created by the first query that finds it
missing (two first requests at once both succeed), so loading a
program (`skate serve`, `skate test`) touches no file. Expired
sessions are removed whenever one is created.

**Its lock is this process's own** (`Lock.acquire`): two processes or
machines on one database (Postgres) can each change a session at
once, and the later save wins. A lock in the database itself, so that
it holds across machines, is **(later)**; until then, sessions shared
by several processes belong in Redis.

#### load {#DatabaseBackend.load}

```sk8
constant load = (self: DatabaseBackend, key: string): Result<string | null, Error>
```

The session kept under `key`, from the table.

#### save {#DatabaseBackend.save}

```sk8
constant save = (self: DatabaseBackend, key: string, text: string, expires: Timestamp): Result<void, Error>
```

Keeps the session under `key` in the table, replacing what was there.

#### remove {#DatabaseBackend.remove}

```sk8
constant remove = (self: DatabaseBackend, key: string): Result<void, Error>
```

Deletes the session under `key` from the table.

#### removeExpired {#DatabaseBackend.removeExpired}

```sk8
constant removeExpired = (self: DatabaseBackend, at: Timestamp): Result<void, Error>
```

Deletes every session that expired at or before `at` from the table.

#### lock {#DatabaseBackend.lock}

```sk8
constant lock = (self: DatabaseBackend, key: string, wait: Duration): Result<Lock, Error>
```

This process's lock on the session under `key`, `Lock.acquire`.

### RedisBackend {#RedisBackend}

```sk8
type RedisBackend extends SessionBackend = {
    redis: Redis,
}
```

A backend on a Redis server: `RedisBackend({ redis })`, or a `Redis`
given to [`SessionStore.create`](#SessionStore.create) as its `backend`. Each session is one
key, `skate:session:{key}`, which Redis itself removes when the
session expires, so `removeExpired` has nothing to do, and its lock is
the server's, so every process using the server waits for the others.

**Keep sessions on a server configured to keep what it's given**
(`maxmemory-policy noeviction`), not on one used as a cache, which
drops keys when its memory is full, and with them the visitors'
sessions. Two apps on one server share the key names: give each its
own database number in the URL (`redis://cache.internal/2`).

#### load {#RedisBackend.load}

```sk8
constant load = (self: RedisBackend, key: string): Result<string | null, Error>
```

The session kept under `key`, from `skate:session:{key}`.

#### save {#RedisBackend.save}

```sk8
constant save = (self: RedisBackend, key: string, text: string, expires: Timestamp): Result<void, Error>
```

Sets `skate:session:{key}` to the session, to expire when it does
(`SET … PXAT`), so Redis removes it by itself.

#### remove {#RedisBackend.remove}

```sk8
constant remove = (self: RedisBackend, key: string): Result<void, Error>
```

Deletes `skate:session:{key}`.

#### removeExpired {#RedisBackend.removeExpired}

```sk8
constant removeExpired = (self: RedisBackend, at: Timestamp): Result<void, Error>
```

Does nothing: Redis removes each session at its own expiry.

#### lock {#RedisBackend.lock}

```sk8
constant lock = (self: RedisBackend, key: string, wait: Duration): Result<Lock, Error>
```

The server's lock on the session, `cache.lock` on
`skate:session-lock:{key}`, so requests in every process using the
server wait for each other.

## Errors {#errors}

### SessionBusy {#SessionBusy}

```sk8
type SessionBusy extends TemporaryError = {
    retryAfter: Duration,
    getter message: string,
    getter status: integer,
}
```

Another request was still changing this session after `lockWait`: the
client is told to try again (429), after `retryAfter`, the store's
`lockWait`, which `answer` writes as `Retry-After`. Only another
request holding the session is `SessionBusy`; a backend that can't be
reached fails with its own error, a 500.

### SessionTooLarge {#SessionTooLarge}

```sk8
type SessionTooLarge extends Error = {
    size: integer,
    getter message: string,
}
```

The session's data, encoded, is over 64 KB: a session holds who the
visitor is, not what they've been looking at.

### SessionEnded {#SessionEnded}

```sk8
type SessionEnded extends Error = {
    getter message: string,
}
```

There's no session to change: the request carried none, or one that
has ended (signed out, renewed, or past its time).

Source: `packages/skate/session.sk8`
