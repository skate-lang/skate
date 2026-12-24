# @skate.lock

```sk8
import @skate.lock [Lock, LockBusy];
```

Needs no [permissions](../tools/permissions.md).

A lock by key across the requests of one process. Use it for a
change that must not run twice at once, such as saving a session,
taking a payment, or raising a counter.
`import @skate.lock [Lock];`

**On this page:** [Types](#types) · [Errors](#errors)

**All names:** [`Lock`](#Lock) · [`Lock.acquire`](#Lock.acquire) · [`LockBusy`](#LockBusy) · [`held`](#Lock.held) · [`release`](#Lock.release)

```sk8
import @skate.timestamp [Duration];

constant raise = (id: string): Result<void, LockBusy> => {
    constant lock = try Lock.acquire(`orders/{id}`, Duration.fromSeconds(5));
    defer lock.release();
    // Only one request at a time gets here for this order.
    return ok();
};
```

Start a key with what it's for, since keys share one namespace:
`` `session/{key}` ``, `` `idempotency/{requestKey}` ``, `'reindex'`.

**It holds across one process only**: two servers behind a load
balancer each have their own. For a lock that both of them see, take
it on the Redis server they share: [`@skate.redis.Redis.lock`](redis.md#Redis.lock) gives
the same [`Lock`](#Lock).

## Types {#types}

### Lock {#Lock}

```sk8
type Lock = native
```

A lock that this request holds on a key. [`Lock.release`](#Lock.release) gives it
back, or it's given back when the request, timer, or test is done,
however that ends. A lock is a lease: if a request runs past its
deadline (plus five seconds), it loses the lock to the next waiter.

#### Lock.acquire {#Lock.acquire}

```sk8
constant Lock.acquire = (key: string, wait: Duration, queue: integer = 4): Result<Lock, LockBusy>
```

Takes the lock on `key`. It waits until no other request holds the
lock, up to `wait` and never past this request's own deadline.
Waiters are served in the order they came, and at most `queue` wait
for one key. One more fails at once, so a busy key refuses requests
instead of holding more workers. Either way, the result is a
[`LockBusy`](#LockBusy) that says how long it waited.

With no wait, `Duration.fromSeconds(0)`, it takes the lock only if
the lock is free. A key that this request already holds isn't free:
that's a `LockBusy`, as for a key that another request holds.
Waiting for a key that this request already holds panics, because
the request would wait for itself.

#### release {#Lock.release}

```sk8
constant release = (self: Lock): void
```

Gives the lock back. Does nothing if it was already given back.

#### held {#Lock.held}

```sk8
property held = (self: Lock): boolean
```

Whether this request still holds the lock: it hasn't given the lock
back, and it hasn't lost the lock to a waiter by running past its
deadline.

## Errors {#errors}

### LockBusy {#LockBusy}

```sk8
type LockBusy extends Error = {
    waited: Duration,
    getter message: string,
}
```

The lock wasn't free within the wait, or too many requests were
already waiting for it. `waited` is how long this one waited.

Source: `packages/skate/lock.sk8`
