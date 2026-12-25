# [subscriptions]

The channels the program subscribes to with `@skate.channel`. The server holds one connection per Redis server for them, and always reads it. Each message waits its turn in its channel's buffer. Read once, as the server starts. At most they hold `maximum` × `buffer`, if every channel were stalled at once.

Each profile has its own, `[profiles.<name>.subscriptions]`: `[profiles.production.subscriptions]` for the built-in `production` profile ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[subscriptions]` is refused (E0704), since it would belong to no profile in particular.

**On this page:** [`maximum`](#maximum) · [`message`](#message) · [`buffer`](#buffer)

## maximum {#maximum}

How many channels may be subscribed at once in a process. One more panics in the code that subscribes. So a loop that subscribes per user and never unsubscribes gives an error, and doesn't grow without limit.

- **Value:** A whole number, at least 1: `256`.
- **Default:** `10000`
- **Where:** `[profiles.<name>.subscriptions]`. A profile you declare must set it (E0705).

```toml
[profiles.production.subscriptions]
maximum = 10000
```

## message {#message}

The largest message delivered. A larger one isn't delivered, and counts as lost: the channel's `onMissed` runs. Don't raise this for large messages. Publish an id, and let the handler read the rest.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'64KB'`
- **Where:** `[profiles.<name>.subscriptions]`. A profile you declare must set it (E0705).

```toml
[profiles.production.subscriptions]
message = '64KB'
```

## buffer {#buffer}

How much may wait for its turn on one channel while its handler runs for the messages before. Past it, the server drops what's waiting, and the channel's `onMissed` runs next. The server does this so that it never leaves its connection unread.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'1MB'`
- **Where:** `[profiles.<name>.subscriptions]`. A profile you declare must set it (E0705).

```toml
[profiles.production.subscriptions]
buffer = '1MB'
```
