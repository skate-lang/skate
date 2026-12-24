# [network]

- **`[network]`**: Where the program may connect, for every profile: HTTP requests and databases over the network.
- **`[profiles.<name>.network]`**: Where this profile may also connect, such as a local mock in development. Added to the top-level `[network] destinations`.
- **`[scripts.<name>.network]`**: Where this script may also connect, added to `[network]` and the profile's own when it runs.

**On this page:** [`destinations`](#destinations)

## destinations {#destinations}

Where the program may connect, each a scheme, a host, and an optional port: `'https://api.stripe.com'`, `'http://localhost:4010'`, `'postgres://db.internal'`, `'redis://cache.internal'`. A leading `*.` allows every subdomain (`'https://*.amazonaws.com'`), and `'https://*'` allows any public HTTPS host (never a private address). With none, the program connects nowhere. A profile's list adds to this one.

This list applies to HTTP and databases alike. It was `[http] destinations`, which is now an error whose fix moves the line. `[http]` keeps [`trustedOrigins`](http.md#trustedOrigins). [*Network*](../permissions.md#network) says what the program sees when a destination isn't listed.

- **Value:** A list of text, each a scheme, a host, and an optional port: `['https://api.stripe.com', 'postgres://db.internal:5433']`.
- **Default:** `[]`
- **Where:** `[network]`, `[profiles.<name>.network]`, and `[scripts.<name>.network]`. Optional in a profile you declare.

```toml
[network]
destinations = ['https://api.stripe.com']
```
