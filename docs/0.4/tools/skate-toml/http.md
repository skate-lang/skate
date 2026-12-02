# [http]

- **`[http]`**: The host names the program answers to, and which other sites' pages may send it requests that change something, for every profile.
- **`[profiles.<name>.http]`**: The host names this profile also answers to and the origins it also trusts, added to the top-level `[http] hosts` and `trustedOrigins`, and the proxies in front of it.

**On this page:** [`hosts`](#hosts) · [`trustedOrigins`](#trustedOrigins) · [`trustedProxies`](#trustedProxies) · [`forwardedHeader`](#forwardedHeader)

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

## trustedProxies {#trustedProxies}

The proxies in front of this server, such as nginx: addresses (`'127.0.0.1'`), ranges (`'10.0.0.0/8'`), or `'unix'` for whatever connects to the server's own Unix socket. A request from one of them has its client read from `forwardedHeader`, right to left, skipping the proxies, and its scheme from `x-forwarded-proto` (or `proto=`). From any other peer the headers are ignored, since anyone can write them: the client is the peer, and none over a Unix socket. Needs `forwardedHeader`.

With [`forwardedHeader`](#forwardedHeader), it says which proxies may name the client, and in which header ([*The client's address*](../../std/http.md#client-address)). Both are per profile only, because the proxies in front of a server are a deployment's: written under the top-level `[http]`, each is refused (E0704). A reload applies a change to either.

`skate.toml` refuses, with the entry to write instead, anything that isn't an address, a range or `'unix'` (`localhost`, a port, brackets, `10.1.2.3/8` with bits past its length, `::ffff:10.0.0.1`), and **`0.0.0.0/0` and `::/0`**, which would let anyone name the client (E0703); and either setting without the other (E0768), with the line to add.

- **Value:** A list of text, each an address (`'127.0.0.1'`), a range (`'10.0.0.0/8'`, `'fd00::/8'`) or `'unix'`.
- **Default:** `[]`
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
```

## forwardedHeader {#forwardedHeader}

The header `trustedProxies` set to name the client: `'x-forwarded-for'` (nginx, HAProxy, most load balancers) or `'forwarded'` (RFC 7239's `for=`). Only this one is read, since trusting both would let a client send the one the proxy doesn't overwrite. Required with `trustedProxies`, and has no default.

- **Value:** Text: `'x-forwarded-for'` or `'forwarded'`.
- **Where:** `[profiles.<name>.http]`. Optional in a profile you declare.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
```
