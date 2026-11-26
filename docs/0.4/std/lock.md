# @skate.lock

```sk8
import @skate.lock [Lock, LockBusy];
```

Needs no [grants](../tools/grants.md).

A lock by key across the requests of one process: for a change that
must not run twice at once, such as a session being saved, a payment
being taken or a counter being raised. `import @skate.lock [Lock];`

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

**It holds across one process only**: two servers behind a balancer
each have their own. For a lock among them, take it on the Redis
server they share, [`@skate.redis.Redis.lock`](redis.md#Redis.lock), which gives the same
[`Lock`](#Lock).

## Types {#types}

### Lock {#Lock}

```sk8
type Lock = native
```

A lock this request holds on a key. It's given back by
[`Lock.release`](#Lock.release), or when the request, timer or test is done, however
it ends. A lock is a lease: a request held past its deadline (plus
five seconds) loses it to the next waiter.

#### Lock.acquire {#Lock.acquire}

```sk8
constant Lock.acquire = (key: string, wait: Duration, queue: integer = 4): Result<Lock, LockBusy>
```

Takes the lock on `key`, waiting until no other request holds it, up
to `wait` and never past this request's own deadline, whichever is
first. Waiters are served in the order they came, and at most `queue`
wait for one key: one more fails at once, so a busy key refuses
rather than piling up workers. Either way the result is a [`LockBusy`](#LockBusy),
with how long it waited.

With no wait, `Duration.fromSeconds(0)`, it takes the lock only if
it's free, and a key this request already holds isn't: that's a
`LockBusy`, as a key another request holds is. Waiting for a key this
request already holds panics, since it would wait for itself.

#### release {#Lock.release}

```sk8
constant release = (self: Lock): void
```

Gives the lock back. Does nothing if it was already given back.

#### held {#Lock.held}

```sk8
property held = (self: Lock): boolean
```

Whether this request still holds it: not given back, and not passed
on to a waiter after this request outlived its deadline.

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
