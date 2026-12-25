# [http]

- **`[http]`**: The host names the program answers to, and which other sites' pages may send it requests that change something, for every profile.
- **`[profiles.<name>.http]`**: The host names this profile also answers to, the origins it also trusts, and the proxies in front of it. The names and origins are added to the top-level `[http] hosts` and `trustedOrigins`.

**On this page:** [`hosts`](#hosts) · [`trustedOrigins`](#trustedOrigins) · [`blockedCidrs`](#blockedCidrs) · [`trustedProxies`](#trustedProxies) · [`forwardedHeader`](#forwardedHeader) · [`scheme`](#scheme)

## hosts {#hosts}

The host names this program answers to, as a browser sends them in `Host`, without the port: `'example.com'`, `'www.example.com'`, or `'*.example.com'` for every subdomain. A request for any other host is answered with 421 Misdirected Request. If none is listed, `skate serve` refuses to start the `production` profile, or one you declare. A profile's list adds to this one.

Skate builds `request.url` from the host that a request names, so without this list a client could choose that host. If you mailed a password-reset link made from `request.url`, the link would point wherever the client said. A rebound DNS name could also reach the server as another site.

Behind a [trusted proxy](#trustedProxies), the server checks the host that the proxy forwards (`x-forwarded-host`, or `host=` in `forwarded`), if the proxy sends one, and otherwise `Host`. So either have the proxy forward the client's host, or list the name that the proxy sends.

A name is compared without regard to case. `'*.example.com'` covers `a.example.com` and `a.b.example.com` but not `example.com`, as in [`destinations`](network.md#destinations). The `development` profile lists `'localhost'`, `'127.0.0.1'`, and `'[::1]'` unless it writes its own.

**Refused** (E0703): a scheme, a port, a path, a `*` anywhere but a leading `*.`, and an empty entry.

- **Value:** A list of text, each a host name as a browser sends it in `Host`, without the port: a name (`'example.com'`), `*.` and a name for every subdomain of it (`'*.example.com'`), or an address (`'127.0.0.1'`, `'[::1]'`).
- **Default:** `[]`
- **Where:** `[http]` and `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[http]
hosts = ['example.com']
```

## trustedOrigins {#trustedOrigins}

Other sites whose pages may send this program requests that change something (a `POST` from a form there). Write each as the browser names it in `Origin`: `'https://admin.example.com'`, `'http://localhost:5173'`. Every other cross-origin request except a `GET`, `HEAD`, or `OPTIONS` is refused with 403. A profile's list adds to this one.

*Origin* is the web's word here. An origin says who may call you, and a [destination](network.md#destinations) says where you may call. A profile's list adds to the top-level one, as its destinations do: `[profiles.development.http] trustedOrigins = ['http://localhost:5173']` lets a development server's pages send such requests too.

- **Value:** A list of text, each a scheme, a host, and an optional port, as a browser writes it in `Origin`, with no wildcards and no path: `['https://admin.example.com']`.
- **Default:** `[]`
- **Where:** `[http]` and `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[http]
trustedOrigins = ['https://admin.example.com']
```

## blockedCidrs {#blockedCidrs}

Clients that the server answers with 403 Forbidden before the program sees them. Each entry is a CIDR: `'198.51.100.0/24'`, `'2001:db8:42::/64'`, or one address as `'203.0.113.7/32'`. The server reads each request's client as `request.clientAddress` is read, behind `trustedProxies`. A profile's list adds to this one.

The server logs the refusal, with the client, like its other refusals before `onRequest` ([*Blocked clients*](../request-lifecycle.md#blocked-clients)). A reload applies a change.

This list is for the addresses that a person decided to refuse. In a comment beside each one, you can say why and since when. If a block should end by itself, for example after too many failed sign-ins, use a rate limit in the program instead ([`@skate.ratelimit`](../../std/ratelimit.md)).

Each entry is read as [`Cidr.parse`](../../std/network.md#cidrs) reads one. **Refused** (E0703):

- **A bare address**, because an entry is a CIDR. Write one IPv4 address with `/32`, and one IPv6 address with `/128`. For a bare IPv6 address, the fix offers its `/64`, because a client is usually given the whole `/64` and can move to the next address at will.
- Anything else that isn't a CIDR (with the entry to write instead), or that has bits set past its length.
- An IPv4-mapped address (`::ffff:192.0.2.1`), which the server reads as IPv4.
- **`0.0.0.0/0` and `::/0`**, which would refuse everyone.
- A CIDR that holds a trusted proxy or this machine's loopback address (`127.0.0.1`, `::1`). It would refuse every client behind the proxy, or the proxy itself.

- **Value:** A list of text, each a CIDR: `'198.51.100.0/24'`, `'2001:db8:42::/64'`, or one address as `'203.0.113.7/32'` or `'2001:db8::7/128'`.
- **Default:** `[]`
- **Where:** `[http]` and `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[http]
blockedCidrs = ['198.51.100.0/24']
```

## trustedProxies {#trustedProxies}

The proxies in front of this server, such as nginx: addresses (`'127.0.0.1'`), CIDRs (`'10.0.0.0/8'`), or `'unix'` for whatever connects to the server's own Unix socket. When a request comes from one of them, the server reads its client from `forwardedHeader`, right to left, skipping the proxies, and its scheme is `scheme`. From any other peer (a peer is the machine that connected), the server ignores the header, because anyone can write it: the client is the peer, and over a Unix socket there is none. Needs `forwardedHeader` and `scheme`.

With [`forwardedHeader`](#forwardedHeader), this setting says which proxies may name the client, and in which header ([*The client's address*](../../std/http.md#client-address)). `trustedProxies`, `forwardedHeader`, and `scheme` are per profile only, because each deployment has its own proxies in front of the server. Under the top-level `[http]`, each is refused (E0704). A reload applies a change to any of them.

Skate refuses these, and gives the entry to write instead (E0703):

- anything that isn't an address, a CIDR, or `'unix'` (`localhost`, a port, brackets, `10.1.2.3/8` with bits past its length, `::ffff:10.0.0.1`);
- **`0.0.0.0/0` and `::/0`**, which would let anyone name the client.

It also refuses `trustedProxies` without `forwardedHeader` and `scheme`, or either of those without `trustedProxies` (E0768), and gives the line to add.

- **Value:** A list of text, each an address (`'127.0.0.1'`), a CIDR (`'10.0.0.0/8'`, `'fd00::/8'`), or `'unix'`.
- **Default:** `[]`
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```

## forwardedHeader {#forwardedHeader}

The header that the `trustedProxies` set to name the client: `'x-forwarded-for'` (nginx, HAProxy, most load balancers) or `'forwarded'` (RFC 7239's `for=`). The server reads only this one. If it trusted both, a client could send the one that the proxy doesn't overwrite. Required with `trustedProxies`, and has no default.

- **Value:** Text: `'x-forwarded-for'` or `'forwarded'`.
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```

## scheme {#scheme}

How clients reach the proxies in `trustedProxies`, `'https'` or `'http'`. A request through one of them has this scheme in `request.url`. The server reads no header for it, because nothing shows who wrote one. Without a trusted proxy, the scheme is the connection's. Required with `trustedProxies`, and has no default.

The server never reads `x-forwarded-proto` or `forwarded`'s `proto=`. A proxy passes a client's own `x-forwarded-proto` through unless it's told to replace it. If the proxy sent none, the site would look like `http`, which would break its links and the check of a request's origin. The deployment knows what its clients are told, as it does for [`hosts`](#hosts). You can't describe one proxy that serves both `http` and `https` to one app. Have the proxy redirect `http` to `https` instead.

- **Value:** Text: `'https'` or `'http'`.
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```
