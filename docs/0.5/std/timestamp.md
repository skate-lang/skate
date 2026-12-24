# @skate.timestamp

```sk8
import @skate.timestamp [Timestamp, Duration];
```

Needs no [permissions](../tools/permissions.md).

Points in time and durations: a [`Timestamp`](#Timestamp) is an instant on the
UTC timeline, and a [`Duration`](#Duration) is a length of time.
`import @skate.timestamp [Duration, Timestamp];`

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`@add(Duration,Duration)`](#@add(Duration,Duration)) · [`@add(Timestamp,Duration)`](#@add(Timestamp,Duration)) · [`@compare(Duration,Duration)`](#@compare(Duration,Duration)) · [`@compare(Timestamp,Timestamp)`](#@compare(Timestamp,Timestamp)) · [`@multiply(Duration,integer)`](#@multiply(Duration,integer)) · [`@negate(Duration)`](#@negate(Duration)) · [`@subtract(Duration,Duration)`](#@subtract(Duration,Duration)) · [`@subtract(Timestamp,Duration)`](#@subtract(Timestamp,Duration)) · [`@subtract(Timestamp,Timestamp)`](#@subtract(Timestamp,Timestamp)) · [`@toString(Duration)`](#@toString(Duration)) · [`@toString(Timestamp)`](#@toString(Timestamp)) · [`Duration`](#Duration) · [`Duration.fromDays`](#Duration.fromDays) · [`Duration.fromHours`](#Duration.fromHours) · [`Duration.fromMilliseconds`](#Duration.fromMilliseconds) · [`Duration.fromMinutes`](#Duration.fromMinutes) · [`Duration.fromSeconds`](#Duration.fromSeconds) · [`Duration.parse`](#Duration.parse) · [`Timestamp`](#Timestamp) · [`Timestamp.fromMicroseconds`](#Timestamp.fromMicroseconds) · [`Timestamp.fromMilliseconds`](#Timestamp.fromMilliseconds) · [`Timestamp.fromSeconds`](#Timestamp.fromSeconds) · [`Timestamp.now`](#Timestamp.now) · [`Timestamp.parse`](#Timestamp.parse) · [`toDays`](#Duration.toDays) · [`toHours`](#Duration.toHours) · [`toIso` (Duration)](#Duration.toIso) · [`toIso` (Timestamp)](#Timestamp.toIso) · [`toMicroseconds`](#Timestamp.toMicroseconds) · [`toMilliseconds` (Duration)](#Duration.toMilliseconds) · [`toMilliseconds` (Timestamp)](#Timestamp.toMilliseconds) · [`toMinutes`](#Duration.toMinutes) · [`toSeconds` (Duration)](#Duration.toSeconds) · [`toSeconds` (Timestamp)](#Timestamp.toSeconds)

What a `Timestamp` holds is hidden: microseconds since the Unix
epoch, in an `s64`. That's Postgres's precision, so a `timestamptz`
column round trips exactly, and the range is ±292,000 years. Because
it's hidden, the number is not a `Timestamp` and a `Timestamp` is
not the number. You can't mix one up with a count of anything, and
only the functions below can make one. A `Duration` holds
microseconds too, so `later - earlier` is exact.

There are no time zones, no calendar arithmetic (adding a month,
showing a local time), and no `format(pattern)` yet. Those come
together, because formatting a date is incomplete without a zone.

## Recipes {#recipes}

#### Instants and durations together {#arithmetic}

`instant + duration` and `instant - duration` give a `Timestamp`, and
`later - earlier` gives a `Duration`. Spans add, subtract, negate
(`-duration`), multiply by an `integer`, and compare. Instants compare
with `<` and `>`. Overflow panics, as for any integer.

```sk8
import @skate.test [assert];

constant start = Timestamp.parse('2026-10-29T14:03:00Z') ?? panic('an instant');
constant end = start + Duration.fromMinutes(90);
assert(end - start == Duration.fromHours(1) + Duration.fromMinutes(30));
assert(start < end);
```

**In JSON, both are RFC 3339 and ISO 8601 text**, not the number
they hold: `Json.encode(order)` writes
`"2026-11-02T01:39:35.664102Z"` for a `Timestamp` field. In a
template, `{t}` writes `toIso()`, as `{duration}` does for a `Duration`.

#### A duration as text {#duration-text}

**A duration as text is read in exactly two forms, and nothing else.**
That's so for [`Duration.parse`](#Duration.parse), for a `Duration` field in JSON, and
for a `Duration` in `skate.toml` (a profile parameter, or a setting
such as a timeout).

1. **The short form:** an optional `-`, then one or more parts, with
   nothing between them: `14d`, `36h`, `1h30m`, `250ms`, `-5m`,
   `0s`. Each part is a whole number followed by a unit. The units
   are `d` (24 hours), `h`, `m` (minutes), `s`, and `ms`. They go
   from largest to smallest, and each appears at most once. A number
   has no leading zeros (`0` alone is fine), no fraction, and no
   sign of its own.
2. **ISO 8601, exact units only:** an optional `-`, then `P`, then
   days (`nD`) and/or `T` followed by hours, minutes, and seconds
   (`nH`, `nM`, `nS`, in that order, each at most once). Seconds may
   have one to six digits after a `.`: `P14D`, `PT36H`, `PT1H30M`,
   `PT0.25S`, `P1DT1H`.

**Refused:**

- a fraction outside ISO seconds (`1.5h`: write `1h30m`);
- a leading zero (`01h`);
- units out of order or repeated (`1m30h`);
- years and months (`P1Y`, `P1M`), whose length isn't fixed, and
  weeks (`P1W`): write days;
- a `,` as the decimal point, spaces (`3 weeks`), or a `+`;
- a unit that isn't one (`30sec`), or a number with no unit (`14`);
- a duration that's too long for the range.

The error ([`InvalidDuration`](errors.md#InvalidDuration), which carries no HTTP status) lists
both forms.

**Written out, a duration is ISO 8601 with days as hours** (`PT336H` for
14 days, `PT1H30M`, `PT0.25S`, `-PT5M`, `PT0S`), so any reader gets
it back exactly. [`Duration.toIso`](#Duration.toIso) and JSON give that.

**A `Duration` in a database column is (later)**, and refused today
(E0416). SQL has no portable type for a duration, so store a count
(`toSeconds()`) and read it back with [`Duration.fromSeconds`](#Duration.fromSeconds).

## Types {#types}

### Timestamp {#Timestamp}

```sk8
type Timestamp = opaque(s64)
```

A point on the UTC timeline. What it holds is hidden, so you can't
mix it up with a count of anything. To make one, use
[`Timestamp.now`](#Timestamp.now), a count since the Unix epoch, or [`Timestamp.parse`](#Timestamp.parse).

#### Timestamp.now {#Timestamp.now}

```sk8
constant Timestamp.now = (): Timestamp
```

The instant now, read from the clock on each call.

#### Timestamp.fromSeconds {#Timestamp.fromSeconds}

```sk8
constant Timestamp.fromSeconds = (seconds: s64): Timestamp
```

The instant `seconds` after the Unix epoch (1970-01-01T00:00:00Z).
Exact; a count too large for the range panics.

#### Timestamp.fromMilliseconds {#Timestamp.fromMilliseconds}

```sk8
constant Timestamp.fromMilliseconds = (milliseconds: s64): Timestamp
```

The instant `milliseconds` after the Unix epoch, as for
[`Timestamp.fromSeconds`](#Timestamp.fromSeconds).

#### Timestamp.fromMicroseconds {#Timestamp.fromMicroseconds}

```sk8
constant Timestamp.fromMicroseconds = (microseconds: s64): Timestamp
```

The instant `microseconds` after the Unix epoch, as for
[`Timestamp.fromSeconds`](#Timestamp.fromSeconds).

#### Timestamp.parse {#Timestamp.parse}

```sk8
constant Timestamp.parse = (text: string): Result<Timestamp, InvalidTimestamp>
```

Reads an instant written in RFC 3339, the strict profile of ISO
8601: `'2026-10-29T14:03:00Z'`, or `'2026-10-29T14:03:00+02:00'`.

**An offset is required** (`Z` or `+02:00`). Text without one
doesn't say whose clock it is, so it isn't an instant. It's an
[`InvalidTimestamp`](errors.md#InvalidTimestamp), which suggests `Z` if the text was meant as UTC.
The offset is applied, and the instant is kept as UTC, so
`'…T16:03:00+02:00'` and `'…T14:03:00Z'` are the same value.

#### toSeconds {#Timestamp.toSeconds}

```sk8
constant toSeconds = (self: Timestamp): s64
```

The count of seconds since the epoch, rounded **toward the past**.
An instant in 1969 gives a smaller number rather than a larger one,
so truncating never moves an instant forward.

#### toMilliseconds {#Timestamp.toMilliseconds}

```sk8
constant toMilliseconds = (self: Timestamp): s64
```

The count of milliseconds since the epoch, rounded toward the past,
as for [`Timestamp.toSeconds`](#Timestamp.toSeconds).

#### toMicroseconds {#Timestamp.toMicroseconds}

```sk8
constant toMicroseconds = (self: Timestamp): s64
```

The count of microseconds since the epoch. It's exact, because
that's what a `Timestamp` holds.

#### toIso {#Timestamp.toIso}

```sk8
constant toIso = (self: Timestamp): string
```

The instant as RFC 3339 text with `Z`. The fraction is written only
when it isn't zero, and without trailing zeros:
`'2026-10-29T14:03:00Z'`, `'2026-10-29T14:03:00.25Z'`. A text
template shows this, and JSON holds it.

#### @compare(Timestamp,Timestamp) {#@compare(Timestamp,Timestamp)}

```sk8
constant @compare = (left: Timestamp, right: Timestamp): Ordering
```

Instants are ordered, earlier first: `<` and `>` compare them. An
opaque type gets any operator from a hook such as this one, because
code outside can't use the `<` of the `s64` inside.

#### @toString(Timestamp) {#@toString(Timestamp)}

```sk8
constant @toString = (self: Timestamp): string
```

`{t}` in a template writes [`Timestamp.toIso`](#Timestamp.toIso).

#### @add(Timestamp,Duration) {#@add(Timestamp,Duration)}

```sk8
constant @add = (left: Timestamp, right: Duration): Timestamp
```

`instant + duration`: the instant `duration` later (earlier, for a negative
duration). Overflow panics, as for any integer.

#### @subtract(Timestamp,Duration) {#@subtract(Timestamp,Duration)}

```sk8
constant @subtract = (left: Timestamp, right: Duration): Timestamp
```

`instant - duration`: the instant `duration` earlier.

#### @subtract(Timestamp,Timestamp) {#@subtract(Timestamp,Timestamp)}

```sk8
constant @subtract = (left: Timestamp, right: Timestamp): Duration
```

`later - earlier`: the duration between two instants, exact, and
negative when `left` is the earlier one.

### Duration {#Duration}

```sk8
type Duration = opaque(s64)
```

A length of time. It holds microseconds, like a [`Timestamp`](#Timestamp), so
`later - earlier` is exact. It's signed, because a duration can run
backwards, and its range is about ±292,000 years. A day is exactly
24 hours. There is no calendar here, so there are no months or
years, whose length depends on which.

#### Duration.fromMilliseconds {#Duration.fromMilliseconds}

```sk8
constant Duration.fromMilliseconds = (milliseconds: integer): Duration
```

A duration of `milliseconds`. Exact; a count too large for the range
panics, as integer overflow does.

#### Duration.fromSeconds {#Duration.fromSeconds}

```sk8
constant Duration.fromSeconds = (seconds: integer): Duration
```

A duration of `seconds`, as for [`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.fromMinutes {#Duration.fromMinutes}

```sk8
constant Duration.fromMinutes = (minutes: integer): Duration
```

A duration of `minutes`, as for [`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.fromHours {#Duration.fromHours}

```sk8
constant Duration.fromHours = (hours: integer): Duration
```

A duration of `hours`, as for [`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.fromDays {#Duration.fromDays}

```sk8
constant Duration.fromDays = (days: integer): Duration
```

A duration of `days`, each exactly 24 hours, as for
[`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.parse {#Duration.parse}

```sk8
constant Duration.parse = (text: string): Result<Duration, InvalidDuration>
```

Reads a duration written as text, in exactly one of two forms. Anything
else fails with an error that lists both:

- the short form: an optional `-`, then parts of a whole number and
  a unit, with nothing between them: `14d`, `36h`, `1h30m`, `250ms`,
  `-5m`, `0s`. The units are `d` (24 hours), `h`, `m` (minutes),
  `s`, and `ms`, largest first and each once. There are no leading
  zeros, fractions, or spaces.
- ISO 8601 with exact units: an optional `-`, `P`, days (`nD`)
  and/or `T` with hours, minutes, and seconds (`nH`, `nM`, `nS`, in
  order). Seconds may have up to six digits after a `.`: `P14D`,
  `PT36H`, `PT1H30M`, `PT0.25S`. Years, months, and weeks are
  refused.

A `Duration` field read from JSON or from `skate.toml` follows the
same rules (the documentation of `@skate.timestamp` has every one).

#### toMilliseconds {#Duration.toMilliseconds}

```sk8
constant toMilliseconds = (self: Duration): integer
```

The duration in whole milliseconds, rounded toward zero.

#### toSeconds {#Duration.toSeconds}

```sk8
constant toSeconds = (self: Duration): integer
```

The duration in whole seconds, rounded toward zero.

#### toMinutes {#Duration.toMinutes}

```sk8
constant toMinutes = (self: Duration): integer
```

The duration in whole minutes, rounded toward zero.

#### toHours {#Duration.toHours}

```sk8
constant toHours = (self: Duration): integer
```

The duration in whole hours, rounded toward zero:
`Duration.fromMinutes(90).toHours()` is `1`.

#### toDays {#Duration.toDays}

```sk8
constant toDays = (self: Duration): integer
```

The duration in whole days of 24 hours, rounded toward zero.

#### toIso {#Duration.toIso}

```sk8
constant toIso = (self: Duration): string
```

The duration as ISO 8601 text, with days written as hours so that any
reader gets it back exactly: `'PT336H'` for 14 days, `'PT1H30M'`,
`'PT0.25S'`, `'-PT5M'`, `'PT0S'`. A text template shows this, and
JSON holds it.

#### @toString(Duration) {#@toString(Duration)}

```sk8
constant @toString = (self: Duration): string
```

`{duration}` in a template writes [`Duration.toIso`](#Duration.toIso).

#### @add(Duration,Duration) {#@add(Duration,Duration)}

```sk8
constant @add = (left: Duration, right: Duration): Duration
```

`duration + duration`: the two durations together.

#### @subtract(Duration,Duration) {#@subtract(Duration,Duration)}

```sk8
constant @subtract = (left: Duration, right: Duration): Duration
```

`duration - duration`: the difference between two durations.

#### @multiply(Duration,integer) {#@multiply(Duration,integer)}

```sk8
constant @multiply = (left: Duration, right: integer): Duration
```

`duration * count`: the duration `count` times over.

#### @negate(Duration) {#@negate(Duration)}

```sk8
constant @negate = (value: Duration): Duration
```

`-duration`: the duration running the other way.

#### @compare(Duration,Duration) {#@compare(Duration,Duration)}

```sk8
constant @compare = (left: Duration, right: Duration): Ordering
```

Spans are ordered, shortest (most negative) first.

Source: `packages/skate/timestamp.sk8`
