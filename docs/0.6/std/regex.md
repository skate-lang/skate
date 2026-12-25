# @skate.regex

```sk8
import @skate.regex [Regex, regex, Match];
```

Needs no [permissions](../tools/permissions.md).

Regular expressions: regex`[a-z0-9]+(-[a-z0-9]+)*`, checked when the
program is checked. `import @skate.regex [regex, Regex];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Match`](#Match) · [`Regex`](#Regex) · [`Regex.e164`](#Regex.e164) · [`Regex.email`](#Regex.email) · [`Regex.hexColor`](#Regex.hexColor) · [`Regex.hostname`](#Regex.hostname) · [`Regex.ipv4`](#Regex.ipv4) · [`Regex.ipv4Cidr`](#Regex.ipv4Cidr) · [`Regex.ipv6`](#Regex.ipv6) · [`Regex.ipv6Cidr`](#Regex.ipv6Cidr) · [`Regex.semanticVersion`](#Regex.semanticVersion) · [`Regex.slug`](#Regex.slug) · [`Regex.uuid`](#Regex.uuid) · [`matchAll`](#Regex.matchAll) · [`matchFirst`](#Regex.matchFirst) · [`matchWhole`](#Regex.matchWhole) · [`matches`](#Regex.matches) · [`regex`](#regex) · [`replace`](#Regex.replace) · [`split`](#Regex.split)

A pattern runs in time proportional to the text it reads, whatever
the pattern, so no input can make one hang. That rules out
lookaround and backreferences. If you write one, the error says what
to write instead. `\d` is `[0-9]`, and a digit in any script is
`\p\{Nd}`. A quantifier is written `\d\{4}`, because `{` starts
an interpolation in a template. An interpolation that holds a
`string` matches that text exactly, never as pattern syntax. An
interpolation that holds a `Regex` inserts it as code, with its groups.

## Recipes {#recipes}

#### Matching {#matching}

[`Regex.matchWhole`](#Regex.matchWhole) gives a [`Match`](#Match) when the whole text fits, and
[`Regex.matchFirst`](#Regex.matchFirst) gives the first one anywhere. Each gives `null`
when there's none. [`Regex.matchAll`](#Regex.matchAll) gives every match.
[`Regex.matches`](#Regex.matches) says whether the whole text fits, which is what a
rule wants (`matchFirst(text) != null` asks whether the pattern
occurs anywhere). A `Match` is `{ text, start, groups }`, with
`start` in characters. [`Regex.replace`](#Regex.replace) replaces each match with text
whose `{$name}` placeholders are the groups. [`Regex.split`](#Regex.split) gives the
parts between matches:

```sk8
constant isoDate = regex`(?<year>\d\{4})-(?<month>\d\{2})-(?<day>\d\{2})`;
constant written = isoDate.replace('due 2026-11-24', `{$day}/{$month}/{$year}`);
constant parts = regex`,\s*`.split('a, b,c');
```

`string`'s own functions are unchanged: a `string` is never read as
a pattern.

#### Common patterns {#patterns}

Patterns for common formats are associated constants on [`Regex`](#Regex).
Each follows the standard it names, and matches only what that
standard says: [`Regex.email`](#Regex.email), [`Regex.hostname`](#Regex.hostname), [`Regex.ipv4`](#Regex.ipv4),
[`Regex.ipv6`](#Regex.ipv6), [`Regex.ipv4Cidr`](#Regex.ipv4Cidr), [`Regex.ipv6Cidr`](#Regex.ipv6Cidr), [`Regex.uuid`](#Regex.uuid),
[`Regex.e164`](#Regex.e164), [`Regex.slug`](#Regex.slug), [`Regex.hexColor`](#Regex.hexColor), and
[`Regex.semanticVersion`](#Regex.semanticVersion). Use them with [`Regex.matches`](#Regex.matches) or
[`Regex.matchWhole`](#Regex.matchWhole) to test a whole field, or insert one into a
pattern of your own: `` regex`mailto:{Regex.email}` ``.

There are no patterns for URLs, dates, card numbers, or postal
numbers, because a pattern can't check them. Those need a parser,
such as [`@skate.http.Url.parse`](http.md#Url.parse). A parser is also needed to compare
IP addresses ([`@skate.network.IpAddress.parse`](network.md#IpAddress.parse)), to tell a private
address from a public one **(later)**, and to read a UUID's version
**(later)**.

## Types {#types}

### Regex {#Regex}

```sk8
type Regex<$Groups> = native
```

A pattern whose named groups (`(?<year>\d\{4})`) are the fields of
`$Groups`. Each field is a `string`, or `string | null` for a group
that may not take part in a match.

#### Regex.hostname {#Regex.hostname}

```sk8
constant Regex.hostname
```

A host name (RFC 1123): labels joined by dots. Each label is 1 to 63
letters, digits, and hyphens, and doesn't start or end with a
hyphen. Accepts `localhost`, `example.com`, `xn--bcher-kva.example`
(an internationalised name arrives as punycode), and, as the
standard allows, `1.2.3.4`. Refuses a trailing dot, `_`, and `*`. It
can't check the 253-character limit on the whole name, so compare
`length` too.

#### Regex.email {#Regex.email}

```sk8
constant Regex.email
```

An email address as a browser's `<input type="email" />` accepts it.
This is the WHATWG HTML rule, not RFC 5322, whose full grammar no
pattern can hold. Accepts `ann+tag@example.co.uk`, and also `a@b`
and `a..b@example.com`. Refuses quoted local parts,
`Ann <ann@example.com>`, and internationalised addresses (`josé@…`).
Only sending a message shows that an address exists.

#### Regex.ipv4 {#Regex.ipv4}

```sk8
constant Regex.ipv4
```

An IPv4 address in dotted decimal: four numbers from 0 to 255.
Refuses leading zeros (`01.2.3.4` is octal to some parsers) and the
short forms (`127.1`). It doesn't say whether the address is private
or loopback.

#### Regex.ipv6 {#Regex.ipv6}

```sk8
constant Regex.ipv6
```

An IPv6 address in any of its text forms (RFC 4291, section 2.2, as
RFC 3986's `IPv6address` spells it), in either case. It has eight
groups. `::` can stand for one run of zero groups (`2001:db8::1`,
`::`), and the last 32 bits can be an IPv4 address
(`::ffff:192.0.2.1`). Refuses a zone (`fe80::1%eth0`), which only
some contexts allow. One address has many spellings, so to compare
two, you need a parser, not this.

#### Regex.ipv4Cidr {#Regex.ipv4Cidr}

```sk8
constant Regex.ipv4Cidr
```

An IPv4 network in CIDR form: an address and a prefix length from 0
to 32, without leading zeros (`10.0.0.0/8`). This checks only the
shape, not the bits after the prefix, so `10.0.0.1/8` matches
although its network is `10.0.0.0/8`.

#### Regex.ipv6Cidr {#Regex.ipv6Cidr}

```sk8
constant Regex.ipv6Cidr
```

An IPv6 network in CIDR form: an address and a prefix length from 0
to 128, without leading zeros (`2001:db8::/32`). This checks only
the shape, as `ipv4Cidr` does, not the bits after the prefix.

#### Regex.uuid {#Regex.uuid}

```sk8
constant Regex.uuid
```

A UUID's shape (RFC 9562): 32 hexadecimal digits as 8-4-4-4-12, in
either case. Accepts any version, and the nil and max UUIDs. Refuses
braces, `urn:uuid:`, and the form without hyphens. It doesn't check
the version and variant digits. To read those, you need a parser of
UUIDs.

#### Regex.e164 {#Regex.e164}

```sk8
constant Regex.e164
```

A phone number as stored (ITU-T E.164): `+`, then up to 15 digits,
the first not `0`: `+15555550123`. It isn't a phone number as people
type it (`(555) 555-0123`), so remove spaces and punctuation first.
It doesn't say whether the number is in use.

#### Regex.slug {#Regex.slug}

```sk8
constant Regex.slug
```

A URL slug: lowercase ASCII letters and digits, in runs joined by
single hyphens: `hello-world`, `2026-11-11`. Refuses `Hello`, `-a`,
`a--b`, and the empty text.

#### Regex.hexColor {#Regex.hexColor}

```sk8
constant Regex.hexColor
```

A colour in CSS hex notation (CSS Color 4): `#` and 3, 4, 6, or 8
hexadecimal digits: `#fff`, `#1a2b3c80`.

#### Regex.semanticVersion {#Regex.semanticVersion}

```sk8
constant Regex.semanticVersion
```

A semantic version (semver.org 2.0.0, its own pattern): `1.2.3`,
`1.0.0-alpha.1+build.5`, with each part as a group. Refuses `v1.2.3`
and leading zeros. To compare versions, you need code, not the
pattern.

#### matchWhole {#Regex.matchWhole}

```sk8
constant matchWhole = (self: Regex<$Groups>, text: string): Match<$Groups> | null
```

The match when the whole of `text` fits the pattern, or `null`.

#### matchFirst {#Regex.matchFirst}

```sk8
constant matchFirst = (self: Regex<$Groups>, text: string): Match<$Groups> | null
```

The first match anywhere in `text`, or `null`.

#### matchAll {#Regex.matchAll}

```sk8
constant matchAll = (self: Regex<$Groups>, text: string, limit: integer | null = null): Match<$Groups>[]
```

Every match in `text`, in order and not overlapping. With a `limit`,
there are at most that many.

#### matches {#Regex.matches}

```sk8
constant matches = (self: Regex<$Groups>, text: string): boolean
```

Whether the whole of `text` fits, which is what a rule wants. To ask
whether the pattern occurs anywhere, write
`matchFirst(text) != null`.

#### replace {#Regex.replace}

```sk8
constant replace = (self: Regex<$Groups>, text: string, to: Text<$Groups>, limit: integer | null = null): string
```

`text` with each match replaced by `to`. With a `limit`, only the
first `limit` matches are replaced. `to` is text whose `{$name}`
placeholders are the groups:
`` isoDate.replace(text, `{$day}/{$month}/{$year}`) ``.
Nothing else in `to` is special, so `$` and `\` are themselves. A
group that didn't take part writes nothing.

#### split {#Regex.split}

```sk8
constant split = (self: Regex<$Groups>, text: string, limit: integer | null = null): string[]
```

The parts of `text` between matches. With a `limit`, there are at
most that many parts, and the last holds the rest.

### Match {#Match}

```sk8
type Match<$Groups> = {
    text: string,
    start: integer,
    groups: $Groups,
}
```

A match: the text it covers, where that starts (in characters), and
its named groups.

## Functions and constants {#functions-and-constants}

### regex {#regex}

```sk8
constant regex
```

Writes a [`Regex`](#Regex): regex`[a-z0-9]+`. Skate checks the pattern when it
checks the program. When the expression runs, each interpolation is
escaped (a `string`) or inserted as code (a `Regex`).

Source: `packages/skate/regex.sk8`
