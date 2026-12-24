# @skate.session

```sk8
import @skate.session [
    SessionStore,
    Session,
    SessionBusy,
    SessionTooLarge,
    SessionEnded,
    SessionBackend,
];
```

Needs no [permissions](../tools/permissions.md) of its own. The Redis or
Postgres server that it uses needs them, and you give them to
[`@skate.redis.Redis.configure`](redis.md#Redis.configure) or [`@skate.sql.Database.configure`](sql.md#Database.configure).

Sessions: what a site remembers about a visitor between requests. A
session is a typed value kept on the server, under a random identifier
that the visitor's browser holds in a cookie.
`import @skate.session [SessionStore];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`Session`](#Session) · [`SessionBackend`](#SessionBackend) · [`SessionBackend.fromDatabase`](#SessionBackend.fromDatabase) · [`SessionBackend.fromRedis`](#SessionBackend.fromRedis) · [`SessionBusy`](#SessionBusy) · [`SessionEnded`](#SessionEnded) · [`SessionStore`](#SessionStore) · [`SessionStore.create`](#SessionStore.create) · [`SessionTooLarge`](#SessionTooLarge) · [`guard`](#SessionStore.guard) · [`guardStream`](#SessionStore.guardStream) · [`lock`](#SessionStore.lock) · [`read`](#SessionStore.read) · [`release`](#Session.release) · [`remove`](#Session.remove) · [`save`](#Session.save) · [`update`](#SessionStore.update) · [`updateExisting`](#SessionStore.updateExisting)

A program gets sessions only when its code creates a [`SessionStore`](#SessionStore).
This file is plain Skate, with no `native` in it (a test checks).
Everything it does uses functions that any program can call
(`request.cookies`, `setCookie`, `Lock`, `bytes.generateRandom`,
`hash`, `Json`, `Database`, and `Redis`). You can therefore build a
scheme of your own, such as signed tokens, from the same parts.

**(later):** encryption at rest, a cookie store, saving, locking, or
removing a session from a WebSocket's or an event stream's event (a
save with no response), and a lint for a route that reads a session
and upgrades with an unguarded handler. This file has no function that
ends every session of one user. An app can do that itself, with a
`userId` column in a store of its own.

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
- [`SessionStore.update`](#SessionStore.update) is the usual way to write. In one call, it
  waits until no other request is changing this session, reads the
  session, stores what `change` returns, and lets the next request in.
- For a change around slow work, use [`SessionStore.lock`](#SessionStore.lock), which holds
  the session until [`Session.save`](#Session.save) or [`Session.remove`](#Session.remove).
  [`Session.release`](#Session.release) lets the next request in without a change. To
  change the session after that, `lock` it again, which reads it
  again. A request can lock, save, work, then lock and save again: the
  second `lock` sees what other requests saved in between.
- **`renew = true` at sign-in** moves the session to a new identifier
  and removes the old one. An identifier that an attacker planted
  before sign-in is then worthless.

In tests, `SessionStore.create(Visitor,
SessionBackend.fromDatabase(Database.configure('sqlite::memory:') ??
panic(…)))` is empty for each test. There is no in-memory store,
because it would lose every session on deploy and split the sessions
across workers.

#### How a session is kept {#keeping}

- **The identifier is 32 random bytes, in base64url, and the store
  keeps only its SHA-512.** A copy of the store therefore opens no
  session. An identifier that the store never issued reads as no
  session, and saving then issues a new identifier and doesn't adopt
  the old one.
- **A session ends `lifetime` (14 days) after it began**, however
  active it is, and `idle` (1 day) after its last use. A read counts
  as a use. Either setting can be `null`. The store records a use at
  most every tenth of `idle`, so pages that only read rarely write.
- **A read records the use under the session's lock, and only if the
  lock is free.** It reads the session again first, so it never puts
  back data that another request replaced in the meantime. When the
  lock is busy (another request, or this one, holds it), the read
  skips the use, and the next read records it.
- **The cookie is `__Host-session; Path=/; Secure; HttpOnly;
  SameSite=Lax`.** The browser sends it over HTTPS only, and to this
  host only, and hides it from scripts. The store sets it only when a
  session is created or renewed. Those responses get
  `cache-control: no-store`, unless they already say how they're
  cached.
- **`secure` follows the profile.** It's on in every profile but
  `development`, which runs on plain HTTP on localhost. There the
  cookie has no `Secure`, and no `__Host-` prefix, because the prefix
  needs `Secure`. To choose it for every profile, set `secure = true`
  or `false`. `readProfileName()` in `@skate.process` names the
  profile that the program runs under.
- **Data that no longer fits `$Data`** (the type changed since the
  data was saved) reads as no session. A warning names the paths that
  didn't fit, and the row is kept. Saved data over 64 KB fails with
  [`SessionTooLarge`](#SessionTooLarge).
- **Only another request that holds the session gives [`SessionBusy`](#SessionBusy)**
  (429), which tells the client to try again. A backend that can't be
  reached fails with its own error (such as a `ConnectError`), a 500,
  because trying again won't help.
- A form that another site posts can't use the session cookie.
  `SameSite=Lax` stops the browser from sending the cookie, and the
  cross-origin check refuses the request too
  ([Cross-origin requests](http.md#cross-origin)).

#### Sessions on a WebSocket {#websockets}

**Read a session from the handshake's request, as you do in a
request.** In any of the connection's events,
`context.sessions.read(socket.request)` gives the session as it is
now. So if the visitor changes their name in another tab, the next
message sees the new name, and nothing about the visitor is copied
into the connection's state. After the session has ended, there's
nothing to read. If `onClose` needs something for a last message, keep
it in the state. [`SessionStore.updateExisting`](#SessionStore.updateExisting) changes a session from
an event, where no cookie can be sent.

[`SessionStore.guard`](#SessionStore.guard) wraps a `WebSocketHandler`, so that each
connection lasts only as long as the session its handshake carried. It
also keeps that session from going idle while the connection is open.
Use it where you accept the connection:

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
    // Strangers are refused here; a handshake with no session cookie isn't guarded.
    try context.sessions.read(request) ?? fail Forbidden({ reason: 'sign in first' });
    return response.upgrade(request, context.sessions.guard(chat), context);
};
```

[`SessionStore.guardStream`](#SessionStore.guardStream) does the same for an event stream's
`EventStreamHandler` ([Event streams](http.md#event-streams)). Both
are written in plain Skate, with `ConnectionGroups`, `Timers`, and a
`Channel`, so a scheme of your own can do the same.

- **When the session ends, its connections close with 3000**
  (`CloseCode.unauthorized`) and the reason `session ended`. `onClose`
  runs as for any close, with `Closed({ code: 3000, reason: 'session
  ended' })`. An event that is already running finishes first. A page
  treats 3000 as "don't come back".
- **How soon a connection closes depends on how its session ended.**
  [`Session.remove`](#Session.remove) (sign-out) and [`Session.save`](#Session.save) with `renew = true`
  (sign-in) close the old session's connections in this process at
  once. They also announce the end on the store's `endedChannel`,
  which closes the connections in every process that is listening.
  When the `lifetime` runs out, the connections close at that moment.
  If a session goes from the backend in some other way (an
  administrator's `DELETE`, or a `$Data` that no longer fits), the
  connection's next check finds that, within the hour.
- **Events aren't checked one by one.** If a handler mustn't act for a
  visitor who has just signed out, it must read the session.
- **An open guarded connection keeps its session from going idle**,
  whether or not it carries any messages. Each connection is checked
  at the soonest of these: a tenth of `idle` from then, the end of
  `lifetime`, and an hour. A check records a use as a read does (under
  the lock, and only if it's free). **`lifetime` is never extended.**
- **If a check can't reach the backend, the connection stays open.**
  The check tries again in 30 seconds, and the store logs one warning
  until a check reaches the backend again. If the backend can't be
  reached when a connection opens, `onOpen` fails, the connection
  closes with 1011, and the client tries again. Closing the connection
  cancels its check.
- **A handshake with no session cookie isn't guarded**: the connection
  is anonymous, and `read(socket.request)` is `null`.
- **A cookie for a session that has already ended gets as far as
  `onOpen`.** There, the first check closes the connection with 3000
  before the handler's own `onOpen` runs. That `onOpen` still runs,
  and its sends then fail. An app that reads the session in the route,
  as most do to learn who is connecting, refuses the connection there.
- **Ended sessions reach other processes through `endedChannel`**
  ([`SessionStore.create`](#SessionStore.create) says which channel). The store starts to
  listen in a process when it first guards a connection there, and a
  process that never holds a connection never listens.
- **Without a channel, connections in other processes close at their
  next check**, within the hour. The store logs this once, when it
  first guards a connection: `sessions: connections are closed when a
  session ends in this process only (give SessionStore.create an
  endedChannel to reach the others)`.
- **An announcement that can't be sent doesn't fail the sign-out.**
  This process's connections still close, and a warning says that the
  others close at their next check. When announcements may have been
  lost (the channel's `onMissed`), every guarded connection in the
  process closes with 1013, reconnects, and reads its session again at
  the handshake.
- **Under `skate test`**, a sign-out on a store with a channel
  publishes to the channel, so the test calls `interceptChannels()`
  first, as for any channel.

## Types {#types}

### SessionStore {#SessionStore}

```sk8
type SessionStore<$Data> = { … }
```

Where a program's sessions are kept, each holding a `$Data`. A store
also has the sessions' settings, which are fixed for the program, and
what this process keeps for the connections that [`SessionStore.guard`](#SessionStore.guard)
guards. Create it once with [`SessionStore.create`](#SessionStore.create), at the top level,
so that every request, script, or test reaches the same store.

#### SessionStore.create {#SessionStore.create}

```sk8
constant SessionStore.create = ($Data: type extends Data, backend: SessionBackend | null = null, lifetime: Duration = Duration.fromDays(14), idle: Duration | null = Duration.fromDays(1), cookie: string = 'session', secure: boolean | null = null, lockWait: Duration = Duration.fromSeconds(5), endedChannel: Channel | null = null): Result<SessionStore<$Data>, Error>
```

A store of sessions, each holding a `$Data`. `backend` is where the
sessions are kept:

- By default (`null`), the SQLite file `sessions.sqlite` in the
  working directory. The file must be in `skate.toml`'s
  `[files] write`.
- A database, `SessionBackend.fromDatabase(db)`: another file, `try
  Database.configure('sqlite:visitors.sqlite')`, or Postgres.
- A Redis server, `SessionBackend.fromRedis(cache)`.
- A [`SessionBackend`](#SessionBackend) of your own.

**Making the store does no I/O**, as `Database.configure` does none.
The first request that reads or saves a session opens the file and
makes its table. So loading the program (`skate serve`, `skate test`)
touches no file, and a file that can't be opened fails that request,
with a `ConnectError` that says why. Only a setting can fail here,
such as a file that `skate.toml` doesn't list, so create the store at
the top level with `try`.

A session lasts `lifetime` from when it began, however busy it is (14
days by default). It ends sooner after `idle` without use (a day by
default, or `null` for no limit). The cookie is named `cookie` with
the `__Host-` prefix, `__Host-session`. The browser sends it over
HTTPS only, and to this host only, and hides it from scripts.

That's the cookie with `secure` on. With `secure` off, it has no
prefix. `secure` is on in every profile but `development`, which runs
on `http://localhost`. To choose it for every profile, use `true` or
`false`. If a request wants to change a session that another request
is changing, it waits up to `lockWait` for the other to finish.

`endedChannel` is the `Channel` on which the store announces a session
that ends, so that the connections that [`SessionStore.guard`](#SessionStore.guard) guards
in other processes close at once. Without a channel, the store
announces nothing. On Redis, write `endedChannel = try
Channel.configure(cache, 'skate:session-ended')`. On Postgres, write
`try Channel.configure(db, 'session_ended')`. One process serves one
SQLite file, so SQLite needs no channel.

#### read {#SessionStore.read}

```sk8
constant read = (self: SessionStore<$Data extends Data>, request: Request<$Params>, waitForWriter: boolean = false): Result<$Data | null, Error>
```

The visitor's data from the session that the request carries, or
`null` when it carries no session, or one that has ended. `read` gives
what's stored and doesn't wait, so a write that is in progress can
finish after the read. With `waitForWriter`, it waits for such a write
(up to `lockWait`, then [`SessionBusy`](#SessionBusy), a 429). Use that for the page
right after a change that the page must show, such as the one after
"add to cart". A read records the session's use, as
[How a session is kept](#keeping) says.

On a WebSocket or an event stream, `read(socket.request)` reads the
session as it is now, in any of the connection's events.

#### lock {#SessionStore.lock}

```sk8
constant lock = (self: SessionStore<$Data extends Data>, request: Request<$Params>): Result<Session<$Data>, Error>
```

Waits until no other request is changing the session, then reads it.
It waits up to `lockWait` (5 s by default), then fails with
[`SessionBusy`](#SessionBusy). The result is a [`Session`](#Session) whose `data` is the value or
`null`. The request holds the lock until [`Session.save`](#Session.save),
[`Session.remove`](#Session.remove), or [`Session.release`](#Session.release), or until the request is done.

#### update {#SessionStore.update}

```sk8
constant update = (self: SessionStore<$Data extends Data>, request: Request<$Params>, response: Response, change: (current: $Data | null) => $Data): Result<Response, Error>
```

Changes the session in one call, which is the usual way to write. It
waits until no other request is changing the session, reads it, stores
what `change` returns for its data (`null` when there's none yet), and
lets the next request in. The response comes back with the cookie when
the session is new. `update` is made of [`SessionStore.lock`](#SessionStore.lock),
[`Session.save`](#Session.save), and [`Session.release`](#Session.release). Use those for changes around
slow work.

#### updateExisting {#SessionStore.updateExisting}

```sk8
constant updateExisting = (self: SessionStore<$Data extends Data>, request: Request<$Params>, change: (current: $Data) => $Data): Result<void, Error>
```

Changes a session that exists, where no cookie can be sent, such as in
a WebSocket's event, given `socket.request`. As [`SessionStore.update`](#SessionStore.update)
does, it waits until no other request is changing the session (up to
`lockWait`, then [`SessionBusy`](#SessionBusy)). It gives `change` the session's data
(never `null`), stores what `change` returns, and lets the next
request in. It works in a request handler too.

When the request carries no session, or one that has ended, it fails
with [`SessionEnded`](#SessionEnded) and doesn't call `change`. Starting, renewing, and
removing a session need a `Set-Cookie`, which only a request's
response carries, so signing in and out must stay requests. In an
event, a `SessionBusy` that you pass on with `try` closes the
connection with 1011, so `.catch` it there. A session is for who the
visitor is. Keep what changes with every message in the connection's
state or the database.

#### guard {#SessionStore.guard}

```sk8
constant guard = (self: SessionStore<$Data extends Data>, handler: WebSocketHandler<$Context, $State>): WebSocketHandler<$Context, $State>
```

`handler`, changed so that its connections last only as long as the
session their handshake carried. Use it where you accept the
connection: `response.upgrade(request, context.sessions.guard(chat),
context)`.

When the session ends, its connections close with 3000
(`CloseCode.unauthorized`) and the reason `session ended`, and
`onClose` runs as for any close. A session ends with `remove`, with
`save` and `renew`, when its `lifetime` runs out, or when it goes from
the backend in some other way. The connections close at once in this
process, and in the others that `endedChannel` reaches. If something
other than the store removes a session, the store finds that within
the hour. While a connection is open, its session doesn't go idle,
whether or not it carries any messages, but the session still ends at
its `lifetime`.

A handshake with no session cookie isn't guarded. If the handshake's
session has already ended, the connection is closed as it opens,
before `handler`'s `onOpen` runs, so a send there fails. Refuse such a
handshake in the route, with the `read` that says who is connecting.
Each event reads the session again with `read(socket.request)`, which
is `null` after the session has ended.
[Sessions on a WebSocket](#websockets) has the other rules.

#### guardStream {#SessionStore.guardStream}

```sk8
constant guardStream = (self: SessionStore<$Data extends Data>, handler: EventStreamHandler<$Context, $State>): EventStreamHandler<$Context, $State>
```

`handler`, changed so that its event streams last only as long as the
session their request carried, as `guard` does for a WebSocket. Use it
where you answer with the stream: `response.setEventStream(request,
context.sessions.guardStream(feed), context)`. When the session ends,
the stream ends and `onClose` runs. A stream has no close code: the
page's `EventSource` reconnects, and its new request is refused or
unwatched like any other. An open stream keeps its session from going
idle as a connection does, but not past its `lifetime`. `guardStream`
has a name of its own because the two handlers are two types, and
Skate has no overloading.

### Session {#Session}

```sk8
type Session<$Data> = {
    data: $Data | null,
    getter held: boolean,
    …
}
```

A session that a request has locked, from [`SessionStore.lock`](#SessionStore.lock): its
data, and what is needed to save it.

**A `Session` is saved, removed, or released once.** Each of these
gives the lock back. Otherwise the lock goes back when the request,
script, or test is done. Saving or removing a session whose lock is
gone panics, because another request may have changed the session
since. Call `lock` again, which waits and reads the session again. A
new session (no cookie yet) holds a lock of its own too, so it can't
be saved twice either.

- `data: $Data | null`: The visitor's data as it was when the lock was taken, or `null`
  when there's no session yet.
- `getter held: boolean`: Whether this session still keeps other requests out. It's `false`
  after `save`, `remove`, or `release` gave the lock back.

#### save {#Session.save}

```sk8
constant save = (self: Session<$Data extends Data>, response: Response, data: $Data, renew: boolean = false): Result<Response, Error>
```

Stores `data` and gives the lock back. A new session gets a new
identifier, and the response comes back with its cookie. A renewed one
(`renew = true`) does too, and the old session is removed and its
guarded connections are closed. Renew at sign-in, so that an
identifier from before sign-in isn't valid after it. Data over 64 KB
fails with [`SessionTooLarge`](#SessionTooLarge).

#### remove {#Session.remove}

```sk8
constant remove = (self: Session<$Data>, response: Response): Result<Response, Error>
```

Ends the session (at sign-out): removes it, gives the lock back, tells
the browser to forget the cookie, and closes the session's guarded
connections.

#### release {#Session.release}

```sk8
constant release = (self: Session<$Data>): void
```

Gives the lock back without saving, so that other requests can change
the session while this one does slow work. The data that this session
read can then be out of date. To change the session later, `lock` it
again, which waits and reads it again. `release` does nothing if the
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

Where sessions are kept. Write one to use a backend of your own, and
give it to [`SessionStore.create`](#SessionStore.create) as its `backend`.
[`SessionBackend.fromDatabase`](#SessionBackend.fromDatabase) and [`SessionBackend.fromRedis`](#SessionBackend.fromRedis) make the
two that this file has.

- `key` is the hash of a session's identifier, never the identifier
  itself, so a copy of the backend opens no session.
- `text` is the session as JSON, and `expires` is when the session
  ends.
- `lock` stops two requests from changing one session at once, among
  all the processes that share the backend. It gives a `Lock`, and
  waits up to `wait` for it. If another request still holds the lock
  then, it fails with `LockBusy`. Any other failure is the backend's,
  and a 500. If only one process uses the backend, that process's own
  lock is enough: `` Lock.acquire(`session/{key}`, wait) ``.

- `load: (self: Self, key: string) => Result<string | null, Error>`: The text kept under `key`, or `null` when there's none.
- `save: (self: Self, key: string, text: string, expires: Timestamp) => Result<void, Error>`: Keeps `text` under `key`, replacing what was there, until `expires`.
- `remove: (self: Self, key: string) => Result<void, Error>`: Removes what's kept under `key`, if there is anything.
- `removeExpired: (self: Self, at: Timestamp) => Result<void, Error>`: Removes every session that expired at or before `at`.
- `lock: (self: Self, key: string, wait: Duration) => Result<Lock, Error>`: The lock on the session under `key`. It waits up to `wait` for the
  lock, then fails with `LockBusy`.

#### SessionBackend.fromDatabase {#SessionBackend.fromDatabase}

```sk8
constant SessionBackend.fromDatabase = (db: Database): SessionBackend
```

Sessions in `db`, in a table, `skate_sessions`. Give it a `Database`
of its own (a second `Database.configure`). A handler that rolls back
its own transaction then can't undo a session's save, and sessions
don't contend with the app's writes. Making the backend does no I/O,
so loading a program (`skate serve`, `skate test`) touches no file.
The first query that finds the table missing creates it (if two first
requests run at once, both succeed). Expired sessions are removed
whenever a session is created.

**Its lock is this process's own** (`Lock.acquire`). Two processes or
machines on one database (Postgres) can each change a session at once,
and the later save wins. A lock in the database itself, which would
hold across machines, is **(later)**. Until then, if several processes
share sessions, keep the sessions in Redis.

#### SessionBackend.fromRedis {#SessionBackend.fromRedis}

```sk8
constant SessionBackend.fromRedis = (server: Redis): SessionBackend
```

Sessions on the Redis server `server`. Each session is one key,
`skate:session:{key}`, which Redis itself removes when the session
expires. The session's lock is the server's, so every process that
uses the server waits for the others. The store announces ended
sessions only on an `endedChannel` given to [`SessionStore.create`](#SessionStore.create).

**Keep sessions on a server that is configured to keep all its data**
(`maxmemory-policy noeviction`). Don't use a server that is a cache:
it drops keys when its memory is full, and the visitors' sessions with
them. Two apps on one server share the key names, so give each app its
own database number in the URL (`redis://cache.internal/2`).

## Errors {#errors}

### SessionBusy {#SessionBusy}

```sk8
type SessionBusy extends TemporaryError = {
    retryAfter: Duration,
    getter message: string,
    getter status: integer,
}
```

Another request was still changing this session after `lockWait`. It's
a 429, which tells the client to try again after `retryAfter`. That's
the store's `lockWait`, and `answer` writes it as `Retry-After`. Only
another request that holds the session gives `SessionBusy`. A backend
that can't be reached fails with its own error, a 500.

### SessionTooLarge {#SessionTooLarge}

```sk8
type SessionTooLarge extends Error = {
    size: integer,
    getter message: string,
}
```

The session's data, encoded, is over 64 KB. A session is for who the
visitor is, not for what they've been looking at.

### SessionEnded {#SessionEnded}

```sk8
type SessionEnded extends Error = {
    getter message: string,
}
```

There's no session to change: the request carried none, or one that
has ended (it was signed out, renewed, or past its time).

Source: `packages/skate/session.sk8`
