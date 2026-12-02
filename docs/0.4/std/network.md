# @skate.network

```sk8
import @skate.network [IpAddress, InvalidAddress, Cidr];
```

Needs no [grants](../tools/grants.md).

Addresses on a network: [`IpAddress`](#IpAddress), one type for both IPv4 and
IPv6, so code that keeps or compares addresses (an allowlist, a
database's host, a rate limit's key) needn't know which family a
value is in, and [`Cidr`](#Cidr), a range of them (`198.51.100.0/24`).
`import @skate.network [IpAddress];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`@compare(Cidr,Cidr)`](#@compare(Cidr,Cidr)) · [`@compare(IpAddress,IpAddress)`](#@compare(IpAddress,IpAddress)) · [`@toString(Cidr)`](#@toString(Cidr)) · [`@toString(IpAddress)`](#@toString(IpAddress)) · [`Cidr`](#Cidr) · [`Cidr.fromAddress`](#Cidr.fromAddress) · [`Cidr.parse`](#Cidr.parse) · [`InvalidAddress`](#InvalidAddress) · [`IpAddress`](#IpAddress) · [`IpAddress.parse`](#IpAddress.parse) · [`address`](#Cidr.address) · [`bytes`](#IpAddress.bytes) · [`contains`](#Cidr.contains) · [`containsCidr`](#Cidr.containsCidr) · [`prefixLength`](#Cidr.prefixLength) · [`version`](#IpAddress.version)

`IpAddress.parse('203.0.113.9')` and `IpAddress.parse('2001:db8::1')`
give an `IpAddress`; `{address}` in a template writes it back in its
one canonical spelling.

## Recipes {#recipes}

#### IP addresses {#ip-addresses}

```sk8
// The address a form gave, in the one spelling it's written back in.
constant normalized = (text: string): Result<string, InvalidAddress> =>
    ok(`{try IpAddress.parse(text)}`);
```

- **`==` compares addresses, not spellings**: `2001:db8::1` and
  `2001:DB8:0:0:0:0:0:1` are equal. `<` and the other orderings put
  every IPv4 address before every IPv6 one, then go in numeric order,
  so `10.0.0.9 < 10.0.0.10`, which comparing the text gets wrong.
- **An IPv4-mapped address is an IPv6 address.** `::ffff:192.0.2.1`
  has version `6`, 16 bytes, is written back as `::ffff:192.0.2.1`
  and isn't equal to `192.0.2.1`. The two reach the same host, but
  folding one into the other would make `==` answer a question about
  routing that the text didn't ask, and an allowlist written in one
  family would quietly start matching the other.
- **An `IpAddress` isn't `Data`**: it holds bytes, which JSON has no
  form for, so `Json.encode` refuses a value with one in it (E0416,
  naming the field). Write `` `{address}` `` into a `string` field,
  and read it back with [`IpAddress.parse`](#IpAddress.parse).
- **It needs no capability**: parsing and writing are work on the
  text.
- **A request's client is an `IpAddress`**: `request.clientAddress`,
  read behind a list of trusted proxies
  ([*The client's address*](http.md#client-address)).
- **(later):** ports, an address from its bytes, and the IPv4
  address inside a mapped one.

#### IP ranges {#ip-ranges}

A [`Cidr`](#Cidr) is a range of addresses written as CIDR: the first address,
`/`, and how many of its leading bits every address in the range
shares, its prefix length.

```sk8
// Whether a client is on the office network.
constant office = Cidr.parse('198.51.100.0/24') ?? panic('a range');

constant isInOffice = (client: IpAddress): boolean => office.contains(client);

// One key per IPv6 client network (`2001:db8:1:2::/64`), since a
// client is usually given the whole /64, and per IPv4 address.
constant keyOf = (client: IpAddress): string => `{Cidr.fromAddress(client)}`;
```

- **A range is written from its first address**: `198.51.100.7/24`
  is refused, and the reason gives the range it's in,
  `198.51.100.0/24`. A bare address is refused too, with its range
  of one, `/32` or `/128`.
- **A range holds addresses of its own family only.** `0.0.0.0/0`
  doesn't contain an IPv6 address, and an IPv4 range doesn't contain
  an IPv4-mapped one (`::ffff:192.0.2.1`), as `IpAddress`'s `==`
  keeps the two apart.
- **`==` compares ranges**, and the orderings put IPv4 ranges first,
  then go by first address, then the wider range first:
  `10.0.0.0/8 < 10.0.0.0/16 < 10.1.0.0/16`.
- **A `Cidr` isn't `Data`**, as an `IpAddress` isn't: write
  `` `{range}` `` into a `string` field and read it back with
  [`Cidr.parse`](#Cidr.parse).
- **[`Cidr.containsCidr`](#Cidr.containsCidr) asks whether a whole CIDR is inside another**,
  where [`Cidr.contains`](#Cidr.contains) asks it of one address.
- **(later):** whether two
  overlap, splitting one and going through its addresses.

## Types {#types}

### IpAddress {#IpAddress}

```sk8
type IpAddress = opaque(bytes)
```

An IPv4 or IPv6 address, read and checked. What it holds is its
bytes in network order: 4 for IPv4, 16 for IPv6.

An IPv4-mapped IPv6 address (`::ffff:192.0.2.1`) is an IPv6 address,
as it was written: it isn't equal to `192.0.2.1`, and it's written
back as `::ffff:192.0.2.1`. Treating the two as one would make `==`
answer a question about routing that the text didn't ask.

#### IpAddress.parse {#IpAddress.parse}

```sk8
constant IpAddress.parse = (text: string): Result<IpAddress, InvalidAddress>
```

`text` read as an IPv4 address, four decimal numbers from 0 to 255
(`192.0.2.1`), or an IPv6 address as RFC 4291 writes it, in either
case, with `::` and an IPv4 tail (`2001:DB8::1`,
`::ffff:192.0.2.1`).

**It reads nothing else**, and each refusal is an [`InvalidAddress`](#InvalidAddress)
whose `reason` says what to write instead: a leading zero
(`010.0.0.1`, which some readers take as octal 8 and others as 10),
a shortened or single-number IPv4 (`127.1`, `2130706433`), hex IPv4
(`0x7f.0.0.1`), spaces, brackets (`[::1]`, a URL's way of writing
it), a port (`192.0.2.1:80`), a range (`10.0.0.0/8`) and a host
name. **A zone (`fe80::1%eth0`) is refused**: it names a network
interface on one machine, so it means nothing anywhere else, and the
reason says to write `fe80::1`.

#### bytes {#IpAddress.bytes}

```sk8
property bytes = (self: IpAddress): bytes
```

The address as it travels, its wire form: 4 bytes for IPv4, 16 for
IPv6, in network order (`192.0.2.1` is `c0000201`).

#### version {#IpAddress.version}

```sk8
property version = (self: IpAddress): 4 | 6
```

`4` or `6`: which family the address is in. A mapped address
(`::ffff:192.0.2.1`) is `6`.

#### @compare(IpAddress,IpAddress) {#@compare(IpAddress,IpAddress)}

```sk8
constant @compare = (left: IpAddress, right: IpAddress): Ordering
```

IPv4 addresses come before IPv6 ones, and within a family addresses
are in numeric order, so `10.0.0.9 < 10.0.0.10`, which text order
gets wrong.

#### @toString(IpAddress) {#@toString(IpAddress)}

```sk8
constant @toString = (self: IpAddress): string
```

`{address}` in a template writes the canonical text (RFC 5952): IPv4
as four decimal numbers, IPv6 in lowercase with leading zeros
dropped and the longest run of two or more zero groups written `::`
(the first, if two are as long). So
`2001:0DB8:0000:0000:0000:0000:0000:0001` is written `2001:db8::1`.
Every spelling of one address is written the same way, and what's
written reads back as the same address. A mapped address keeps its
IPv4 tail: `::ffff:192.0.2.1`.

### Cidr {#Cidr}

```sk8
type Cidr = opaque(bytes)
```

A range of IP addresses, written as CIDR: `198.51.100.0/24` is every
address whose first 24 bits are `198.51.100`'s, and `2001:db8::/32`
every one starting `2001:db8:`. What it holds is the first address's
bytes and the prefix length.

#### Cidr.parse {#Cidr.parse}

```sk8
constant Cidr.parse = (text: string): Result<Cidr, InvalidAddress>
```

`text` read as a range: an address as [`IpAddress.parse`](#IpAddress.parse) reads it,
`/`, and a prefix length, a whole number from 0 to 32 for IPv4 or to
128 for IPv6, without leading zeros.

**It reads nothing else**, and each refusal is an [`InvalidAddress`](#InvalidAddress)
(its `kind` is `'range'`) whose `reason` says what to write instead:
an address with bits set past the prefix (`198.51.100.7/24`, which
is in `198.51.100.0/24`), a bare address (its range of one is
`192.0.2.1/32`, or `/128` for IPv6), a prefix too long for the
family (`10.0.0.0/33`) or with a leading zero (`/08`), and anything
[`IpAddress.parse`](#IpAddress.parse) refuses before the `/`.

#### Cidr.fromAddress {#Cidr.fromAddress}

```sk8
constant Cidr.fromAddress = (address: IpAddress, ipv4Bits: integer = 32, ipv6Bits: integer = 64): Cidr
```

The range `address` is in, of `ipv4Bits` for an IPv4 address and
`ipv6Bits` for an IPv6 one: by default the address alone for IPv4,
and its `/64` for IPv6, since a client is usually given a whole `/64`
and can move between its addresses at will. A number of bits past
the family's (33 for IPv4, 129 for IPv6) panics.

#### contains {#Cidr.contains}

```sk8
constant contains = (self: Cidr, address: IpAddress): boolean
```

Whether `address` is in this range: the same family, and the same
first `prefixLength` bits. An IPv4 range never contains an IPv6
address, an IPv4-mapped one (`::ffff:192.0.2.1`) included.

#### containsCidr {#Cidr.containsCidr}

```sk8
constant containsCidr = (self: Cidr, other: Cidr): boolean
```

Whether every address of `other` is in this one: the same family, a
prefix at least as long, and its first address inside this one. A
CIDR contains itself; one that only overlaps isn't contained
(`10.0.0.0/8` doesn't contain `0.0.0.0/0`), and one of the other
family never is. [`Cidr.contains`](#Cidr.contains) asks the same of one address.

#### address {#Cidr.address}

```sk8
property address = (self: Cidr): IpAddress
```

The range's first address: `10.0.0.0` for `10.0.0.0/8`.

#### prefixLength {#Cidr.prefixLength}

```sk8
property prefixLength = (self: Cidr): integer
```

How many leading bits every address in the range shares: `8` for
`10.0.0.0/8`.

#### @compare(Cidr,Cidr) {#@compare(Cidr,Cidr)}

```sk8
constant @compare = (left: Cidr, right: Cidr): Ordering
```

IPv4 ranges come before IPv6 ones; within a family, ranges are in
order of their first address, and of two with the same first
address the wider comes first: `10.0.0.0/8 < 10.0.0.0/16`.

#### @toString(Cidr) {#@toString(Cidr)}

```sk8
constant @toString = (self: Cidr): string
```

`{range}` in a template writes the first address in its canonical
text, `/` and the prefix length: `2001:db8::/32`. What's written
reads back as the same range.

## Errors {#errors}

### InvalidAddress {#InvalidAddress}

```sk8
type InvalidAddress extends Error = {
    text: string,
    reason: string,
    kind: 'address' | 'range' = 'address',
    getter message: string,
}
```

Text that isn't an IP address: `reason` says why, and what to write
instead where there's one thing it could have meant.

`kind` says which was asked for: `'address'` from
[`IpAddress.parse`](#IpAddress.parse), `'range'` from [`Cidr.parse`](#Cidr.parse).

Source: `packages/skate/network.sk8`
