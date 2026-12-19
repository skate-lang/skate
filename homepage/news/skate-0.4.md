Skate 0.4 is available. This release has two main goals:

- **Improve security.** New limits control what a request can do and how
  much of the server it can use.
- **Extend the standard library, but keep it small.** This release adds
  three files: `@skate.ratelimit`, `@skate.xml`, and `@skate.diagnostics`.

## Security {#security}

- **Host names**: the server answers only the host names that you list.
- **Redirects**: `redirect` sends a visitor to another site only if you
  set `otherSite = true`.
- **Scripts and styles**: if a template gets the URL of a script or
  stylesheet from a value, the URL must be on your site or on an origin
  that you list.
- **Server limits**: new settings limit the number of open connections,
  the total size of request bodies, and how slowly a client can send one.
- **Malformed requests**: the server refuses them before your code runs.
- **Blocked addresses**: `blockedCidrs` refuses every request from the
  address ranges that you list.

## Standard library {#standard-library}

- **Rate limits**: `@skate.ratelimit` limits how often a client can do
  something, such as try to sign in. It keeps the counts in the server or
  in Redis.
- **XML**: `@skate.xml` adds `xml` templates for feeds and sitemaps. They
  escape values, as `html` templates do.
- **Startup checks**: with `@skate.diagnostics`, a library can find a
  mistake when the program loads. The error shows the line to change.
- **Files and folders**: `File` in `@skate.io` can read, write, copy,
  move, and remove files. It can also create, list, move, and remove
  folders. Your app can use only the paths that you grant.
- **Frontend builds**: `addFiles` serves a set of embedded files.
  `toHashedPath` gives a file a path that changes when its content
  changes, so a browser can keep the file.
- **Limits for one request**: `setLimits` gives a slow request more time
  or memory, up to a maximum that you set.

## Tools {#tools}

- **Faster checks**: editors and the development server now check the
  standard library only once. For a project with one file, a check takes
  about 2 ms. Before, it took about 25 ms.
- **Smaller builds**: Skate now compresses `.sk8r` files. A file is a
  third to a sixth of its old size.

## Upgrading from 0.3 {#upgrading}

First, [install 0.4](/install). Then run this command in each project:

```sh
skate check --write
```

The command moves the project to 0.4 and makes some of the changes for
you. It also reports most of the code that you must change. These are the
largest changes:

- **List your host names.** Add `hosts = ['example.com']` under `[http]`
  in `skate.toml`. Without this list, the server does not start in
  production.
- **If you use a proxy, set the scheme.** Add `scheme = 'https'` next to
  `trustedProxies`.
- **Finish each route table.** Add `.finish()` after the last route.
- **Assign the result of `sort`.** `items.sort()` now returns a new array
  and does not change `items`. Write `items = items.sort();`.
- **Build each `.sk8r` file again.** Run `skate build`.

`skate check` cannot find every change. For example, a redirect to another
site now stops the request with an error, unless you set
`otherSite = true`. Before you deploy, read *Needs doing by hand* in the
changelog.

## Everything that changed {#changelog}

[The changelog](https://github.com/skate-lang/skate/blob/v0.4.0/CHANGELOG.md)
lists every change and tells you what to do for each one.
