# @skate.ratelimit

```sk8
import @skate.ratelimit [RateLimiter, RateLimited, RateCount, RateBackend];
```

Needs no [permissions](../tools/permissions.md) of its own. If it counts
on a Redis server, that server needs them, and you give them to
[`@skate.redis.Redis.configure`](redis.md#Redis.configure).

Rate limits: how many times something can happen per key in a window
of time, such as sign-in attempts per address. After that, the next
attempt is refused with a 429, which says how long to wait. `import
@skate.ratelimit [RateLimiter, RateLimited];`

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

- **[`RateLimiter.count`](#RateLimiter.count) records an attempt**, and fails with
  [`RateLimited`](#RateLimited) when a key has had more than `limit` in its window.
  **[`RateLimiter.check`](#RateLimiter.check) doesn't record anything**, and fails exactly
  when the next `count` would. [`RateLimiter.reset`](#RateLimiter.reset) forgets a key.
- **A window starts at a key's first count** and lasts `window`. The
  first count after it ends starts the next window. The limiter keeps
  one number and one end time per key, in this process and in Redis
  alike. Across the end of one window and the start of the next, a key
  can make up to twice `limit` attempts in a short time. That doesn't
  matter for guessing passwords.
- **The error is a [`RateLimited`](#RateLimited)**, a `TemporaryError`. `answer`
  writes it as a 429 with `Retry-After`, the seconds left in the
  window. The limiter never slows a request down instead, because a
  request that waits holds a worker, which is what an attacker wants.
- **The limiter hashes keys before it keeps them**, so an entry has a
  fixed size, and no address or email is kept in memory or in Redis.
- **By default, the counts are this process's.** Its workers share
  them. They're kept across a reload and forgotten at a restart. A
  limiter keeps at most `capacity` keys. To make room for another, it
  forgets the key nearest the end of its window, and logs this once.
- **Several servers behind a balancer each count on their own**, which
  multiplies the limit by their number. To share the counts, count on
  the Redis server that they share:
  `backend = RateBackend.fromRedis(cache)`.
- **If the backend fails, the call fails**, so `try` makes it a 500. A
  limit that can't be counted therefore refuses the request. If an app
  would rather let the request through, it writes the `catch`.
- **Under `skate test`, every test's limiters start empty**, and
  `advanceTime` ends their windows. Nothing turns limits off.

**If the server is behind a proxy, list the proxy in
`trustedProxies`.** Without
[`[profiles.<name>.http] trustedProxies`](../tools/skate-toml/http.md#trustedProxies),
every request's `clientAddress` is the proxy's, so every visitor
shares one key: twenty failed sign-ins lock everyone out of the site.
The server warns once per start when it ignores a forwarding header,
and the warning gives the line to add.

**(later):** a token bucket for API quotas, a ready-made step for a
route, a database backend for several servers with no Redis, and the
counts in `skate serve status`.

## Recipes {#recipes}

#### Limiting sign-in attempts {#sign-in}

Use three counters:

- **Per address.** This one also stops password checks from taking
  every worker.
- **Per account and address.** This is the usual lockout, and someone
  at another address can't use it to lock the owner out.
- **Per account**, with a higher limit, for many addresses that try
  one account.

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

- **Count before you verify.** If you check first, then verify, and
  then count a failure, twenty requests sent at once can each find the
  count under the limit.
- **On success, reset only the pair.**
- **What this doesn't stop:** guesses spread so that each address
  tries each account once (credential stuffing from many machines)
  stay under every counter. To stop those, use a second factor, a
  check against breached passwords, or a CDN's own protection.
- **Shared addresses** (an office, a campus, or a mobile carrier's
  NAT) share the address counter. So give that counter a high limit,
  and the pair counter a low one.

#### Marking an address as bad {#marking}

A limiter with a `limit` of 1 and a long window marks a key for that
time. `count` the key when its address does something that only an
attacker does, and `check` it before anything else in `onRequest`.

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

The first `count` passes and marks the client. From then on, `check`
fails until the window ends. In this process, a mark lasts until a
restart. On Redis, it reaches every server and survives restarts. To
remove a mark, use `marked.reset(client)`. If a person decides to
refuse an address permanently, put it in
[`[http] blockedCidrs`](../tools/skate-toml/http.md#blockedCidrs).

## Types {#types}

### RateLimiter {#RateLimiter}

```sk8
type RateLimiter = { … }
```

A limit on how many times something can happen per key within a window
of time. Create it once with [`RateLimiter.create`](#RateLimiter.create), at the top level,
so that every request reaches the same counts.

#### RateLimiter.create {#RateLimiter.create}

```sk8
constant RateLimiter.create = (name: string, limit: integer, window: Duration, backend: RateBackend | null = null, capacity: integer = 100_000): RateLimiter
```

A limiter that allows `limit` counts per key in each `window`, which
starts at a key's first count. `name` keeps its keys apart from other
limiters' keys (`'sign-in/address'`), and two limiters with one name
share their counts. `backend` is where the counts are kept. By default
(`null`), they're in this process, shared by its workers, with at most
`capacity` keys. You can also give [`RateBackend.fromRedis`](#RateBackend.fromRedis), or a
[`RateBackend`](#RateBackend) of your own.

**Making a limiter does no I/O.** An empty `name`, a `limit` or
`capacity` below 1, and a `window` under a millisecond panic, because
such a limiter would limit nothing, or everything.

#### count {#RateLimiter.count}

```sk8
constant count = (self: RateLimiter, key: string): Result<void, RateLimited | Error>
```

Records an attempt for `key` (an address, an account, or both joined).
It then fails with [`RateLimited`](#RateLimited), which says how long is left, if that
makes more than `limit` in the key's window. A refused attempt is
counted too. When the backend can't be reached, `count` fails with the
backend's error.

#### check {#RateLimiter.check}

```sk8
constant check = (self: RateLimiter, key: string): Result<void, RateLimited | Error>
```

Fails with [`RateLimited`](#RateLimited) exactly when the next [`RateLimiter.count`](#RateLimiter.count) for
`key` would, and doesn't count anything. Use it for a mark that other
code counts.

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

Where a limiter's counts are kept. Write one to use a backend of your
own. `key` is the limiter's name and the hash of the key it was given
(`'sign-in/address:9f86…'`), never the key itself.

- `count: (self: Self, key: string, window: Duration) => Result<RateCount, Error>`: Adds one to `key`'s count, and starts a window of `window` if the
  key has none. It does both in one step, so that two requests at
  once can't both read the old count. It returns the new count and
  window.
- `read: (self: Self, key: string) => Result<RateCount | null, Error>`: `key`'s count and window, or `null` when it has none.
- `reset: (self: Self, key: string) => Result<void, Error>`: Forgets `key`'s count.

#### RateBackend.fromRedis {#RateBackend.fromRedis}

```sk8
constant RateBackend.fromRedis = (server: Redis): RateBackend
```

Keeps counts on a Redis server, so that every server that uses it
shares the limit, and a count survives a restart. Each key is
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

Too many attempts in this window. It's a 429, and `answer` writes
`Retry-After` from `retryAfter`, the time left in the window.

Source: `packages/skate/ratelimit.sk8`
