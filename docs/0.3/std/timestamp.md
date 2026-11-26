# @skate.timestamp

```sk8
import @skate.timestamp [Timestamp, Duration];
```

Points in time and spans of it: [`Timestamp`](#Timestamp), an instant on the UTC
timeline, and [`Duration`](#Duration), a length of time.
`import @skate.timestamp [Duration, Timestamp];`

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`@add(Duration,Duration)`](#@add(Duration,Duration)) · [`@add(Timestamp,Duration)`](#@add(Timestamp,Duration)) · [`@compare(Duration,Duration)`](#@compare(Duration,Duration)) · [`@compare(Timestamp,Timestamp)`](#@compare(Timestamp,Timestamp)) · [`@multiply(Duration,integer)`](#@multiply(Duration,integer)) · [`@negate(Duration)`](#@negate(Duration)) · [`@subtract(Duration,Duration)`](#@subtract(Duration,Duration)) · [`@subtract(Timestamp,Duration)`](#@subtract(Timestamp,Duration)) · [`@subtract(Timestamp,Timestamp)`](#@subtract(Timestamp,Timestamp)) · [`@toString(Duration)`](#@toString(Duration)) · [`@toString(Timestamp)`](#@toString(Timestamp)) · [`Duration`](#Duration) · [`Duration.fromDays`](#Duration.fromDays) · [`Duration.fromHours`](#Duration.fromHours) · [`Duration.fromMilliseconds`](#Duration.fromMilliseconds) · [`Duration.fromMinutes`](#Duration.fromMinutes) · [`Duration.fromSeconds`](#Duration.fromSeconds) · [`Duration.parse`](#Duration.parse) · [`Timestamp`](#Timestamp) · [`Timestamp.fromMicroseconds`](#Timestamp.fromMicroseconds) · [`Timestamp.fromMilliseconds`](#Timestamp.fromMilliseconds) · [`Timestamp.fromSeconds`](#Timestamp.fromSeconds) · [`Timestamp.now`](#Timestamp.now) · [`Timestamp.parse`](#Timestamp.parse) · [`toDays`](#Duration.toDays) · [`toHours`](#Duration.toHours) · [`toIso` (Duration)](#Duration.toIso) · [`toIso` (Timestamp)](#Timestamp.toIso) · [`toMicroseconds`](#Timestamp.toMicroseconds) · [`toMilliseconds` (Duration)](#Duration.toMilliseconds) · [`toMilliseconds` (Timestamp)](#Timestamp.toMilliseconds) · [`toMinutes`](#Duration.toMinutes) · [`toSeconds` (Duration)](#Duration.toSeconds) · [`toSeconds` (Timestamp)](#Timestamp.toSeconds)

Needs no [grants](../tools/grants.md).

What a `Timestamp` holds is hidden: microseconds since the Unix
epoch in an `s64`, which is Postgres's precision, so a `timestamptz`
column round trips exactly, and ±292,000 years of range. Because it
is hidden, the number is not a `Timestamp` and a `Timestamp` is not
the number: they can't be mixed up with a count of anything, and the
only ways to make one are the functions below. A `Duration` holds
microseconds too, so `later - earlier` is exact.

There are no time zones, no calendar arithmetic (adding a month,
showing a local time) and no `format(pattern)` yet: those come
together, since formatting a date without a zone is half a feature.

## Recipes {#recipes}

#### Instants and spans together {#arithmetic}

`instant + span` and `instant - span` give a `Timestamp`, and
`later - earlier` gives a `Duration`; spans add, subtract, negate
(`-span`), multiply by an `integer` and compare, and instants compare
with `<` and `>`. Overflow panics, as for any integer.

```sk8
import @skate.test [assert];

constant start = Timestamp.parse('2026-10-29T14:03:00Z') ?? panic('an instant');
constant end = start + Duration.fromMinutes(90);
assert(end - start == Duration.fromHours(1) + Duration.fromMinutes(30));
assert(start < end);
```

**On a JSON wire both are RFC 3339 and ISO 8601 text**, not the
number they hold: `Json.encode(order)` writes
`"2026-11-02T01:39:35.664102Z"` for a `Timestamp` field, and `{t}` in
a template writes `toIso()`, as `{span}` does for a `Duration`.

#### A span as text {#duration-text}

**A span as text is read in exactly two forms, and nothing else**:
by [`Duration.parse`](#Duration.parse), by a `Duration` field in JSON, and by a
`Duration` in `skate.toml` (a profile parameter, or a setting such as
a timeout).

1. **The short form:** an optional `-`, then one or more parts, each
   a whole number followed by a unit, with nothing between: `14d`,
   `36h`, `1h30m`, `250ms`, `-5m`, `0s`. The units are `d` (24
   hours), `h`, `m` (minutes), `s` and `ms`; they go from largest to
   smallest and each appears at most once. A number has no leading
   zeros (`0` alone is fine), no fraction and no sign of its own.
2. **ISO 8601, exact units only:** an optional `-`, then `P`, then
   days (`nD`) and/or `T` followed by hours, minutes and seconds
   (`nH`, `nM`, `nS`, in that order, each at most once); seconds may
   have one to six digits after a `.`: `P14D`, `PT36H`, `PT1H30M`,
   `PT0.25S`, `P1DT1H`.

**Refused:** a fraction outside ISO seconds (`1.5h`: write `1h30m`),
a leading zero (`01h`), units out of order or repeated (`1m30h`),
years, months and weeks (`P1Y`, `P1M`, `P1W`: their length isn't
fixed; write days), a `,` as the decimal point, spaces (`3 weeks`), a
`+`, a unit that isn't one (`30sec`), a number with no unit (`14`),
and a span too long for the range. The error ([`InvalidDuration`](errors.md#InvalidDuration),
which carries no HTTP status) lists both forms.

**Written out, a span is ISO 8601 with days as hours** (`PT336H` for
14 days, `PT1H30M`, `PT0.25S`, `-PT5M`, `PT0S`), so any reader gets
it back exactly; that's what [`Duration.toIso`](#Duration.toIso) and JSON give.

**A `Duration` in a database column is (later)**, and refused today
(E0416): SQL has no portable type for a span, so store a count
(`toSeconds()`) and read it back with [`Duration.fromSeconds`](#Duration.fromSeconds).

## Types {#types}

### Timestamp {#Timestamp}

```sk8
type Timestamp = opaque(s64)
```

A point on the UTC timeline. What it holds is hidden, so it can't be
mixed up with a count of anything: it's made by [`Timestamp.now`](#Timestamp.now), a
count since the Unix epoch or [`Timestamp.parse`](#Timestamp.parse).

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

The instant written in RFC 3339, the strict profile of ISO 8601:
`'2026-10-29T14:03:00Z'`, or `'2026-10-29T14:03:00+02:00'`.

**An offset is required** (`Z` or `+02:00`). Text without one doesn't
say whose clock it is, so it isn't an instant: it's an
[`InvalidTimestamp`](errors.md#InvalidTimestamp), which suggests `Z` if it was meant as UTC. The
offset is applied and the instant kept as UTC, so
`'…T16:03:00+02:00'` and `'…T14:03:00Z'` are the same value.

#### toSeconds {#Timestamp.toSeconds}

```sk8
constant toSeconds = (self: Timestamp): s64
```

The count of seconds since the epoch, rounded **toward the past**:
an instant in 1969 gives a smaller number rather than a larger one,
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

The count of microseconds since the epoch: exact, since that's what
a `Timestamp` holds.

#### toIso {#Timestamp.toIso}

```sk8
constant toIso = (self: Timestamp): string
```

RFC 3339 with `Z`, the fraction written only when it isn't zero and
without trailing zeros: `'2026-10-29T14:03:00Z'`,
`'2026-10-29T14:03:00.25Z'`. This is what a text template shows, and
what JSON holds.

#### @compare(Timestamp,Timestamp) {#@compare(Timestamp,Timestamp)}

```sk8
constant @compare = (left: Timestamp, right: Timestamp): Ordering
```

Instants are ordered, earlier first: `<` and `>` compare them. A
hook is how an opaque type gets any operator, since the `s64` inside
keeps its own `<` to itself.

#### @toString(Timestamp) {#@toString(Timestamp)}

```sk8
constant @toString = (self: Timestamp): string
```

`{t}` in a template writes [`Timestamp.toIso`](#Timestamp.toIso).

#### @add(Timestamp,Duration) {#@add(Timestamp,Duration)}

```sk8
constant @add = (left: Timestamp, right: Duration): Timestamp
```

`instant + span`: the instant `span` later (earlier, for a negative
span). Overflow panics, as for any integer.

#### @subtract(Timestamp,Duration) {#@subtract(Timestamp,Duration)}

```sk8
constant @subtract = (left: Timestamp, right: Duration): Timestamp
```

`instant - span`: the instant `span` earlier.

#### @subtract(Timestamp,Timestamp) {#@subtract(Timestamp,Timestamp)}

```sk8
constant @subtract = (left: Timestamp, right: Timestamp): Duration
```

`later - earlier`: the span between two instants, exact, and
negative when `left` is the earlier one.

### Duration {#Duration}

```sk8
type Duration = opaque(s64)
```

A span of time: microseconds, like a [`Timestamp`](#Timestamp), so `later -
earlier` is exact; signed, since a span can run backwards; about
±292,000 years. A day is exactly 24 hours: there is no calendar
here, so no months or years, whose length depends on which.

#### Duration.fromMilliseconds {#Duration.fromMilliseconds}

```sk8
constant Duration.fromMilliseconds = (milliseconds: integer): Duration
```

A span of `milliseconds`. Exact; a count too large for the range
panics, as integer overflow does.

#### Duration.fromSeconds {#Duration.fromSeconds}

```sk8
constant Duration.fromSeconds = (seconds: integer): Duration
```

A span of `seconds`, as for [`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.fromMinutes {#Duration.fromMinutes}

```sk8
constant Duration.fromMinutes = (minutes: integer): Duration
```

A span of `minutes`, as for [`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.fromHours {#Duration.fromHours}

```sk8
constant Duration.fromHours = (hours: integer): Duration
```

A span of `hours`, as for [`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.fromDays {#Duration.fromDays}

```sk8
constant Duration.fromDays = (days: integer): Duration
```

A span of `days`, each exactly 24 hours, as for
[`Duration.fromMilliseconds`](#Duration.fromMilliseconds).

#### Duration.parse {#Duration.parse}

```sk8
constant Duration.parse = (text: string): Result<Duration, InvalidDuration>
```

A span written as text, in exactly one of two forms, anything else
failing with an error that lists both:

- the short form: an optional `-`, then parts of a whole number and
  a unit, units largest first and each once, nothing between: `14d`,
  `36h`, `1h30m`, `250ms`, `-5m`, `0s`. Units: `d` (24 hours), `h`,
  `m` (minutes), `s`, `ms`. No leading zeros, fractions or spaces.
- ISO 8601 with exact units: an optional `-`, `P`, days (`nD`) and/or
  `T` with hours, minutes and seconds (`nH`, `nM`, `nS`, in order),
  seconds with up to six digits after a `.`: `P14D`, `PT36H`,
  `PT1H30M`, `PT0.25S`. Years, months and weeks are refused.

A `Duration` field read from JSON or from `skate.toml` follows the
same rules (the file's own documentation has every one).

#### toMilliseconds {#Duration.toMilliseconds}

```sk8
constant toMilliseconds = (self: Duration): integer
```

The span in whole milliseconds, rounded toward zero.

#### toSeconds {#Duration.toSeconds}

```sk8
constant toSeconds = (self: Duration): integer
```

The span in whole seconds, rounded toward zero.

#### toMinutes {#Duration.toMinutes}

```sk8
constant toMinutes = (self: Duration): integer
```

The span in whole minutes, rounded toward zero.

#### toHours {#Duration.toHours}

```sk8
constant toHours = (self: Duration): integer
```

The span in whole hours, rounded toward zero:
`Duration.fromMinutes(90).toHours()` is `1`.

#### toDays {#Duration.toDays}

```sk8
constant toDays = (self: Duration): integer
```

The span in whole days of 24 hours, rounded toward zero.

#### toIso {#Duration.toIso}

```sk8
constant toIso = (self: Duration): string
```

ISO 8601, days written as hours so any reader gets it back exactly:
`'PT336H'` for 14 days, `'PT1H30M'`, `'PT0.25S'`, `'-PT5M'`, `'PT0S'`.
What a text template shows, and what JSON holds.

#### @toString(Duration) {#@toString(Duration)}

```sk8
constant @toString = (self: Duration): string
```

`{span}` in a template writes [`Duration.toIso`](#Duration.toIso).

#### @add(Duration,Duration) {#@add(Duration,Duration)}

```sk8
constant @add = (left: Duration, right: Duration): Duration
```

`span + span`: the two spans together.

#### @subtract(Duration,Duration) {#@subtract(Duration,Duration)}

```sk8
constant @subtract = (left: Duration, right: Duration): Duration
```

`span - span`: the difference between two spans.

#### @multiply(Duration,integer) {#@multiply(Duration,integer)}

```sk8
constant @multiply = (left: Duration, right: integer): Duration
```

`span * count`: the span `count` times over.

#### @negate(Duration) {#@negate(Duration)}

```sk8
constant @negate = (value: Duration): Duration
```

`-span`: the span running the other way.

#### @compare(Duration,Duration) {#@compare(Duration,Duration)}

```sk8
constant @compare = (left: Duration, right: Duration): Ordering
```

Spans are ordered, shortest (most negative) first.

Source: `packages/skate/timestamp.sk8`
