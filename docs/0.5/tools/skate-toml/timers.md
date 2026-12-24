# [timers]

The timers the program sets with `Timers` from `@skate.process`, which the process keeps in memory until each one runs.

Each profile has its own, `[profiles.<name>.timers]`: `[profiles.production.timers]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[timers]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`maximum`](#maximum)

## maximum {#maximum}

How many timers may wait at once, across every `Timers` value. Setting one more panics in the code that sets it. Each timer costs its key and its context, a few hundred bytes. Read as the server starts.

- **Value:** A whole number, at least 1: `256`.
- **Default:** `100000`
- **Where:** `[profiles.<name>.timers]`. A profile you declare must set it (E0705).

```toml
[profiles.production.timers]
maximum = 100000
```
