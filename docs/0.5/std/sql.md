# @skate.sql

```sk8
import @skate.sql [
    Sql,
    sql,
    Database,
    QueryError,
    DatabaseError,
    RowCountError,
    Executed,
    escapeLike,
];
```

Needs a SQLite file in [`[files] write`](../tools/grants.md#files)
(or `read`, to only read it), or a Postgres server in
[`[network] destinations`](../tools/grants.md#network), for
[`Database.configure`](#Database.configure), with a Postgres socket in `write` and an
`sslrootcert` file in `read`.

SQL templates and databases: a query is a `sql` template,
`` sql`SELECT * FROM users WHERE id = {id}` ``, run on a SQLite or
PostgreSQL [`Database`](#Database) with [`Database.fetchAll`](#Database.fetchAll) and the functions
beside it. `import @skate.sql [sql, Database];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`Database`](#Database) · [`Database.configure`](#Database.configure) · [`DatabaseError`](#DatabaseError) · [`Executed`](#Executed) · [`QueryError`](#QueryError) · [`RowCountError`](#RowCountError) · [`Sql`](#Sql) · [`beginTransaction`](#Database.beginTransaction) · [`commit`](#Database.commit) · [`connect`](#Database.connect) · [`connected`](#Database.connected) · [`disconnect`](#Database.disconnect) · [`escapeLike`](#escapeLike) · [`execute`](#Database.execute) · [`fetchAll`](#Database.fetchAll) · [`fetchOne`](#Database.fetchOne) · [`fetchOneOrNull`](#Database.fetchOneOrNull) · [`preview`](#Database.preview) · [`rollback`](#Database.rollback) · [`sql`](#sql)

## Recipes {#recipes}

#### Connecting {#connecting}

[`Database.configure`](#Database.configure) does no I/O: an unknown driver is a
[`ConfigurationError`](errors.md#ConfigurationError) there, and nothing else is found out until the
first query of a request connects ([`Database.connect`](#Database.connect) does it up
front). The connection is released when the request or test is done,
or sooner by [`Database.disconnect`](#Database.disconnect), and the next query connects
again. [`Database.connected`](#Database.connected) says whether the request holds a
connection now, without any I/O. A query is never retried.

#### A SQLite file {#sqlite}

`Database.configure('sqlite:./data.db')` opens a file. A relative
path is relative to the working directory, which `skate serve`,
`skate test` and `skate run` set to the project's directory (the one
holding `skate.toml`), wherever they're started from, so a script
opens the database the server opens.

- **The file must be in `skate.toml`'s `[files]`** ([What a program
  may reach](../tools/grants.md#files)): one that isn't is a
  [`ConfigurationError`](errors.md#ConfigurationError) naming the line to add (and the profile that
  lacks it, when another profile lists it). A symbolic link leading
  out of the entry, or capitals that differ from the file's own, are
  a [`ConnectError`](errors.md#ConnectError) when it connects. A file listed only under `read`
  is opened for reading and never created, and a write is a
  [`QueryError`](#QueryError) saying so.
- SQLite creates a missing file but not its folder: a folder that
  isn't there, or a file that isn't a SQLite database, is a
  [`ConnectError`](errors.md#ConnectError) that says so and what to do.
- **A query reaches no other file**: `ATTACH` of a file,
  `VACUUM INTO` and the `PRAGMA`s that point SQLite at a folder are
  each a [`QueryError`](#QueryError). A plain `VACUUM` and attaching `':memory:'`
  work, and SQLite's temporary files are kept in memory. To use a
  second database, configure it and list it.
- `'sqlite::memory:'` is a private database that each request or
  test starts empty, and needs no entry.

#### Reading rows {#rows}

[`Database.fetchAll`](#Database.fetchAll), [`Database.fetchOne`](#Database.fetchOne) and
[`Database.fetchOneOrNull`](#Database.fetchOneOrNull) read each row as the type they're given: a
record type's fields from the columns of the same names (other
columns are ignored), or the one column for a plain type,
`` db.fetchOne(integer, sql`SELECT count(*) FROM users`) ``. A column
that doesn't fit is a [`DecodeError`](errors.md#DecodeError) naming it; nothing is
half-filled. A `decimal` is stored as text.

Generated values come back through `RETURNING`, not a last-insert
id: `` db.fetchOne(User, sql`INSERT INTO users (name) VALUES ({name}) RETURNING *`) ``
gives the whole row, defaults included.

#### Searching for text a visitor typed {#like}

In a `LIKE` pattern, `%` stands for any text and `_` for any one
character, so a visitor searching for `50%` would match `500 pages`.
[`escapeLike`](#escapeLike) writes `\` before each `%`, `_` and `\` in their text,
and `ESCAPE '\'` tells the database that `\` is the escape, so the
pattern matches the text as typed:

```sk8
type Product = { id: integer, name: string };

constant search = (db: Database, typed: string): Result<Product[], Error> => {
    constant pattern = `%{escapeLike(typed)}%`;
    return db.fetchAll(Product, sql`SELECT id, name FROM products WHERE name LIKE {pattern} ESCAPE '\'`);
};
```

The `\` in `ESCAPE '\'` is written once: a template keeps a `\`
before a `'` as it is. PostgreSQL takes `\` as the escape without
`ESCAPE`, but SQLite has none until it's named, so write it for both.
Two things the pattern can't change: a pattern that starts with `%`
can't use an index on the column, so the database reads every row
(search a few thousand rows this way, not millions); and SQLite's
`LIKE` ignores the case of ASCII letters (`a` matches `A`, `é`
doesn't match `É`) where PostgreSQL's doesn't (`ILIKE` does there).

#### Transactions {#transactions}

A query can't begin, commit or roll back a transaction itself:
`BEGIN`, `COMMIT`, `ROLLBACK` and their spellings are a [`QueryError`](#QueryError),
on every driver, because the database's functions keep track of the
one that's open. `try db.beginTransaction();` then
`defer db.rollback();` undoes every early way out, and
`try db.commit();` keeps the changes, after which the deferred
`rollback` does nothing:

```sk8
constant transfer = (db: Database, payer: integer, payee: integer, cents: integer): Result<void, DatabaseError> => {
    try db.beginTransaction();
    defer db.rollback();
    try db.execute(sql`UPDATE accounts SET cents = cents - {cents} WHERE id = {payer}`);
    try db.execute(sql`UPDATE accounts SET cents = cents + {cents} WHERE id = {payee}`);
    try db.commit();
    return ok();
};
```

One transaction is open at a time (a second `beginTransaction` is a
[`QueryError`](#QueryError)), and a connection released with one open is rolled
back.

#### PostgreSQL {#postgres}

PostgreSQL is the same [`Database`](#Database) with the same functions:
`Database.configure('postgres://ann@db.example.com/app')` (or
`postgresql://`). The URL's keys are `sslmode`, `sslrootcert`,
`connect_timeout`, `application_name`, `host` and `port`, and any
other is refused by name; a password in it is shown as `…` on an
error page and in a [`ConnectError`](errors.md#ConnectError).

- **The connection is encrypted and the server's certificate checked
  for every host but loopback and a unix socket** (the socket's
  directory as the host, `postgres://ann@%2Fvar%2Frun%2Fpostgresql/app`,
  which lets the server check who you are by your account). Going
  without is `sslmode=disable`, written out; `prefer` and `allow` are
  refused, because each falls back to plain text without saying so,
  and `require` and `verify-ca` check as fully as `verify-full`,
  since a connection that's encrypted to whoever answers isn't
  private. The connection offers the hybrid post-quantum key exchange
  X25519MLKEM768 first, and a server without it answers with X25519,
  in the same round trip. PostgreSQL doesn't accept the hybrid by
  default: on PostgreSQL 18 built with OpenSSL 3.5 or later, set
  `ssl_groups = 'X25519MLKEM768:X25519:prime256v1'` in
  `postgresql.conf` and reload.
- `sslrootcert` names the certificate file of a private authority
  the system doesn't know. A relative path is read from the working
  directory, as a SQLite file's is, never from wherever the server was
  started, and it must be in `skate.toml`'s `[files] read`. A
  certificate refused is a [`ConnectError`](errors.md#ConnectError) saying why in plain words,
  as Redis's is: it isn't signed by an authority this machine trusts
  (name yours with `sslrootcert`), or not by the one `sslrootcert`
  names, or it's for another name ("the server's certificate is for
  `localhost`, not `127.0.0.1`"), or out of its dates.
- **A host over TCP must be in `[network] destinations`**
  (`'postgres://db.internal'`, or with its port when it isn't 5432),
  and a unix socket's file (`/run/postgresql/.s.PGSQL.5432`) in
  `[files] write`: otherwise `configure` is a [`ConfigurationError`](errors.md#ConfigurationError)
  naming the line to add. Both are checked against the disk again
  when they are read or connected to, as a SQLite file is: a symbolic
  link leading out of the entry is refused, saying where it leads.
- **Connect as a role that isn't a superuser**: Postgres's own file
  operations (`COPY … TO` or `FROM` a file, `COPY … PROGRAM`,
  `lo_import`, `pg_read_file`) act on the database server's disk
  under its own permissions, which Skate can't see, and the roles
  that may use them are the server's to grant.
- Every session is pinned to UTC and standard strings, so a query
  means the same on every server.
- **A value is sent as the type the server infers for its
  interpolation, strictly**: a `string` where the column is an
  `integer` is a [`QueryError`](#QueryError) naming the cast that would make it one
  (`{…}::text`), never converted.
- Columns read as SQLite's do, plus: `numeric` into a `decimal`
  exactly, and one with more than 28 places or 29 digits refused
  rather than rounded; `timestamptz` into a `Timestamp`; `uuid` into a
  `string` (bound from one, checked); `bytea` and `bytes`; `json` and
  `jsonb` and `Json`, both ways (a `string` for a `jsonb`
  interpolation is refused: `Json.decode(Json, text)` says the text
  is JSON); and a one-dimensional array into a `T[]` field, `NULL`
  items included when `T` allows them.
- **A `timestamp` without a time zone is refused both ways**, since it
  doesn't say which instant it is: the message suggests
  `column AT TIME ZONE 'UTC'`. Binding an array waits for
  `IN {list}`, and `interval` for `Duration` in a column
  **(later)**; any other type is refused with the cast to `text` that
  reads it.
- [`QueryError.code`](#QueryError) is the server's SQLSTATE (`'23505'` for a
  duplicate key).
- **A failed query aborts a Postgres transaction**: what follows it in
  the transaction fails too, and `commit` rolls it back and fails,
  saying so; there are no hidden savepoints to make it behave like
  SQLite.
- **A server keeps one idle connection for each worker**, to each
  database: up to `workers.maximum` in `skate.toml`'s
  `[profiles.<name>.server]`, since a worker runs one request at a
  time and holds at most one connection to a database. `skate run`
  and `skate test` keep a few. A connection idle for five minutes is
  closed, and one the database closed while it sat idle is replaced
  before the request's first statement, which never sees it; one
  lost after a statement was sent is the request's [`QueryError`](#QueryError),
  never tried again, since the statement may have run. There are no
  settings.
- **A connection is reset as it goes back to the pool**, so nothing
  one request left on its session reaches the next request on that
  connection: a transaction still open is rolled back, and the user
  and role go back to the ones it connected as (undoing `SET ROLE`
  and `SET SESSION AUTHORIZATION`). Every setting is put back with
  `RESET ALL` (`SET search_path`, `SET TimeZone`), `LISTEN` is
  undone, session advisory locks are released, temporary tables are
  dropped, cursors declared `WITH HOLD` are closed, and `currval` and
  `lastval` forget the sequence values they'd return. This is
  Postgres's `DISCARD ALL`, except that the statements the
  connection has prepared stay, so the next request needn't prepare
  them again. A connection whose reset fails is closed rather than
  pooled.
- **Keep workers × servers under Postgres's `max_connections`** (100
  unless the database's own settings say otherwise), with room for
  your other clients and each server's channel listener: a server
  can't see the limit without connecting, and past it a request that
  opens a connection gets a [`ConnectError`](errors.md#ConnectError). When you need more servers than that
  allows, put PgBouncer 1.21 or later in front, in transaction mode
  with `max_prepared_statements` above 0, since Skate prepares each
  statement on the connection. Each transaction may then run on a
  different Postgres connection, which breaks what a session keeps
  between transactions: a plain `SET` (use `SET LOCAL` inside
  `beginTransaction()`, or `ALTER ROLE … SET`), session advisory
  locks (use `pg_advisory_xact_lock`), temporary tables, and
  `LISTEN`, so a [`@skate.channel.Channel`](channel.md#Channel) must reach Postgres
  itself.

#### Instants in a SQLite column {#sqlite-instants}

A `Timestamp` is bound in SQLite's own form, `'2026-01-01 12:00:00'`,
with **six fractional digits or none**, no `T` and no offset: the
form `CURRENT_TIMESTAMP` and `datetime()` write. The form is the
store's convention rather than the strictest standard because in
SQLite the stored bytes are also the sort key and the column is often
shared: with both spellings present
`'2026-01-01T12:00:00Z' > '2026-01-01 11:00:00'`, so the same instant
orders wrongly, and `'…00.5' = '…00.500000'` is false, so a trimmed
fraction breaks equality.

A column is read back from that form, from the same with `T` or `t`,
and from either with `Z`, `z` or `±HH:MM`; **a value with no offset is
read as UTC**, which is a guess the column can't settle and so is said
here rather than left silent. A date on its own, a time on its own, a
value without seconds, a comma fraction, `+0200`, an INTEGER and a
REAL are each a [`DecodeError`](errors.md#DecodeError) naming the column: SQLite reads
`'12:30:00'` as `2000-01-01 12:30:00`, and a number says nothing about
whether it counts seconds, milliseconds or days
(`datetime(column, 'unixepoch')` says which). SQLite's own date
functions see a `Timestamp` at millisecond resolution, so
`datetime(created, '+1 hour')` works and `strftime('%f', …)` rounds.

The recommended column keeps another writer's spelling out of it,
and still accepts `CURRENT_TIMESTAMP`:

```sql
created DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
  CONSTRAINT created_is_sqlite_utc CHECK (
    created GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] [0-9][0-9]:[0-9][0-9]:[0-9][0-9]*'
    AND (length(created) = 19
         OR (substr(created, 20, 1) = '.'
             AND length(created) = 26
             AND substr(created, 21) NOT GLOB '*[^0-9]*'))
    AND datetime(created) IS NOT NULL
    AND substr(created, 1, 19) = datetime(created)
  )
```

`NOT NULL` is part of it, because a `CHECK` passes on NULL, and so is
the last clause, because `datetime('2026-02-30 12:00:00')` is not
NULL: SQLite rolls an impossible date over to `2026-03-02`, so only
comparing the text with what `datetime` makes of it keeps one out.
`DATETIME` rather than `TEXT`, and no `STRICT`: tools key their date
handling on the declared type, and `DATETIME` isn't a legal type in a
`STRICT` table.

## Types {#types}

### Sql {#Sql}

```sk8
type Sql<$Placeholders> = native
```

A query, from a `sql` template: its text, and its values kept apart
from it as bound parameters.

### Database {#Database}

```sk8
type Database = native
```

A database to run queries on. [`Database.configure`](#Database.configure) says where it is
and does no I/O; the first query of a request connects, and the
connection is released when the request or test is done.

#### Database.configure {#Database.configure}

```sk8
constant Database.configure = (url: string): Result<Database, ConfigurationError>
```

A database by URL, its scheme naming the driver: `'sqlite:./data.db'`
(a relative path is relative to the project's directory, the one
holding `skate.toml`), `'sqlite::memory:'` for a private database
each request or test starts empty, or `'postgres://…'`. It does no
I/O; an unknown driver, or a file or host `skate.toml` doesn't list,
is a [`ConfigurationError`](errors.md#ConfigurationError).

#### connect {#Database.connect}

```sk8
constant connect = (self: Database): Result<void, ConnectError>
```

Connects now, rather than on the first query; calling it again does
nothing.

#### disconnect {#Database.disconnect}

```sk8
constant disconnect = (self: Database): void
```

Releases the connection now, rather than when the request or test is
done: a file database's goes back to the pool, for another request to
use while this one does something slow. The next query connects
again. An in-memory database is thrown away, and the next query
starts an empty one. Calling it when not connected does nothing.

#### connected {#Database.connected}

```sk8
property connected = (self: Database): boolean
```

Whether this request (or test) holds a connection: after a query or
[`Database.connect`](#Database.connect), until [`Database.disconnect`](#Database.disconnect) or the request is
done. It does no I/O, so it doesn't notice a database that has gone
away; `connect` or a query does.

#### preview {#Database.preview}

```sk8
constant preview = (self: Database, query: Sql): string
```

The query as *this* database's driver would run it, with the values
written into the text. For reading, never for running: a value in
SQL text is the thing `sql` templates exist to prevent, and this
gives back a `string`, which no query takes.

It needs no connection, because [`Database.configure`](#Database.configure) already decided
the driver, so the form is the one this database would really see. It
never fails: a piece that can't be SQL prints the reason it would
fail with, because the moment you most want to read a query is when
it is wrong.

**It writes parameter values out**, so a query carrying a password or
a token should not go in a log. That is why this is a call you make
rather than something that happens when a query reaches a string, and
why a query in a template interpolation shows only the SQL, never
the values.

#### beginTransaction {#Database.beginTransaction}

```sk8
constant beginTransaction = (self: Database): Result<void, DatabaseError>
```

Begins a transaction: the changes after it are kept only when it's
committed. Undo it on every early way out with a `defer` right after
([Transactions](#transactions) has the whole shape). One at a time:
beginning another while one is open is a [`QueryError`](#QueryError).

#### commit {#Database.commit}

```sk8
constant commit = (self: Database): Result<void, DatabaseError>
```

Keeps the open transaction's changes. With none open, a [`QueryError`](#QueryError).
On Postgres, a transaction in which a query failed is rolled back
instead, and `commit` fails, saying so.

#### rollback {#Database.rollback}

```sk8
constant rollback = (self: Database): void
```

Undoes the open transaction's changes. Does nothing when none is open,
so a deferred `rollback` does nothing once the transaction is
committed. It never fails; a connection released with a transaction
still open ([`Database.disconnect`](#Database.disconnect), or the request being done) is
rolled back too.

#### execute {#Database.execute}

```sk8
constant execute = (self: Database, query: Sql): Result<Executed, DatabaseError>
```

Runs a query for what it changes: `INSERT`, `UPDATE`, `CREATE TABLE`.
Any rows it returns are dropped.

#### fetchAll {#Database.fetchAll}

```sk8
constant fetchAll = (self: Database, $Row: type extends Data, query: Sql): Result<$Row[], DatabaseError | DecodeError>
```

Every row, each read as a `$Row`: a record type's fields from the
columns of the same names, or the one column for a plain type
([Reading rows](#rows)).

#### fetchOne {#Database.fetchOne}

```sk8
constant fetchOne = (self: Database, $Row: type extends Data, query: Sql): Result<$Row, DatabaseError | RowCountError | DecodeError>
```

The only row; none or more than one is a [`RowCountError`](#RowCountError). Reads back
what an `INSERT … RETURNING *` wrote, including defaults (`RETURNING`
doesn't see changes made by `AFTER` triggers).

#### fetchOneOrNull {#Database.fetchOneOrNull}

```sk8
constant fetchOneOrNull = (self: Database, $Row: type extends Data, query: Sql): Result<$Row | null, DatabaseError | RowCountError | DecodeError>
```

The only row, or `null` for none; more than one is a [`RowCountError`](#RowCountError).

### Executed {#Executed}

```sk8
type Executed = {
    affectedRows: integer,
}
```

What [`Database.execute`](#Database.execute) changed. For generated values (an id,
defaults), add `RETURNING` and run the query with
[`Database.fetchOne`](#Database.fetchOne) or [`Database.fetchAll`](#Database.fetchAll) instead:
`` db.fetchOne(User, sql`INSERT INTO users (name) VALUES ({name}) RETURNING *`) ``.

## Functions and constants {#functions-and-constants}

### sql {#sql}

```sk8
constant sql
```

The `sql` template: `` sql`SELECT * FROM users WHERE id = {id}` `` is
a [`Sql`](#Sql) with `id` as a bound parameter, never part of the SQL text.
An identifier is quoted, a sort direction is checked, and a query is
spliced in with its own values ([Templates](../language/templates.md)
has the rules).

### escapeLike {#escapeLike}

```sk8
constant escapeLike = (text: string): string
```

`text` with a `\` written before each `\`, `%` and `_`, for a `LIKE`
pattern that matches it as written: `escapeLike('50%_off')` is
`50\%\_off`. The query names `\` as the escape with `ESCAPE '\'`
([Searching for text a visitor typed](#like)).

## Errors {#errors}

### QueryError {#QueryError}

```sk8
type QueryError extends Error = {
    reason: string,
    query: string,
    code: string | null = null,
    getter message: string,
}
```

The database refused a query, or it failed while running. `code` is
Postgres's SQLSTATE (`'23505'` for a duplicate key), for telling one
failure from another; `null` from SQLite, and when the failure isn't
the server's. The server's detail line, which can hold row data, is
kept out of `reason`.

### DatabaseError {#DatabaseError}

```sk8
type DatabaseError = ConnectError | QueryError
```

What running a query can fail with.

### RowCountError {#RowCountError}

```sk8
type RowCountError extends Error = {
    expected: string,
    actual: integer,
    query: string,
    getter message: string,
}
```

[`Database.fetchOne`](#Database.fetchOne) or [`Database.fetchOneOrNull`](#Database.fetchOneOrNull) got a number of rows
it doesn't accept: `expected` is "exactly one" or "at most one".

Source: `packages/skate/sql.sk8`
