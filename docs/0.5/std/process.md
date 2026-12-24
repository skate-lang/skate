# @skate.process

```sk8
import @skate.process [Environment, ProfileParameters, readProfileName, setLimits, Timers, Shared];
```

Needs no [grants](../tools/grants.md).

The process: the environment variables that the operating system
gave it, the parameters of the profile it runs under, and what it
keeps between requests (timers and shared values).
`import @skate.process [Environment, ProfileParameters, setLimits, Shared, Timers];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Environment`](#Environment) · [`Environment.decode`](#Environment.decode) · [`Environment.read`](#Environment.read) · [`ProfileParameters`](#ProfileParameters) · [`ProfileParameters.decode`](#ProfileParameters.decode) · [`ProfileParameters.read`](#ProfileParameters.read) · [`Shared`](#Shared) · [`Shared.create`](#Shared.create) · [`Timers`](#Timers) · [`Timers.create`](#Timers.create) · [`cancel`](#Timers.cancel) · [`get`](#Shared.get) · [`readProfileName`](#readProfileName) · [`set` (Shared)](#Shared.set) · [`set` (Timers)](#Timers.set) · [`setLimits`](#setLimits)

## Recipes {#recipes}

#### Timers and shared values {#timers-and-shared-values}

A request shares nothing with the next, and Skate code never waits:
there's no `sleep`, and nothing in a request, timer, or test is
called back later. **When something should happen later, the program
asks the runtime.** The runtime waits on its own threads, and then
starts a short, ordinary run of its own. That run calls a function
with the context it was given, under the same limits as a request.
[`Timers`](#Timers) and [`Shared`](#Shared) are the two ways to keep something after a
request. Both are memory of this one process: nothing is durable,
and each process has its own.

**A timer and a `Shared` value belong to the version of the program
that made them.** After a reload, both versions' timers run until
the old version is released (when its last request has ended). So
for those seconds, a timer whose function has an effect outside the
process may run twice, once for each version. Then the old version's
timers are dropped. The new version starts its `Shared` values from
`initial`.

**What a version always wants, its `onStart` sets.** What `onStart`
registers takes effect when it returns `ok`, and a failed `onStart`
leaves nothing behind. At shutdown, nothing more runs. When a
version is released, and at shutdown, the log names what it dropped,
after the release line:

```text
version 1 has finished its last request: its top-level constants and connections are released
version 1: 2 timers that hadn't fired were dropped (reminder:17, reminder:18)
```

The log lists keys soonest first, ten at most, and then how many
more there are. A version that dropped nothing logs no second line.
The same line counts and names a version's channel subscriptions,
after the keys and a semicolon
([Versions of the program](channel.md#versions)).

**Testing them:** `advanceTime(by)` from [`@skate.test`](test.md) moves the
test's clock forward. It runs every timer that comes due on the way,
in order, each as a run of its own at its own time. So a timer that
sets itself again every 10 seconds runs three times in
`advanceTime(Duration.fromSeconds(30))`. `Timestamp.now()` follows
the test's clock once it has moved. A test that never calls
`advanceTime` sees the real time, and nothing it sets runs. Each
test starts with no timers. To fill its own `Shared` values and set
its timers, a test calls `app.onStart(context)` with a context of
its own, as the server does before the first request.

## Types {#types}

### Environment {#Environment}

```sk8
type Environment = Map<string, string>
```

The environment variables, as names to values:
`import @skate.process [Environment];`.
It's a plain `Map`, so every map operation reads it:
`environment['MODE'] ?? 'prod'`, `has`, `lookup` for a named
`MissingKey`, and
`for (constant { key, value } in environment)`.
A test builds one with `Map({ … })`.

There is **no way to change the environment**, because `setenv`
races with reads on other threads. A program that
[`@skate.command`](command.md) runs takes its environment as an argument
instead.

#### Environment.read {#Environment.read}

```sk8
constant Environment.read = (): Environment
```

Every variable that the process was started with. Read them into a
top-level constant (`constant environment = Environment.read();`),
which is computed once for each load, as every top-level constant is.
**The entries are sorted by name**, because a map's order is a
guarantee, and Skate can't promise the order of `envp`. **The first
of a repeated name wins**, as `getenv` does. A name or value that
isn't UTF-8 is left out, because it can't be a `string`.

#### Environment.decode {#Environment.decode}

```sk8
constant Environment.decode = ($Settings: type extends Data, variables: Environment, maxIssues: integer | null = 100, rules: Validator<$Settings> | null = null): Result<$Settings, DecodeError>
```

The variables read into a record type that says what a deployment
must set. They come from any `Map<string, string>`: the process's,
or one that a test or a `.env` reader built.

Values arrive as text, so each is read into its field's type, as a
form's values are:

- `PORT: integer` is read from `'8080'`.
- `MODE: 'dev' | 'prod' = 'prod'` is validated against the type, and
  is `'prod'` when unset.
- `DEBUG: boolean | null = null` is optional, and is `null` when
  unset.

If a field has no default, its variable must be set, even when the
field can be `null`. The default in the type is the fallback, so
code reads `settings.MODE`, never `settings.MODE ?? 'prod'` (which
is E0317, because it can't be `null`). `FOO=` is *set and empty*,
which POSIX distinguishes from unset, so it satisfies a `string`
field.

A variable holds one piece of text, so **an array or nested record
field can't be filled**. Passing such a type is refused when the
program is checked (E0429). Declare `TAGS: string` and write
`settings.TAGS.split(',')`, so that the separator is in your code.
Read the variables at the top level with `try`. A missing or
malformed variable then stops the program from loading, and the
error says which one.

**A failure never shows the value.**
`` `PORT` should be `integer`, but it's not one `` names the variable
and the type it should have, because a `DATABASE_URL` or an
`API_TOKEN` in a startup log is a leaked credential, and the decoder
can't know which variable holds a secret. Where the type lists its
values, the message lists them:
`` `MODE` should be `'dev' | 'prod'`, but it's not one ``.

### ProfileParameters {#ProfileParameters}

```sk8
type ProfileParameters = Json
```

The profile's parameters, the part of a deployment's settings that
is reviewed: the `[profiles.<name>.parameters]` table in
`skate.toml` of the profile that the program runs under
(`payments = 'live'`, `signups = false`). Each profile lists its
own, with no shared block.

**The two sources are never merged.** The environment holds secrets,
and what differs between machines. A profile's parameters hold how
the app behaves there, in a file that's reviewed and committed. If
you wouldn't want to see a value in `git log`, put it in the
environment. Code reads a parameter named for what it controls
(`parameters.payments == 'live'`), not which profile it's under.

TOML's values have types and can nest, so they arrive as `Json`.
They take TOML's own types: text, numbers, booleans, literal unions,
arrays, and tables as records or `Map<string, …>`. A missing key
takes its field's default. A test decodes one that it wrote, `try
Json.decode(Json, '{ "payments": "live" }')`. TOML's dates and times
are refused for now (E0706): write an instant as RFC 3339 text with
`Z`, and read it into a `Timestamp`. `skate check` refuses a URL
with a password in it (E0707).

#### ProfileParameters.read {#ProfileParameters.read}

```sk8
constant ProfileParameters.read = (): ProfileParameters
```

The parameters of the profile the program runs under.

#### ProfileParameters.decode {#ProfileParameters.decode}

```sk8
constant ProfileParameters.decode = ($Parameters: type extends Data, parameters: ProfileParameters, maxIssues: integer | null = 100, rules: Validator<$Parameters> | null = null): Result<$Parameters, DecodeError>
```

The parameters read into a record type. Each field comes from the
key of the same name:
`constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.read());`.
A key that a profile may leave out has a default in the type
(`banner: string | null = null`).

**`skate check` checks every profile's table against the type**
named here. It reports:

- a key that the type needs and a profile leaves out (E0708, with a
  table to paste when the profile has none);
- a value of the wrong type (E0709);
- a key that nothing reads (E0711).

So a profile that forgot `payments_url` fails on your machine, not
at deploy time. The check can't see a type that reaches `decode`
through a program's own generic function, but the decoder still
refuses as the program loads. **Errors about a parameter show its
value**, because the file is committed:
`` `payments` should be `'sandbox' | 'live'`, but it's the string "test" ``.

### Timers {#Timers}

```sk8
type Timers = native
```

Timers of this process, by key: how code runs later. There's no
`sleep`, because a request that waited would hold a worker. Instead,
a timer starts a run of its own when its time comes. A `Timers`
value is a namespace, made at the top level, so two libraries can't
use the same key by accident, and a test's timers are its own:
`constant reminders = Timers.create();`.

A key is the timer's name, because a later request can't hold a
handle to the timer. To move a timer, set it again. To stop one,
[`Timers.cancel`](#Timers.cancel) it. A timer belongs to the version of the program
that set it, and lives until that version is released after a
reload. Nothing is kept across a restart. What a program always
wants, its `onStart` sets
([Timers and shared values](#timers-and-shared-values)).

#### Timers.create {#Timers.create}

```sk8
constant Timers.create = (): Timers
```

A namespace of timers, with none set.

#### set {#Timers.set}

```sk8
constant set = (self: Timers, key: string, at: Timestamp, context: $Context, run: (context: $Context) => Result<void, Error>): void
```

Calls `run` with `context` once, at `at` (at once, if that has
passed). The call is a run of its own, on a worker, under the usual
limits. It starts about on time, or later when every worker is busy.
A timer already set under `key` is replaced.

`context` is kept as it is now, so `run` doesn't get a later change
to a record. A context that holds a `Lock` that this request holds
panics, and names where it is (`context.guards[0]`), because the
lock is given back as this request ends. Timers of different keys
run side by side. **One key never runs twice at once**, so a `set`
made while its function runs takes effect when the function ends.

A function that fails is logged at `error` with its key
(``the timer `reminder:17` failed: …``), under a reference of its
own, and nothing is set again. A timer that must keep going sets
itself again first, as the sweep in
[Reminders](../guides/reminders.md) does.
`[profiles.<name>.timers] maximum` (100,000) is how many timers may
wait at once, across every `Timers` value. One more panics in the
request that sets it, and names the setting. A timer costs its key
and its context, a few hundred bytes.

#### cancel {#Timers.cancel}

```sk8
constant cancel = (self: Timers, key: string): void
```

Removes the timer under `key`. Does nothing if there is none.

### Shared {#Shared}

```sk8
type Shared<$Value> = native
```

One value that the process keeps between requests, such as settings,
flags, or a lookup table. Every request can read it, and any request
can replace it. Make it at the top level: `constant flags =
Shared.create(Flags({ beta: false }));`. It's memory, not a store:
each process has its own, and a restart loses it. A reload starts
the new version from `initial`, for its `onStart` to fill.

It holds `Data` (a function or a `Database` is refused, E0416). Each
worker makes its own copy the first time it reads after a change, so
[`Shared.get`](#Shared.get) costs nothing until then. Don't use it for a value that
changes many times a second: a keyed cache is a design of its own,
**(later)**.

#### Shared.create {#Shared.create}

```sk8
constant Shared.create = (initial: $Value extends Data): Shared<$Value>
```

A shared value, starting at `initial`.

#### get {#Shared.get}

```sk8
constant get = (self: Shared<$Value>): $Value
```

The value as it is now. A request that changes what it got changes
its own copy, and nobody else's: values are copied when they're
changed while shared. Only [`Shared.set`](#Shared.set) reaches other requests.

#### set {#Shared.set}

```sk8
constant set = (self: Shared<$Value>, value: $Value): void
```

Replaces the whole value, for every request that reads it next, on
every worker. If two requests `set` at once, one value or the other
is left, never a mix. If a change reads the value first (adding to a
list), take a `Lock` around the read and the `set`. `set` freezes
the value.

Each worker's copy counts under **`[limits] shared`**, with the
top-level constants. The server's check before it serves counts the
initial values. A `set` that would take more than the limit panics,
and names the setting.

## Functions and constants {#functions-and-constants}

### readProfileName {#readProfileName}

```sk8
constant readProfileName = (): string
```

The name of the profile that the program runs under: `'production'`,
`'development'`, or one that the project declares. Little code needs
to know it; a session cookie's `secure` default does. A choice that
you'd want reviewed is still a parameter.

### setLimits {#setLimits}

```sk8
constant setLimits = (time: Duration | null = null, memory: integer | null = null): void
```

Changes the time and memory limits of the request running now, or of
the timer, test, or script. A report that needs two minutes asks for
them, and every other request keeps the profile's lower default.
`time` and `memory` (bytes) are named for `skate.toml`'s
[`[limits]`](../tools/skate-toml/limits.md) keys. If you leave one
out, it doesn't change.

```sk8
import @skate.process [setLimits];
import @skate.timestamp [Duration];

constant buildReport = (): string => {
    setLimits(time = Duration.fromMinutes(2), memory = 512_000_000);
    return 'the report';
};
```

**You can raise a limit up to the profile's `maximum`**, which a
table in `skate.toml` gives:
`time = { default = '30s', maximum = '2m' }`. One value,
`time = '30s'`, is both the default and the maximum, so nothing can
be raised. Asking for more panics, and says which line to write.
**Lowering is always allowed**: a webhook may give itself half a
second.

**The clock isn't restarted.** The time counts from when the request
started, so `setLimits(time = Duration.fromSeconds(40))` called 25
seconds in leaves 15 more. If you ask for a time that the request
has already had, the request stops there. Memory counts what the
request's values take, as always.

Call it before you take a `Lock`. A lock's lease is set from the
request's time limit when the lock is taken, so asking for more time
while one is held panics, and names the lock. A time of zero or
less, or memory of less than 1 byte, panics too. Under `skate test`
and `skate run`, the profile's maximum applies in the same way, and
what the code asks for becomes the test's or the script's limit (a
script otherwise has no time limit). `skate check` doesn't yet
report a literal past the maximum before the program runs
**(later)**.

Source: `packages/skate/process.sk8`
