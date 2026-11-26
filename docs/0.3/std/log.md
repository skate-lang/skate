# @skate.log

```sk8
import @skate.log [Level, Log, log];
```

The log: what a program tells whoever runs it.
`import @skate.log [log, Log];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Level`](#Level) · [`Log`](#Log) · [`log`](#log)

Needs no [grants](../tools/grants.md).

`` log('debug', `read {entries.length} entries`); `` writes one
entry. Under `skate serve` it goes to the server's log on standard
error, beside the server's own lines, with the request's reference
and where it was written; the profile's `log.minimum_level` in
`skate.toml` says which levels are kept ([The log](../tools/log.md)
has the server's side). Under `skate test`, each test's entries are
kept, and a test reads them with [`@skate.test.readLog`](test.md#readLog).

## Recipes {#recipes}

#### Giving a handler the log {#in-the-context}

By convention a handler is given `log` in the app's context, as it's
given the database, so what it uses shows in its signature:

```sk8
import @skate.log [log];

type Context = { log: Log };

constant reportEntries = (context: Context, count: integer): void =>
    context.log('debug', `read {count} entries`);

constant appContext = Context({ log: log });
```

Any function of the type [`Log`](#Log) will do, so a handler can also be
given one that logs nothing: `Context({ log: (level, message) => {}
})`.

## Types {#types}

### Level {#Level}

```sk8
type Level = 'debug' | 'info' | 'warning' | 'error'
```

How much an entry matters, least first. A profile's
`log.minimum_level` drops the entries below it: development keeps
`'debug'` and up, production `'info'` and up.

### Log {#Log}

```sk8
type Log = (level: Level, message: string) => void
```

What [`log`](#log) is, for a context's field or a function's parameter. Any
function of this type will do, so a handler can also be given one
that logs nothing.

## Functions and constants {#functions-and-constants}

### log {#log}

```sk8
constant log = (level: Level, message: string): void
```

Writes one entry. It returns nothing and never fails: a log that
can't be written isn't something a request should fail on.

Source: `packages/skate/log.sk8`
