# @skate.log

```sk8
import @skate.log [Level, Log, log];
```

Needs no [permissions](../tools/permissions.md).

The log: messages from a program to the people who run it.
`import @skate.log [log, Log];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Level`](#Level) · [`Log`](#Log) · [`log`](#log)

`` log('debug', `read {entries.length} entries`); `` writes one
entry. Under `skate serve`, the entry goes to the server's log on
standard error, beside the server's own lines. It carries the
request's reference, and the place in the code that wrote it. The
profile's `log.minimum_level` in `skate.toml` says which levels are
kept ([The log](../tools/log.md) describes the server's side). Under
`skate test`, each test's entries are kept, and a test reads them
with [`@skate.test.readLog`](test.md#readLog).

## Recipes {#recipes}

#### Giving a handler the log {#in-the-context}

By convention, a handler gets `log` from the app's context, as it
gets the database. Its signature then shows what it uses:

```sk8
import @skate.log [log];

type Context = { log: Log };

constant reportEntries = (context: Context, count: integer): void =>
    context.log('debug', `read {count} entries`);

constant appContext = Context({ log: log });
```

Any function of the type [`Log`](#Log) works, so you can also give a handler
one that logs nothing: `Context({ log: (level, message) => {} })`.

## Types {#types}

### Level {#Level}

```sk8
type Level = 'debug' | 'info' | 'warning' | 'error'
```

How much an entry matters, from least to most. A profile's
`log.minimum_level` drops the entries below that level: development
keeps `'debug'` and up, and production keeps `'info'` and up.

### Log {#Log}

```sk8
type Log = (level: Level, message: string) => void
```

The type of [`log`](#log), for a context's field or a function's parameter.
Any function of this type works, so you can also give a handler one
that logs nothing.

## Functions and constants {#functions-and-constants}

### log {#log}

```sk8
constant log = (level: Level, message: string): void
```

Writes one entry. It returns nothing and never fails: a request
shouldn't fail because the log can't be written.

Source: `packages/skate/log.sk8`
