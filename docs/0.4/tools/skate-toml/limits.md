# [limits]

What the program may use. A request over its time or memory is stopped with an error (500), or for the body refused (413); a server whose constants would take more than `shared` doesn't start.

Each profile has its own, `[profiles.<name>.limits]`: `[profiles.production.limits]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[limits]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`time`](#time) · [`memory`](#memory) · [`shared`](#shared) · [`body`](#body)

## time {#time}

Wall-clock time for running the request.

- **Value:** Text: a length of time with its unit, more than zero, in the two forms a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'` or `'PT1H'`.
- **Default:** `'30s'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
time = '30s'
```

## memory {#memory}

Memory for the request's Skate values (not the whole process's).

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'128MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
memory = '128MB'
```

## shared {#shared}

Memory for the top-level constants, which every request shares instead of counting them under `memory`: each worker keeps its own copy, and `bytes` (such as an embedded file's) are kept once for all of them. Checked as the server starts, which refuses to if they'd take more.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
shared = '256MB'
```

## body {#body}

The largest request body accepted.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'8MB'`
- **Where:** `[profiles.<name>.limits]`. A profile you declare must set it (E0705).

```toml
[profiles.production.limits]
body = '8MB'
```
