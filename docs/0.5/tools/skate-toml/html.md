# [html]

- **`[html]`**: Which other sites a page may load scripts, stylesheets and frames from, for every profile.
- **`[profiles.<name>.html]`**: Which origins this profile's pages may also load from, added to the top-level `[html] resourceOrigins`.

**On this page:** [`resourceOrigins`](#resourceOrigins)

## resourceOrigins {#resourceOrigins}

Other sites a page may load scripts, stylesheets, frames and other resources from, each an `https` origin: `'https://cdn.example.com'`. `ResourceUrl.fromString` accepts an `https` URL on one, and a path on this site; a template's `<script src>` and the like take only a `ResourceUrl`. A profile's list adds to this one.

Each is an exact origin, a host and a port as a browser compares them, with no wildcards: a script from a site runs as this one, so each site a page loads from is named. Only `https` is accepted, since a page loading over `http` can be changed on the way. A profile's list adds to the top-level one: `[profiles.development.html] resourceOrigins = ['https://localhost:5173']` lets a development server's pages load from a local build server. What a page may load is on [`@skate.html`](../../std/html.md#resource-urls).

- **Value:** A list of text, each a scheme, a host and an optional port as a browser writes it in `Origin`, with no wildcards and no path: `['https://admin.example.com']`.
- **Default:** `[]`
- **Where:** `[html]` and `[profiles.<name>.html]`. Optional in a profile you declare.

```toml
[html]
resourceOrigins = ['https://admin.example.com']
```
