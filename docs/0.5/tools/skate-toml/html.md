# [html]

- **`[html]`**: Which other sites a page may load scripts, stylesheets, and frames from, for every profile.
- **`[profiles.<name>.html]`**: Which origins this profile's pages may also load from, added to the top-level `[html] resourceOrigins`.

**On this page:** [`resourceOrigins`](#resourceOrigins)

## resourceOrigins {#resourceOrigins}

Other sites a page may load scripts, stylesheets, frames, and other resources from, each an `https` origin: `'https://cdn.example.com'`. `ResourceUrl.fromString` accepts an `https` URL on one of them, and a path on this site. A template's `<script src>` and the like take only a `ResourceUrl`. A profile's list adds to this one.

Each entry is an exact origin, a host and a port as a browser compares them, with no wildcards. A script from another site runs as if it were this site's own, so you must name each site that a page loads from. Only `https` is accepted, because someone on the way can change a page's resources that load over `http`. A profile's list adds to the top-level one: `[profiles.development.html] resourceOrigins = ['https://localhost:5173']` lets a development server's pages load from a local build server. [`@skate.html`](../../std/html.md#resource-urls) says what a page may load.

- **Value:** A list of text, each a scheme, a host, and an optional port, as a browser writes it in `Origin`, with no wildcards and no path: `['https://admin.example.com']`.
- **Default:** `[]`
- **Where:** `[html]` and `[profiles.<name>.html]`. Optional in a profile you declare.

```toml
[html]
resourceOrigins = ['https://admin.example.com']
```
