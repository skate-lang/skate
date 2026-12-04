# [limits]

What the program may use. A request over its time or memory is stopped with an error (500), or for the body refused (413); a server whose constants would take more than `shared` doesn't start.

Each profile has its own, `[profiles.<name>.limits]`: `[profiles.production.limits]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[limits]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`time`](#time) · [`memory`](#memory) · [`shared`](#shared) · [`body`](#body) · [`bodies`](#bodies) · [`minimumUploadPerSecond`](#minimumUploadPerSecond)

## time {#time}

Wall-clock time for running the request: one value, or `{ default = '30s', maximum = '2m' }` to let a request raise its own up to `maximum` with `setLimits`.

One value is both the default and the maximum, so no request may raise it, and a `setLimits` asking for more panics. With a table, each request starts with `default`, and [`setLimits`](../../std/process.md#setLimits) may raise it as far as `maximum`, counted from when the request started; lowering it is always allowed. `maximum` must be at least `default` (E0703). The server waits `server.queue.wait` + `maximum` + 5 seconds for a request before it gives up on its worker, so a raised `maximum` makes a stuck worker take that much longer to be replaced.

- **Value:** Text: a length of time with its unit, more than zero, as for any duration ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`. Or a table of two, `{ default = '30s', maximum = '2m' }`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
time = '30s'
```

## memory {#memory}

Memory for the request's Skate values (not the whole process's): one value, or `{ default = '128MB', maximum = '512MB' }` to let a request raise its own up to `maximum` with `setLimits`.

One value is both the default and the maximum, as for [`time`](#time). A request's [`body`](#body) counts under `default`, since it's charged before any code could raise the limit. At most, every worker may hold a request at `maximum` at once: plan the machine's memory as `server.workers`' most × `maximum`, beside [`shared`](#shared).

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'128MB'`. Or a table of two, `{ default = '128MB', maximum = '512MB' }`.
- **Default:** `'128MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
memory = '128MB'
```

## shared {#shared}

Memory for the top-level constants, which every request shares instead of counting them under `memory`: each worker keeps its own copy, and `bytes` (such as an embedded file's) are kept once for all of them. Checked as the server starts, which refuses to if they'd take more.

Computing them, as the server starts and on each reload, may take as much as `shared`, or 512MB if that's more, and 60 seconds whatever [`time`](#time) says: a load that goes past either stops the server starting, and a load that needs more memory needs a larger `shared`.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
shared = '256MB'
```

## body {#body}

The largest request body accepted. A larger one is answered with 413 Content Too Large, before any of it is read when its `Content-Length` says so. A body is counted under `memory` too, so it can't be more than `memory` (its `default`), nor than `bodies`.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'8MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
body = '8MB'
```

## bodies {#bodies}

Memory for the bodies of every request at once, those arriving and those waiting or running. A request whose body doesn't fit in what's left is answered with 503 Service Unavailable and `Retry-After`. At least `body`.

Space is set aside from a body's `Content-Length` before it's read, or as a body without one arrives, and given back when the request is answered. It bounds what clients sending bodies at once can make the server hold, which `body` alone doesn't: a thousand connections each sending 8MB would be 8GB.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
bodies = '256MB'
```

## minimumUploadPerSecond {#minimumUploadPerSecond}

How fast a request's body must arrive, on average, once it has been arriving for 30 seconds. A slower one is answered with 408 Request Timeout and its connection closed.

An upload is the request's [`body`](#body), which counts under [`bodies`](#bodies) while it arrives. Up to 30 seconds in, any speed is accepted, so a body of up to 240KB at the default is never checked; past that, a body must have arrived at this many bytes for each second since it began. The slowest body accepted takes `body` divided by this, and 30 seconds more: about 17 minutes for an 8MB body at the defaults. It applies only while a body is arriving, so never to a `GET`, and never to a response, which [`server.connections.stall`](server.md#connections.stall) covers. The time a body takes to arrive doesn't count under [`time`](#time), which is for running the request.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'8KB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
minimumUploadPerSecond = '8KB'
```
