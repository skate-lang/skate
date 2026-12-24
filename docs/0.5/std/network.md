# @skate.network

```sk8
import @skate.network [IpAddress, InvalidAddress, Cidr];
```

Needs no [grants](../tools/grants.md).

Addresses on a network: [`IpAddress`](#IpAddress) and [`Cidr`](#Cidr). An `IpAddress` is
one type for both IPv4 and IPv6, so code that keeps or compares
addresses (an allowlist, a database's host, or a rate limit's key)
doesn't need to know which family a value is in. A `Cidr` is a range
of addresses (`198.51.100.0/24`).
`import @skate.network [IpAddress];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`@compare(Cidr,Cidr)`](#@compare(Cidr,Cidr)) · [`@compare(IpAddress,IpAddress)`](#@compare(IpAddress,IpAddress)) · [`@toString(Cidr)`](#@toString(Cidr)) · [`@toString(IpAddress)`](#@toString(IpAddress)) · [`Cidr`](#Cidr) · [`Cidr.fromAddress`](#Cidr.fromAddress) · [`Cidr.parse`](#Cidr.parse) · [`InvalidAddress`](#InvalidAddress) · [`IpAddress`](#IpAddress) · [`IpAddress.parse`](#IpAddress.parse) · [`address`](#Cidr.address) · [`bytes`](#IpAddress.bytes) · [`contains`](#Cidr.contains) · [`containsCidr`](#Cidr.containsCidr) · [`prefixLength`](#Cidr.prefixLength) · [`version`](#IpAddress.version)

`IpAddress.parse('203.0.113.9')` and
`IpAddress.parse('2001:db8::1')` each give an `IpAddress`. In a
template, `{address}` writes it back in its one canonical spelling.

## Recipes {#recipes}

#### IP addresses {#ip-addresses}

```sk8
// The address a form gave, in the one spelling it's written back in.
constant normalized = (text: string): Result<string, InvalidAddress> =>
    ok(`{try IpAddress.parse(text)}`);
```

- **`==` compares addresses, not spellings**: `2001:db8::1` and
  `2001:DB8:0:0:0:0:0:1` are equal. `<` and the other orderings put
  every IPv4 address before every IPv6 one, then go in numeric
  order. So `10.0.0.9 < 10.0.0.10`, which a comparison of the text
  gets wrong.
- **An IPv4-mapped address is an IPv6 address.** `::ffff:192.0.2.1`
  has version `6`, has 16 bytes, is written back as
  `::ffff:192.0.2.1`, and isn't equal to `192.0.2.1`. The two reach
  the same host. But if Skate treated them as one address, `==`
  would answer a question about routing that the text didn't ask,
  and an allowlist written in one family would also match the other
  without saying so.
- **An `IpAddress` isn't `Data`.** It holds bytes, which JSON has no
  form for, so `Json.encode` refuses a value that contains one
  (E0416, which names the field). Write `` `{address}` `` into a
  `string` field, and read it back with [`IpAddress.parse`](#IpAddress.parse).
- **It needs no capability**: parsing and writing work only on the
  text.
- **A request's client is an `IpAddress`**: `request.clientAddress`,
  which the server can read behind a list of trusted proxies
  ([*The client's address*](http.md#client-address)).
- **(later):** ports, an address from its bytes, and the IPv4
  address inside a mapped one.

#### IP ranges {#ip-ranges}

A [`Cidr`](#Cidr) is a range of addresses written as CIDR: the first address,
`/`, and the prefix length. The prefix length is how many leading
bits every address in the range shares.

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
  `198.51.100.0/24`. A bare address is refused too, and the reason
  gives the range that holds only that address, `/32` or `/128`.
- **A range holds addresses of its own family only.** `0.0.0.0/0`
  doesn't contain an IPv6 address. An IPv4 range doesn't contain an
  IPv4-mapped one (`::ffff:192.0.2.1`), as `==` on an `IpAddress`
  keeps the two apart.
- **`==` compares ranges.** The orderings put IPv4 ranges first,
  then go by first address, then put the wider range first:
  `10.0.0.0/8 < 10.0.0.0/16 < 10.1.0.0/16`.
- **A `Cidr` isn't `Data`**, as an `IpAddress` isn't. Write
  `` `{range}` `` into a `string` field, and read it back with
  [`Cidr.parse`](#Cidr.parse).
- **[`Cidr.containsCidr`](#Cidr.containsCidr) asks whether a whole CIDR is inside
  another.** [`Cidr.contains`](#Cidr.contains) asks it of one address.
- **(later):** whether two overlap, splitting one, and going through
  its addresses.

## Types {#types}

### IpAddress {#IpAddress}

```sk8
type IpAddress = opaque(bytes)
```

An IPv4 or IPv6 address, read and checked. It holds the address's
bytes in network order: 4 for IPv4, 16 for IPv6.

An IPv4-mapped IPv6 address (`::ffff:192.0.2.1`) is an IPv6 address,
as it was written: it isn't equal to `192.0.2.1`, and it's written
back as `::ffff:192.0.2.1`. If the two were one address, `==` would
answer a question about routing that the text didn't ask.

#### IpAddress.parse {#IpAddress.parse}

```sk8
constant IpAddress.parse = (text: string): Result<IpAddress, InvalidAddress>
```

Reads `text` as an IP address. An IPv4 address is four decimal
numbers from 0 to 255 (`192.0.2.1`). An IPv6 address is written as
RFC 4291 says, in either case, and may use `::` and an IPv4 tail
(`2001:DB8::1`, `::ffff:192.0.2.1`).

**It reads nothing else.** Each refusal is an [`InvalidAddress`](#InvalidAddress) whose
`reason` says what to write instead. It refuses:

- a leading zero (`010.0.0.1`, which some readers take as octal 8
  and others as 10);
- a shortened or single-number IPv4 address (`127.1`, `2130706433`);
- a hexadecimal IPv4 address (`0x7f.0.0.1`);
- spaces;
- brackets (`[::1]`, as a URL writes it);
- a port (`192.0.2.1:80`);
- a range (`10.0.0.0/8`);
- a host name;
- **a zone (`fe80::1%eth0`)**, which names a network interface on
  one machine, so it means nothing anywhere else. The reason says to
  write `fe80::1`.

#### bytes {#IpAddress.bytes}

```sk8
property bytes = (self: IpAddress): bytes
```

The address's bytes in network order, the form it has on the wire: 4
bytes for IPv4, 16 for IPv6 (`192.0.2.1` is `c0000201`).

#### version {#IpAddress.version}

```sk8
property version = (self: IpAddress): 4 | 6
```

Which family the address is in: `4` or `6`. A mapped address
(`::ffff:192.0.2.1`) is `6`.

#### @compare(IpAddress,IpAddress) {#@compare(IpAddress,IpAddress)}

```sk8
constant @compare = (left: IpAddress, right: IpAddress): Ordering
```

Puts IPv4 addresses before IPv6 ones, and the addresses of one
family in numeric order. So `10.0.0.9 < 10.0.0.10`, which text order
gets wrong.

#### @toString(IpAddress) {#@toString(IpAddress)}

```sk8
constant @toString = (self: IpAddress): string
```

`{address}` in a template writes the canonical text (RFC 5952). IPv4
is four decimal numbers. IPv6 is in lowercase, without leading
zeros, and with the longest run of two or more zero groups written
`::` (the first run, if two are as long). So
`2001:0DB8:0000:0000:0000:0000:0000:0001` is written `2001:db8::1`.
Every spelling of one address is written the same way, and the text
reads back as the same address. A mapped address keeps its IPv4
tail: `::ffff:192.0.2.1`.

### Cidr {#Cidr}

```sk8
type Cidr = opaque(bytes)
```

A range of IP addresses, written as CIDR. `198.51.100.0/24` is every
address whose first 24 bits are `198.51.100`'s, and `2001:db8::/32`
is every address that starts with `2001:db8:`. It holds the first
address's bytes and the prefix length.

#### Cidr.parse {#Cidr.parse}

```sk8
constant Cidr.parse = (text: string): Result<Cidr, InvalidAddress>
```

Reads `text` as a range: an address as [`IpAddress.parse`](#IpAddress.parse) reads it,
`/`, and a prefix length. The prefix length is a whole number
without leading zeros, from 0 to 32 for IPv4 or to 128 for IPv6.

**It reads nothing else.** Each refusal is an [`InvalidAddress`](#InvalidAddress) (its
`kind` is `'range'`) whose `reason` says what to write instead. It
refuses:

- an address with bits set past the prefix (`198.51.100.7/24`, which
  is in `198.51.100.0/24`);
- a bare address (the range that holds only that address is
  `192.0.2.1/32`, or `/128` for IPv6);
- a prefix that's too long for the family (`10.0.0.0/33`), or has a
  leading zero (`/08`);
- anything before the `/` that [`IpAddress.parse`](#IpAddress.parse) refuses.

#### Cidr.fromAddress {#Cidr.fromAddress}

```sk8
constant Cidr.fromAddress = (address: IpAddress, ipv4Bits: integer = 32, ipv6Bits: integer = 64): Cidr
```

The range that `address` is in, with a prefix of `ipv4Bits` for an
IPv4 address and `ipv6Bits` for an IPv6 one. By default, that's the
address alone for IPv4, and its `/64` for IPv6, because a client is
usually given a whole `/64` and can move between its addresses at
will. More bits than the family has (33 for IPv4, 129 for IPv6)
panics.

#### contains {#Cidr.contains}

```sk8
constant contains = (self: Cidr, address: IpAddress): boolean
```

Whether `address` is in this range: it has the same family, and the
same first `prefixLength` bits. An IPv4 range never contains an IPv6
address, not even an IPv4-mapped one (`::ffff:192.0.2.1`).

#### containsCidr {#Cidr.containsCidr}

```sk8
constant containsCidr = (self: Cidr, other: Cidr): boolean
```

Whether every address of `other` is in this range. That's so when
the two have the same family, `other`'s prefix is at least as long,
and its first address is inside this range. A CIDR contains itself.
A range that only overlaps isn't contained (`10.0.0.0/8` doesn't
contain `0.0.0.0/0`), and a range of the other family never is.
[`Cidr.contains`](#Cidr.contains) asks the same of one address.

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

Puts IPv4 ranges before IPv6 ones, and the ranges of one family in
order of their first address. Of two ranges with the same first
address, the wider comes first: `10.0.0.0/8 < 10.0.0.0/16`.

#### @toString(Cidr) {#@toString(Cidr)}

```sk8
constant @toString = (self: Cidr): string
```

`{range}` in a template writes the first address in its canonical
text, `/`, and the prefix length: `2001:db8::/32`. The text reads
back as the same range.

## Errors {#errors}

### InvalidAddress {#InvalidAddress}

```sk8
type InvalidAddress extends Error = {
    text: string,
    reason: string,
    kind: 'address' | 'cidr' = 'address',
    getter message: string,
}
```

Text that isn't an IP address: `reason` says why. It also says what
to write instead, when the text could have meant only one thing.

`kind` says which was asked for: `'address'` from
[`IpAddress.parse`](#IpAddress.parse), `'cidr'` from [`Cidr.parse`](#Cidr.parse).

Source: `packages/skate/network.sk8`
