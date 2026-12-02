# @skate.ratelimit

```sk8
import @skate.ratelimit [RateLimiter, RateLimited, RateCount, RateBackend];
```

Needs no [grants](../tools/grants.md) of its own: a Redis server it
counts on needs them, given to [`@skate.redis.Redis.configure`](redis.md#Redis.configure).

Rate limits: how many times something may happen per key in a window
of time, such as sign-in attempts per address, before the next is
refused with a 429 and how long to wait. `import @skate.ratelimit
[RateLimiter, RateLimited];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`RateBackend`](#RateBackend) · [`RateBackend.fromRedis`](#RateBackend.fromRedis) · [`RateCount`](#RateCount) · [`RateLimited`](#RateLimited) · [`RateLimiter`](#RateLimiter) · [`RateLimiter.create`](#RateLimiter.create) · [`check`](#RateLimiter.check) · [`count`](#RateLimiter.count) · [`reset`](#RateLimiter.reset)

```sk8
import @skate.http [Request, Response];
import @skate.network [Cidr, IpAddress];
import @skate.timestamp [Duration];

constant searches = RateLimiter.create('search', 30, Duration.fromMinutes(1));

// One key per client: an IPv4 address, or an IPv6 client's /64.
constant clientKey = (request: Request): string => match (request.clientAddress) {
    client: IpAddress => `{Cidr.fromAddress(client)}`,
    null => 'unix socket',
};

constant handleSearch = (
    request: Request,
    response: Response,
    context: {},
): Result<Response, Error> => {
    // A 429 with `Retry-After` when `answer`ed, after 30 in a minute.
    try searches.count(clientKey(request));
    return ok(response.setText('results'));
};
```

- **[`RateLimiter.count`](#RateLimiter.count) records an attempt** and fails with
  [`RateLimited`](#RateLimited) once a key has had more than `limit` in its window.
  **[`RateLimiter.check`](#RateLimiter.check) asks without recording**, and fails exactly
  when the next `count` would. [`RateLimiter.reset`](#RateLimiter.reset) forgets a key.
- **A window starts at a key's first count** and lasts `window`; the
  first count after it ends starts the next. It's one number and one
  end per key, the same in this process and in Redis. Across the end
  of one window and the start of the next, a key can make up to twice
  `limit` attempts in a short time, which doesn't matter for guessing
  passwords.
- **A refusal is a [`RateLimited`](#RateLimited)**, a `TemporaryError`: `answer`
  writes it as a 429 with `Retry-After`, the seconds left in the
  window. A request is never slowed down instead, since a waiting
  request holds a worker, which is what an attacker wants.
- **Keys are hashed before they're kept**, so an entry has a fixed
  size and no address or email sits in memory or in Redis.
- **By default the counts are this process's**, shared by its
  workers, kept across a reload and forgotten at a restart: at most
  `capacity` keys a limiter, the one nearest the end of its window
  forgotten to make room for another, said once in the log. **Several
  servers behind a balancer each count on their own**, multiplying the
  limit by their number: count on the Redis server they share,
  `backend = RateBackend.fromRedis(cache)`.
- **A backend that fails fails the call**, so `try` makes it a 500:
  a limit that can't be counted refuses, and an app that would rather
  let the request through writes the `catch`.
- **Under `skate test`, every test's limiters start empty**, and
  `advanceTime` ends their windows. Nothing turns limits off.

**Behind a proxy, list it in `trustedProxies`.** Without
[`[profiles.<name>.http] trustedProxies`](../tools/skate-toml/http.md#trustedProxies),
every request's `clientAddress` is the proxy's, so every visitor
shares one key: twenty failed sign-ins lock the whole site out. The
server warns once a start when it ignores a forwarding header, and
the warning gives the line to add.

**(later):** a token bucket for API quotas, a ready-made step for a
route, a database backend for several servers with no Redis, and the
counts in `skate serve status`.

## Recipes {#recipes}

#### Limiting sign-in attempts {#sign-in}

Three counters: per address, which also keeps password checks from
taking every worker; per account and address, the usual lockout,
which someone elsewhere can't use to lock the owner out; and a looser
one per account, for many addresses trying one account.

```sk8
import @skate.crypto [verifyPassword];
import @skate.network [Cidr, IpAddress];
import @skate.secret [Secret];
import @skate.timestamp [Duration];

constant byAddress = RateLimiter.create('sign-in/address', 20, Duration.fromMinutes(10));
constant byPair = RateLimiter.create('sign-in/pair', 5, Duration.fromMinutes(15));
constant byAccount = RateLimiter.create('sign-in/account', 50, Duration.fromHours(1));

constant signIn = (
    client: IpAddress,
    email: string,
    password: Secret<string>,
    stored: string,
): Result<boolean, Error> => {
    // An IPv6 client usually has a whole /64 to move around in.
    constant address = `{Cidr.fromAddress(client)}`;
    constant pair = `{email}|{address}`;
    // Counted before the password is checked, not after it fails.
    try byAddress.count(address);
    try byPair.count(pair);
    try byAccount.count(email);
    if (try verifyPassword(password, stored) == 'incorrect') {
        return ok(false);
    }
    // Only the pair: forgetting the address's count would let an
    // attacker clear it with a sign-in of their own between guesses.
    try byPair.reset(pair);
    return ok(true);
};
```

- **Count before verifying.** Checking first, then verifying, then
  counting a failure lets twenty requests sent at once each find the
  count under the limit.
- **On success, reset only the pair.**
- **What this doesn't stop:** guesses spread one per address per
  account (credential stuffing from many machines) stay under every
  counter. Second factors, a check against breached passwords, or a
  CDN's own protection are what stop those.
- **Shared addresses** (an office, a campus, a mobile carrier's NAT)
  share the address counter, so keep it loose and the pair counter
  tight.

#### Marking an address as bad {#marking}

A limiter with a `limit` of 1 and a long window marks a key for that
long: `count` it when the address does something only an attacker
does, and `check` it first thing in `onRequest`.

```sk8
import @skate.http [Request, Response];
import @skate.http.status [Status];
import @skate.network [Cidr, IpAddress];
import @skate.timestamp [Duration];

constant marked = RateLimiter.create('marked', 1, Duration.fromDays(1));

constant clientKey = (request: Request): string => match (request.clientAddress) {
    client: IpAddress => `{Cidr.fromAddress(client)}`,
    null => 'unix socket',
};

constant serve = (request: Request, response: Response): Result<Response, Error> => {
    constant client = clientKey(request);
    // Refused for a day once marked, before anything else is done.
    try marked.check(client);
    // A sign-in page this site doesn't have, which only scanners post to.
    if (request.method == 'POST' && request.url.path == '/wp-login.php') {
        try marked.count(client);
        return ok(response.setStatus(Status.notFound));
    }
    return ok(response.setText('ok'));
};

// `onRequest`.
constant handle = (request: Request, response: Response, context: {}): Response =>
    serve(request, response).catch((error) => ok(response.answer(error)));
```

The first `count` passes and marks the client; from then on `check`
fails until the window ends. In this process a mark lasts until a
restart; on Redis it reaches every server and survives restarts. To
lift one, `marked.reset(client)`. An address a person decided to
refuse for good belongs in
[`[http] blockedAddresses`](../tools/skate-toml/http.md#blockedAddresses).

## Types {#types}

### RateLimiter {#RateLimiter}

```sk8
type RateLimiter = { … }
```

How many times something may happen per key within a window of time,
made once by [`RateLimiter.create`](#RateLimiter.create), at the top level, so every
request reaches the same counts.

#### RateLimiter.create {#RateLimiter.create}

```sk8
constant RateLimiter.create = (name: string, limit: integer, window: Duration, backend: RateBackend | null = null, capacity: integer = 100_000): RateLimiter
```

A limiter allowing `limit` counts per key in each `window`, which
starts at a key's first count. `name` keeps its keys apart from other
limiters' (`'sign-in/address'`); two limiters with one name share
their counts. `backend` is where the counts are kept: by default
(`null`) in this process, shared by its workers, at most `capacity`
keys; or [`RateBackend.fromRedis`](#RateBackend.fromRedis), or a [`RateBackend`](#RateBackend) of your own.

**Making one does no I/O.** An empty `name`, a `limit` or `capacity`
below 1, and a `window` under a millisecond panic: they'd be a
limiter that limits nothing, or everything.

#### count {#RateLimiter.count}

```sk8
constant count = (self: RateLimiter, key: string): Result<void, RateLimited | Error>
```

Records an attempt for `key` (an address, an account, both joined),
then fails with [`RateLimited`](#RateLimited) if that makes more than `limit` in its
window, saying how long is left. A refused attempt is counted too.
Fails with the backend's error when it can't be reached.

#### check {#RateLimiter.check}

```sk8
constant check = (self: RateLimiter, key: string): Result<void, RateLimited | Error>
```

Fails with [`RateLimited`](#RateLimited) exactly when the next [`RateLimiter.count`](#RateLimiter.count)
for `key` would, without counting anything: for a mark that only
counts elsewhere.

#### reset {#RateLimiter.reset}

```sk8
constant reset = (self: RateLimiter, key: string): Result<void, Error>
```

Forgets `key`'s count, as if its window had ended.

### RateCount {#RateCount}

```sk8
type RateCount = {
    count: integer,
    remaining: Duration,
}
```

A key's count in its window, and how long the window has left.

### RateBackend {#RateBackend}

```sk8
type RateBackend = {
    count: (self: Self, key: string, window: Duration) => Result<RateCount, Error>,
    read: (self: Self, key: string) => Result<RateCount | null, Error>,
    reset: (self: Self, key: string) => Result<void, Error>,
}
```

Where a limiter's counts are kept, for a backend of your own. `key`
is the limiter's name and the hash of the key it was given
(`'sign-in/address:9f86…'`), never the key itself.

- `count: (self: Self, key: string, window: Duration) => Result<RateCount, Error>`: Adds one to `key`'s count, starting a window of `window` if it
  has none, in one step, so two requests at once can't both read
  the old count; the count and window afterwards.
- `read: (self: Self, key: string) => Result<RateCount | null, Error>`: `key`'s count and window, or `null` when it has none.
- `reset: (self: Self, key: string) => Result<void, Error>`: Forgets `key`'s count.

#### RateBackend.fromRedis {#RateBackend.fromRedis}

```sk8
constant RateBackend.fromRedis = (server: Redis): RateBackend
```

Counts on a Redis server, so every server using it shares the
limit, and a count survives a restart. Each key is
`skate:rate:{key}`, which Redis removes when its window ends.

## Errors {#errors}

### RateLimited {#RateLimited}

```sk8
type RateLimited extends TemporaryError = {
    retryAfter: Duration,
    getter message: string,
    getter status: integer,
}
```

Too many attempts in this window: a 429, and `answer` writes
`Retry-After` from `retryAfter`, what's left of the window.

Source: `packages/skate/ratelimit.sk8`
