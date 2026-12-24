# [http]

- **`[http]`**: The host names the program answers to, and which other sites' pages may send it requests that change something, for every profile.
- **`[profiles.<name>.http]`**: The host names this profile also answers to and the origins it also trusts, added to the top-level `[http] hosts` and `trustedOrigins`, and the proxies in front of it.

**On this page:** [`hosts`](#hosts) · [`trustedOrigins`](#trustedOrigins) · [`blockedCidrs`](#blockedCidrs) · [`trustedProxies`](#trustedProxies) · [`forwardedHeader`](#forwardedHeader) · [`scheme`](#scheme)

## hosts {#hosts}

The host names this program answers to, as a browser sends them in `Host`, without the port: `'example.com'`, `'www.example.com'`, or `'*.example.com'` for every subdomain. A request for any other host is answered with 421 Misdirected Request. `skate serve` refuses to start the `production` profile, or one you declare, with none listed. A profile's list adds to this one.

`request.url` is built from the host a request names, so without this list a client could choose it: a password-reset link mailed from `request.url` would point wherever the client said (and a rebound DNS name could reach the server as another site). Behind a [trusted proxy](#trustedProxies), the host checked is the one the proxy forwards (`x-forwarded-host`, or `host=` in `forwarded`), if it sends one, and otherwise `Host`, so either have the proxy forward the client's or list the name it sends. A name is compared without regard to case; `'*.example.com'` covers `a.example.com` and `a.b.example.com` but not `example.com`, as in [`destinations`](network.md#destinations). The `development` profile lists `'localhost'`, `'127.0.0.1'` and `'[::1]'` unless it writes its own.

**Refused** (E0703): a scheme, a port, a path, a `*` anywhere but a leading `*.`, and an empty entry.

- **Value:** A list of text, each a host name as a browser sends it in `Host`, without the port: a name (`'example.com'`), `*.` and a name for every subdomain of it (`'*.example.com'`), or an address (`'127.0.0.1'`, `'[::1]'`).
- **Default:** `[]`
- **Where:** `[http]` and `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[http]
hosts = ['example.com']
```

## trustedOrigins {#trustedOrigins}

Other sites whose pages may send this program requests that change something (a `POST` from a form there), each as the browser names it in `Origin`: `'https://admin.example.com'`, `'http://localhost:5173'`. Every other cross-origin request but a `GET`, `HEAD` or `OPTIONS` is refused with 403. A profile's list adds to this one.

*Origin* is the web's word here: who may call you, where a [destination](network.md#destinations) is where you may call. A profile's list adds to the top-level one, as its destinations do: `[profiles.development.http] trustedOrigins = ['http://localhost:5173']` lets a development server's pages send them too.

- **Value:** A list of text, each a scheme, a host and an optional port as a browser writes it in `Origin`, with no wildcards and no path: `['https://admin.example.com']`.
- **Default:** `[]`
- **Where:** `[http]` and `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[http]
trustedOrigins = ['https://admin.example.com']
```

## blockedCidrs {#blockedCidrs}

Clients answered 403 Forbidden before the program sees them, each entry a CIDR: `'198.51.100.0/24'`, `'2001:db8:42::/64'`, or one address as `'203.0.113.7/32'`. Each request's client is read as `request.clientAddress` is, behind `trustedProxies`. A profile's list adds to this one.

The refusal is logged, with the client, as the server's other refusals before `onRequest` are ([*Blocked clients*](../request-lifecycle.md#blocked-clients)). A reload applies a change. For blocking that ends by itself, after too many failed sign-ins say, use a rate limit in the program instead ([`@skate.ratelimit`](../../std/ratelimit.md)): this list is for the addresses a person decided to refuse, and a comment beside each can say why and since when.

Each entry is read as [`Cidr.parse`](../../std/network.md#ip-ranges) reads one. **Refused** (E0703): **a bare address**, since an entry is a CIDR: one IPv4 address is written with `/32`; for a bare IPv6 address the fix offers its `/64`, since a client is usually given the whole `/64` and can move to the next address at will, and one address is written with `/128`. Also refused: anything that isn't a CIDR (with the entry to write instead), bits set past its length, an IPv4-mapped address (`::ffff:192.0.2.1`, which the server reads as IPv4), **`0.0.0.0/0` and `::/0`**, which would refuse everyone, and a range that holds a trusted proxy or this machine's loopback address (`127.0.0.1`, `::1`), which would refuse every client behind the proxy, or the proxy itself.

- **Value:** A list of text, each a CIDR: `'198.51.100.0/24'`, `'2001:db8:42::/64'`, or one address as `'203.0.113.7/32'` or `'2001:db8::7/128'`.
- **Default:** `[]`
- **Where:** `[http]` and `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[http]
blockedCidrs = ['198.51.100.0/24']
```

## trustedProxies {#trustedProxies}

The proxies in front of this server, such as nginx: addresses (`'127.0.0.1'`), ranges (`'10.0.0.0/8'`), or `'unix'` for whatever connects to the server's own Unix socket. A request from one of them has its client read from `forwardedHeader`, right to left, skipping the proxies, and its scheme is `scheme`. From any other peer the header is ignored, since anyone can write it: the client is the peer, and none over a Unix socket. Needs `forwardedHeader` and `scheme`.

With [`forwardedHeader`](#forwardedHeader), it says which proxies may name the client, and in which header ([*The client's address*](../../std/http.md#client-address)). All three are per profile only, because the proxies in front of a server are a deployment's: written under the top-level `[http]`, each is refused (E0704). A reload applies a change to any of them.

`skate.toml` refuses, with the entry to write instead, anything that isn't an address, a range or `'unix'` (`localhost`, a port, brackets, `10.1.2.3/8` with bits past its length, `::ffff:10.0.0.1`), and **`0.0.0.0/0` and `::/0`**, which would let anyone name the client (E0703); and `trustedProxies` without `forwardedHeader` and `scheme`, or either of those without it (E0768), with the line to add.

- **Value:** A list of text, each an address (`'127.0.0.1'`), a range (`'10.0.0.0/8'`, `'fd00::/8'`) or `'unix'`.
- **Default:** `[]`
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```

## forwardedHeader {#forwardedHeader}

The header `trustedProxies` set to name the client: `'x-forwarded-for'` (nginx, HAProxy, most load balancers) or `'forwarded'` (RFC 7239's `for=`). Only this one is read, since trusting both would let a client send the one the proxy doesn't overwrite. Required with `trustedProxies`, and has no default.

- **Value:** Text: `'x-forwarded-for'` or `'forwarded'`.
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```

## scheme {#scheme}

How clients reach the proxies in `trustedProxies`, `'https'` or `'http'`: a request through one of them has this scheme in `request.url`. No header is read for it, since nothing shows who wrote one. Without a trusted proxy, the scheme is the connection's. Required with `trustedProxies`, and has no default.

`x-forwarded-proto` and `forwarded`'s `proto=` are never read: a proxy passes a client's own `x-forwarded-proto` through unless it's told to replace it, and a site whose proxy sent none would look like `http`, breaking its links and the check of a request's origin. The deployment knows what its clients are told, as it does for [`hosts`](#hosts). One proxy serving both `http` and `https` to one app can't be described: have the proxy redirect `http` to `https` instead.

- **Value:** Text: `'https'` or `'http'`.
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```
