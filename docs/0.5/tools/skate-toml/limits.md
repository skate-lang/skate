# [limits]

What the program may use. A request over its time or memory is stopped with an error (500), and one with too large a body is refused (413). A server whose constants would take more than `shared` doesn't start.

Each profile has its own, `[profiles.<name>.limits]`: `[profiles.production.limits]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[limits]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`time`](#time) · [`memory`](#memory) · [`shared`](#shared) · [`body`](#body) · [`bodies`](#bodies) · [`minimumUploadPerSecond`](#minimumUploadPerSecond)

## time {#time}

Wall-clock time for running the request: one value, or `{ default = '30s', maximum = '2m' }` to let a request raise its own up to `maximum` with `setLimits`.

One value is both the default and the maximum, so no request may raise it, and a `setLimits` that asks for more panics. With a table, each request starts with `default`. [`setLimits`](../../std/process.md#setLimits) may raise it as far as `maximum`, counted from when the request started, and may always lower it. `maximum` must be at least `default` (E0703).

The server waits `server.queue.wait` + `maximum` + 5 seconds for a request before it gives up on its worker. If you raise `maximum`, a stuck worker takes that much longer to be replaced.

- **Value:** Text: a length of time with its unit, more than zero, as for any duration ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`. Or a table of two, `{ default = '30s', maximum = '2m' }`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
time = '30s'
```

## memory {#memory}

Memory for the request's Skate values (not the whole process's): one value, or `{ default = '128MB', maximum = '512MB' }` to let a request raise its own up to `maximum` with `setLimits`.

One value is both the default and the maximum, as for [`time`](#time). A request's [`body`](#body) counts under `default`, because it's charged before any code could raise the limit. At most, every worker may hold a request at `maximum` at once. To plan the machine's memory, allow `server.workers`' most × `maximum`, beside [`shared`](#shared).

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'128MB'`. Or a table of two, `{ default = '128MB', maximum = '512MB' }`.
- **Default:** `'128MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
memory = '128MB'
```

## shared {#shared}

Memory for the top-level constants, which every request shares and which don't count under `memory`. Each worker keeps its own copy, and `bytes` (such as an embedded file's) are kept once for all of them. The server checks this as it starts, and refuses to start if the constants would take more.

As the server starts and on each reload, computing the constants may take as much memory as `shared`, or 512MB if that's more. It may take 60 seconds, whatever [`time`](#time) says. If a load goes past either limit, the server doesn't start. If a load needs more memory, raise `shared`.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
shared = '256MB'
```

## body {#body}

The largest request body accepted. A larger one is answered with 413 Content Too Large, before any of it is read when its `Content-Length` says so. A body counts under `memory` too, so this can't be more than `memory` (its `default`), or more than `bodies`.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'8MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
body = '8MB'
```

## bodies {#bodies}

Memory for the bodies of every request at once: those arriving, and those waiting or running. If a request's body doesn't fit in what's left, the server answers with 503 Service Unavailable and `Retry-After`. At least `body`.

The server sets the space aside from a body's `Content-Length` before it reads the body, or as a body without one arrives. It gives the space back when it answers the request. This limits what the server holds when many clients send bodies at once, which `body` alone doesn't: a thousand connections that each send 8MB would be 8GB.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
bodies = '256MB'
```

## minimumUploadPerSecond {#minimumUploadPerSecond}

How fast a request's body must arrive, on average, once it has been arriving for 30 seconds. The server answers a slower one with 408 Request Timeout, and closes its connection.

An upload is the request's [`body`](#body), which counts under [`bodies`](#bodies) while it arrives. For the first 30 seconds, any speed is accepted, so at the default a body of up to 240KB is never checked. After that, a body must have arrived at this many bytes for each second since it began. The slowest body accepted takes `body` divided by this, and 30 seconds more: about 17 minutes for an 8MB body at the defaults.

The limit applies only while a body is arriving. It never applies to a `GET`, or to a response, which [`server.connections.stall`](server.md#connections.stall) covers. The time a body takes to arrive doesn't count under [`time`](#time), which is for running the request.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'8KB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
minimumUploadPerSecond = '8KB'
```
