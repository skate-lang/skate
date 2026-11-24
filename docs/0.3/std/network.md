# @skate.network

## IP addresses {#ip-addresses}

```sk8
import @skate.network [InvalidAddress, IpAddress];

// The address a form gave, in the one spelling it's written back in.
constant normalized = (text: string): Result<string, InvalidAddress> =>
    ok(`{try IpAddress.parse(text)}`);
```

`@skate.network` holds `IpAddress`, one type for both IPv4 and IPv6, so code that keeps or compares addresses (an allowlist, a database's host, a rate limit's key) needn't know which family a value is in.

- **`IpAddress.parse(text)`** gives a `Result<IpAddress, InvalidAddress>`. It reads IPv4 as four decimal numbers from 0 to 255 (`192.0.2.1`) and IPv6 as RFC 4291 writes it, in either case, with `::` and an IPv4 tail (`2001:DB8::1`, `::ffff:192.0.2.1`). **It reads nothing else**, and each refusal's `reason` says what to write instead: a leading zero (`010.0.0.1`, which some readers take as octal 8 and others as 10), a shortened or single-number IPv4 (`127.1`, `2130706433`), hex IPv4 (`0x7f.0.0.1`), spaces, brackets (`[::1]`, a URL's way of writing it), a port (`192.0.2.1:80`), a range (`10.0.0.0/8`) and a host name. **A zone (`fe80::1%eth0`) is refused**: it names a network interface on one machine, so it means nothing anywhere else, and the reason says to write `fe80::1`.
- **`{address}` in a template writes the canonical text** (RFC 5952): IPv4 as four numbers, IPv6 in lowercase, leading zeros dropped and the longest run of two or more zero groups written `::` (the first, if two are as long), so `2001:0DB8:0:0:0:0:0:1` is written `2001:db8::1`. Every spelling of one address is written the same way, and what's written reads back as the same address.
- **`address.bytes`** is the wire form: 4 bytes for IPv4 and 16 for IPv6, in network order (`192.0.2.1` is `c0000201`). **`address.version`** is `4` or `6`.
- **`==` compares addresses, not spellings**: `2001:db8::1` and `2001:DB8:0:0:0:0:0:1` are equal. `<` and the other orderings put every IPv4 address before every IPv6 one, then go in numeric order, so `10.0.0.9 < 10.0.0.10`, which comparing the text gets wrong.
- **An IPv4-mapped address is an IPv6 address.** `::ffff:192.0.2.1` has version `6`, 16 bytes, is written back as `::ffff:192.0.2.1` and isn't equal to `192.0.2.1`. The two reach the same host, but folding one into the other would make `==` answer a question about routing that the text didn't ask, and an allowlist written in one family would quietly start matching the other.
- **An `IpAddress` isn't `Data`**: it holds bytes, which JSON has no form for, so `Json.encode` refuses a value with one in it (E0416, naming the field). Write `` `{address}` `` into a `string` field, and read it back with `IpAddress.parse`.
- **It needs no capability**: parsing and writing are work on the text.
- **A request's client is an `IpAddress`**: `request.clientAddress`, read behind a list of trusted proxies ([*The client's address*](http.md#client-address)).
- **(later):** ranges (`10.0.0.0/8`) as a type, an address from its bytes, and the IPv4 address inside a mapped one.
