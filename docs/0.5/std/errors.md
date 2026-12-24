# @skate.errors

```sk8
import @skate.errors [
    SimpleError,
    ScriptExit,
    OutOfRange,
    MissingKey,
    IndexOutOfRange,
    InvalidUtf8,
    InvalidCodePoint,
    InvalidHex,
    InvalidBase64,
    InvalidBase32,
    InvalidNumber,
    ConfigurationError,
    ConnectError,
    Issue,
    DecodeError,
    Rule,
    Validator,
    InvalidDuration,
    InvalidTimestamp,
];
```

Needs no [permissions](../tools/permissions.md).

Errors for general use, and the ones that the language's own
operations produce:
`import @skate.errors [SimpleError];`.
This file also holds what every decoder reports with, a
[`DecodeError`](#DecodeError) of [`Issue`](#Issue)s, and the [`Validator`](#Validator), which states rules
beyond a type.

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`ConfigurationError`](#ConfigurationError) · [`ConnectError`](#ConnectError) · [`DecodeError`](#DecodeError) · [`IndexOutOfRange`](#IndexOutOfRange) · [`InvalidBase32`](#InvalidBase32) · [`InvalidBase64`](#InvalidBase64) · [`InvalidCodePoint`](#InvalidCodePoint) · [`InvalidDuration`](#InvalidDuration) · [`InvalidHex`](#InvalidHex) · [`InvalidNumber`](#InvalidNumber) · [`InvalidTimestamp`](#InvalidTimestamp) · [`InvalidUtf8`](#InvalidUtf8) · [`Issue`](#Issue) · [`MissingKey`](#MissingKey) · [`OutOfRange`](#OutOfRange) · [`Rule`](#Rule) · [`ScriptExit`](#ScriptExit) · [`SimpleError`](#SimpleError) · [`Validator`](#Validator) · [`Validator.create`](#Validator.create) · [`check`](#Validator.check) · [`require`](#Validator.require)

To end with an exit status of its own choosing, a script fails with
a [`ScriptExit`](#ScriptExit) from `main`. [`skate run`](../tools/run.md) then ends
quietly with that status, as the script asked.

## Recipes {#recipes}

#### Rules beyond the type {#validators}

**Rules beyond the type are a [`Validator`](#Validator).** You write them against
the type rather than a value, so they can be in a file of their own.
Each [`Validator.require`](#Validator.require) returns a new validator, so the calls
chain, and the result can be a top-level constant:

```sk8
type NewEntry = { name: string };

constant entryRules = Validator.create(NewEntry)
    .require('/name', (entry) => entry.name.trim().length > 0, "can't be empty");
```

**A decoder takes them**, `request.decodeJson(NewEntry, rules =
entryRules)`, and checks them once the body fits its type: every
broken rule is an issue of the same `InvalidBody`. Elsewhere,
`try entryRules.check(value, DecodeError)` fails with the error type
that you name (one whose only fields are `issues` and `truncated`).
Rules run only on a value that fits, so a shape mismatch and a
broken rule aren't reported together. Every decoder takes `rules`
and `maxIssues`, except a database read's, because its row has only
so many columns.

## Types {#types}

### Issue {#Issue}

```sk8
type Issue = {
    path: string,
    reason: string,
}
```

One thing wrong with a value that was read. `path` says where. It's
a JSON Pointer into the value (`/lines/0/price`, or the empty string
for the whole of it), or a bare name where there's no document (a
variable, `PORT`, or a column, `created_at`). `reason` says what's
wrong there (``should be `integer`, but it's the string "x"``, or a
rule's own reason).

### Rule {#Rule}

```sk8
type Rule<$Value> = {
    path: string,
    holds: (value: $Value) => boolean,
    reason: string,
}
```

One rule of a [`Validator`](#Validator): what must hold of the value, where in the
value to report it, and why.

### Validator {#Validator}

```sk8
type Validator<$Value> = {
    rules: Rule<$Value>[],
}
```

Rules for values of one type. You write them against the type rather
than a value, so you can keep them in a file of their own and reuse
them (the documentation of `@skate.errors` has an example). Run them
on a value with [`Validator.check`](#Validator.check), or give them to a decoder:
`request.decodeJson(NewEntry, rules = entryRules)` reads the body
and then checks it, and every broken rule is an issue of the one
error.

#### Validator.create {#Validator.create}

```sk8
constant Validator.create = ($Value: type): Validator<$Value>
```

A validator for values of `$Value`, with no rules yet.

#### require {#Validator.require}

```sk8
constant require = (self: Validator<$Value>, path: string, holds: (value: $Value) => boolean, reason: string): Validator<$Value>
```

A copy with one more rule: `holds` must return `true` for the value,
or the check reports `reason` at `path`. The original doesn't
change, so a validator can be a top-level constant, and the calls
chain.

#### check {#Validator.check}

```sk8
constant check = (self: Validator<$Value>, value: $Value, $Failure: type extends DecodeError): Result<void, $Failure>
```

Runs every rule on `value`. It succeeds if all of them hold.
Otherwise, it fails with the type you ask for, which holds every
broken rule. That's `InvalidBody` for a request's body, which
answers 422, and [`DecodeError`](#DecodeError) anywhere else.

## Errors {#errors}

### SimpleError {#SimpleError}

```sk8
type SimpleError extends Error = {
    reason: string,
    getter message: string,
}
```

A one-off error, when no specific type is worth declaring: `reason`
is its message.

### ScriptExit {#ScriptExit}

```sk8
type ScriptExit extends Error = {
    status: integer,
    reason: string,
    getter message: string,
}
```

The ending that a script chose. When `main` returns it as its
failure, `skate run` exits with `status`, and writes `reason` as it
is to standard error, unless `reason` is empty. It leaves out the
report that a failure gets, because the script chose to end this
way:
`fail ScriptExit({ status: 1, reason: '3 names are retired' })`.

`status` must be 1, or 3 to 125: 0 is success, 2 says that the
command line was wrong, and 126 and up are the shell's and the
signals'. Any other status is reported in full, as any failure is,
with status 1. Anywhere else, under `skate test` or in the server,
it's an error like any other.

### OutOfRange {#OutOfRange}

```sk8
type OutOfRange extends Error = {
    value: string,
    target: string,
    getter message: string,
}
```

A number didn't fit the type it was converted to: `try u8(count)`.

### MissingKey {#MissingKey}

```sk8
type MissingKey extends Error = {
    key: string,
    getter message: string,
}
```

`map.lookup(key)` found no entry for the key.

### IndexOutOfRange {#IndexOutOfRange}

```sk8
type IndexOutOfRange extends Error = {
    index: integer,
    length: integer,
    getter message: string,
}
```

`items.lookup(index)` was outside the array.

### InvalidUtf8 {#InvalidUtf8}

```sk8
type InvalidUtf8 extends Error = {
    byte: integer,
    getter message: string,
}
```

Bytes that aren't valid UTF-8, so they can't be read as a `string`:
`byte` is where the first bad one is.

### InvalidCodePoint {#InvalidCodePoint}

```sk8
type InvalidCodePoint extends Error = {
    at: integer,
    value: integer,
    getter message: string,
}
```

A number that `string.fromCodePoints` can't make a character of:
`value` is the first such number, and `at` is where it is in the
list, counting from 0. A character is a Unicode code point, from `0`
to `0x10FFFF`, but not a surrogate (`0xD800` to `0xDFFF`), which
UTF-16 uses only in pairs, to write one character.

### InvalidHex {#InvalidHex}

```sk8
type InvalidHex extends Error = {
    at: integer,
    reason: string,
    getter message: string,
}
```

Text that `bytes.fromHex` couldn't read as hexadecimal: `at` is the
character that stopped it, counting from 0, and `reason` says why.
The error doesn't keep the text, because what's decoded is often a
secret.

### InvalidBase64 {#InvalidBase64}

```sk8
type InvalidBase64 extends Error = {
    at: integer,
    reason: string,
    getter message: string,
}
```

Text that `bytes.fromBase64` couldn't read as base64: `at` is the
character that stopped it, or the length when the padding is wrong.
The error doesn't keep the text, as for [`InvalidHex`](#InvalidHex).

### InvalidBase32 {#InvalidBase32}

```sk8
type InvalidBase32 extends Error = {
    at: integer,
    reason: string,
    getter message: string,
}
```

Text that `bytes.fromBase32` couldn't read as base32, as for
[`InvalidBase64`](#InvalidBase64).

### InvalidNumber {#InvalidNumber}

```sk8
type InvalidNumber extends Error = {
    text: string,
    target: string,
    getter message: string,
}
```

Text that isn't the number it was read as: `integer.parse('12a')`.

### ConfigurationError {#ConfigurationError}

```sk8
type ConfigurationError extends Error = {
    reason: string,
    getter message: string,
}
```

The settings of a service can't work. `Type.configure(…)` finds
this: `Database.configure('postgress://…')`.

### ConnectError {#ConnectError}

```sk8
type ConnectError extends Error = {
    target: string,
    reason: string,
    getter message: string,
}
```

Connecting to a service failed: by `.connect()`, or on first use.

### DecodeError {#DecodeError}

```sk8
type DecodeError extends Error = {
    issues: Issue[],
    truncated: boolean = false,
    getter message: string,
}
```

Data didn't fit the type it was read as, or broke a rule that a
[`Validator`](#Validator) states. `issues` holds every issue found, in the order
of the type's fields. A decoder stops after `maxIssues` (100 by
default). `truncated` is then `true`: there was more wrong than
`issues` holds.

### InvalidDuration {#InvalidDuration}

```sk8
type InvalidDuration extends Error = {
    text: string,
    reason: string,
    getter message: string,
}
```

Text that isn't a duration in either accepted form (`14d`, `1h30m`,
or ISO 8601's `PT1H30M`): `reason` says why and lists both forms.

### InvalidTimestamp {#InvalidTimestamp}

```sk8
type InvalidTimestamp extends Error = {
    text: string,
    reason: string,
    getter message: string,
}
```

Text that isn't an instant: `reason` says why, and `text` is what
was read. A missing offset is the usual cause: text without one
doesn't say where it was local to.

Source: `packages/skate/errors.sk8`
