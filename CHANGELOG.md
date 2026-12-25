# Changelog

This file lists what each version of Skate changed that a project may
need to act on. Before 1.0, each minor version may change the language,
so a project runs only on the minor version its `skate.toml` names
(`skate = '0.6'`). `skate check --write` moves a project to the Skate
you're running, and then reports the code that you must change. This
file says what the command can't do for you.

## 0.6 (unreleased)

Nothing yet.

## 0.5 (2026-12-25)

- **Skate's messages have simpler wording**: errors, warnings, help, and
  the server's log. The error codes and the JSON format are unchanged. If
  a script or a test matches the text of a message, check it.
- **`decrypt`'s parameter `sealed` is now `encrypted`**, in
  `@skate.crypto`. If you pass it by name, change
  `key.decrypt(sealed = …)` to `key.decrypt(encrypted = …)`.
- **`addStep` is now `addMiddleware`**, on `Routes` in `@skate.http`, and
  its parameter `step` is now `middleware`. A route that `router.routes`
  lists has `middleware`, not `steps`. Rename both in your code.
- **Two settings in `skate.toml` have new names**, in camelCase as the
  others are: `log.minimum_level` is now `log.minimumLevel`, and
  `server.shutdown_timeout` is now `server.shutdownTimeout`. The old
  names are refused (E0701), and `skate check --write` renames them.
- **A `.sk8r` holds the program's source, and runs on any patch of the
  Skate that built it**, such as a file from 0.5.0 on 0.5.1. Skate
  compiles it when it starts, with its own standard library, so a patch
  release's fixes reach the program with no new build.
  - Build each `.sk8r` again: this version refuses one from 0.4.
  - Anyone who has the file can read the source.
  - A start takes longer: about 70 ms for a small program, where it took
    4 ms, and about half a second for 20,000 lines.
  - `--emit bytecode` is now `--emit bundle`, and is still the default.
  - `skate check app.sk8r --format json`: `summary` begins `built by
    Skate`, not `bytecode from Skate`.
- **The documentation JSON calls a union's member `member`**, not
  `alternative`, and its `schemaVersion` is 3.
- **The documentation page *What a program may reach*** moved from
  `tools/grants` to `tools/permissions`. The page *Concurrency (later)*
  is now an entry in *Planned features*.

## 0.4.1 (2026-12-24)

Nothing to do by hand: 0.4.1 fixes two bugs in 0.4.0 and adds packages.

- **Packages for Linux**, on the release's GitHub page: a `.deb` for
  Debian 13 and Ubuntu 26.04, and an `.rpm` for RHEL 10 and its
  rebuilds, each for x86_64 and arm64.
- **The server stops as soon as its last connection closes.** It could
  miss that moment and wait for the whole `shutdown_timeout` before it
  stopped, and then warn that 0 connections were still open.
- **A WebSocket's or event stream's `onOpen` never sees what the
  request that opened it made**, such as a `ConnectionGroups` put in
  the context. The request now ends before the server holds the
  connection. If `onOpen` started on another worker before the request
  ended, it could still find those values, where it should get an
  error; the request's locks and files are also given back first.

## 0.4 (2026-12-23)

### Needs doing by hand

- **Building Skate needs Rust 1.89 or newer**, where 1.85 was enough:
  the SQLite library with the fix below needs it. `rustup update`
  installs it.
- **Pages join with a page between them** (E0670): an `Html[]`'s
  `join` takes an `html` template, `` items.join(html`<hr />`) ``,
  where it used to take a `string` and put it in the page unescaped,
  so a value there could become markup. Write the separator as an
  `html` template, showing a value in an interpolation there, where
  it's escaped. Items that need nothing between them go in an
  interpolation as they are, `` html`<ul>{items}</ul>` ``.
- **A script's top level needs no grant** (E0783): a top-level
  constant in a file only declared scripts import may not open a
  file or configure a database, `Command`, `HttpClient` or `Redis`,
  directly or through your own functions. Every command that loads
  the project computes it with the program's grants, so one that
  needed `[scripts.<name>.*]` ran under `skate run` and stopped
  `skate serve` and `skate test` from starting. Move the declaration
  into `main`, where the script's grants apply.
- **`SessionStore.create`'s `backend` is a `SessionBackend` or
  `null`**: a `Database` or a `Redis` is made one by a call,
  `SessionBackend.fromDatabase(db)` or `SessionBackend.fromRedis(cache)`,
  where it used to be passed as it was (E0304 until it is). The
  `DatabaseBackend` and `RedisBackend` types are no longer exported:
  write `SessionBackend.fromDatabase(db)` for `DatabaseBackend({ db })`,
  and type a field holding one as `SessionBackend`. **Sessions on Redis
  no longer announce ended sessions by themselves**: give the store
  the channel, as on Postgres, `endedChannel = try
  Channel.configure(cache, 'skate:session-ended')`, or connections on
  other servers close only at their next check.
- **A route table is finished before it dispatches: `routes.finish()`
  makes a `Router`, the only value with `dispatch`.** This breaks every
  app that calls `dispatch` on a `Routes`: add `.finish()` to the end of
  the table, `constant pages = Routes.create(Context)
  .add(…).add(…).finish();`, and write `Router<Context>` where a
  function takes the table to dispatch. A `Routes` used where a `Router`
  is needed (E0304), or dispatched (E0325), is refused with `.finish()`
  as the fix. A group given to `addRoutes` stays a `Routes`: only the
  table that holds it is finished.
- **Two routes that conflict are found by `finish`, as the program
  loads, in every table**, written out, built in a loop or from
  groups, and all of them at once: E0692, naming both routes and the
  lines that added them, shown by `skate serve` (at start, on a reload,
  and on the development error page), `skate test` and `skate run` as
  `skate check`'s errors are. `skate check` no longer reports it: it
  read a table from its code, which it could do only for some tables,
  and passed the rest without a word. A table that conflicts used to
  fail the load with a panic naming the first conflict only, or, for a
  table the checker could read, fail the check. Each route is pointed
  at by the `add` that added it.
- **`Routes` and `Router` have no fields a program can read or build**
  (`methods`, `routes`, `handlers`, `origins`, `wrap` were public). A
  table copied with its handlers taken away, `Routes({ ...pages,
  handlers: [] })`, type-checked and crashed inside `dispatch` on the
  first request; a handler taken out, `pages.handlers[0](…)`, panicked
  when called. Both are refused when the program is checked now
  (E0427, E0325). Build a table with `Routes.create` and its `add`
  functions, and dispatch it.

- **`items.sort()` gives the sorted items as a new array and leaves
  `items` as it was**, as every array function but `push`, `pop`,
  `shift`, `insert` and `remove` does; it no longer needs a `mutable`
  binding. So `items.sort();` on its own line now changes nothing:
  write `items = items.sort();`, or `constant sorted = items.sort();`
  for a binding that wasn't `mutable` only to be sorted. Each one left
  is a warning (L0003) whose fix is that line. It costs no copy when
  nothing else holds the array. L0003 also now finds a dropped call
  that leaves an argument to its default, which it used to miss, and
  `toSorted` and `sorted` get `sort` as their fix.
- **A binding with no annotation keeps its value's type; only a
  literal's widens.** `constant order = a.compare(b)` is an `Ordering`,
  where it was a `string`, so it can be returned as an `Ordering` and
  tested against `'equal'` with no annotation. A record literal's
  fields do the same. `mutable label = 'none'` is still a `string`. A
  `mutable` that took a call's literal union and is later given text
  outside it (`mutable order = a.compare(b); order = 'unknown';`) is
  now refused (E0304), with the fix to annotate it:
  `mutable order: string = a.compare(b);`.
- **`OpenError` and `RemoveError` are one type, `FileError`**, which
  every `@skate.io` function that works on a path returns: opening,
  reading whole, listing and removing. It has the same `path`,
  `problem` and `reason`, and its message says what was being done
  (``couldn't list `notes`: …``). An old name, imported or used, is
  refused (E0202, E0206) with `FileError` as the fix, which `skate
  check --write` applies. By hand: a `match` with an arm for each old
  type now has two `FileError` arms, so keep one. Only `@skate.io`
  makes a `FileError`, so one built by hand (`OpenError({ path,
  problem, reason })`) has to go.
- **A `.sk8r` is compressed with zstd**, always, so it's a third to a
  sixth of its old size (the docs site's 1.8 MB is 280 KB, hello's
  100 KB is 33 KB); building takes a little longer (0.15 s for the
  docs site), and starting no longer. Its header isn't compressed, so
  a file from another build still names the version that wrote it.
  **Run `skate build` again for every `.sk8r`**: one built before is
  refused, with that fix. A program over 256 MB once built isn't
  written unless `[project] buildSize` allows more (below), and a file
  that would unpack past what it was built with is refused as damaged.
- **A response can't set the headers the server writes itself**:
  `content-length`, `transfer-encoding`, `trailer`, `connection`,
  `keep-alive`, `proxy-connection` and `te`. `setHeader` and
  `addHeader` panic naming the header, and the server answers 500 for
  one set another way, logging why. A `content-length` the app set
  was sent as it was with the whole body after it, so on a kept-alive
  connection, or through a proxy, the rest of the body was read as the
  next response. Remove the call: the server frames every body itself.
- **A header name or value the server couldn't send panics where it's
  set**, naming the header and the character: a name that isn't
  letters, digits and `-` (or HTTP's other token characters), or a
  value holding a control character other than tab, in `setHeader`,
  `addHeader`, `Headers({ … })` and `setBody`'s content type. A
  `redirect` URL refuses every control character, not only a line
  break, and `setCookie` refuses one in the path or domain. Such a
  header used to make the response a bare 500 with nothing in the
  log. Text from a request that goes in a header is encoded first,
  with `Url.encodeComponent`.
- **An interpolation after a `/` in an HTML template's URL holds one
  path segment: a `/` in its value is percent-encoded** (`a/b` is
  `a%2Fb`). It was kept, so `src="/{path}"` given `/evil.example/x.js`
  loaded `//evil.example/x.js`, a script from another site, and
  `href="/users/{name}"` given `../admin` led to `/admin`. A URL of
  several segments goes in an interpolation that is the whole value
  instead: `href="{path}"`, where its scheme is checked.
- **An interpolation that starts the URL of something a page loads as
  its own takes a `ResourceUrl`, not a `string`** (E0659): `<script
  src>`, `<link href>`, `<base href>`, `<iframe src>`, `<object data>`
  and `<embed src>`. A `<link>` whose `rel` only names an address
  (`canonical`, `alternate`, `prev`, `next`, `author`, `license` or
  `me`, in lowercase) is a link instead, and its `href` takes a `string`
  as `<a href>` does; any other `rel`, or none, loads.
  `ResourceUrl.fromString(url)`, from `@skate.html`, makes one from a
  path on this site or an `https` URL whose origin `skate.toml` lists in
  the new `[html] resourceOrigins` (a profile's `[profiles.<name>.html]
  resourceOrigins` adds to it), and fails with a `RefusedUrl` saying why
  otherwise. The scheme check passed `https://evil.example/x.js`, a
  script from another site running as this one. Make the `ResourceUrl`
  where the URL is chosen and pass it to the template; list a CDN's
  origin under `[html]`. A URL written in the template, or an
  interpolation after a fixed part (`src="/js/{name}.js"`), needs
  nothing. `Page.create(favicon)`, `addStylesheet` and `addScript` still
  take text, and panic on a URL a `ResourceUrl` can't be.
- **An interpolation at the start of an SVG `<script href>` or `<script
  xlink:href>` takes a `ResourceUrl`** (E0659), as `<script src>` does:
  SVG loads the script from either, so a `string` there could run
  another site's script as this one's. Other SVG `href`s (`<a>`,
  `<image>`, `<use>`) still take a `string`. Pass
  `ResourceUrl.fromString(url)` where a `string` was.
- **`redirect` stays on this site unless `otherSite = true`**: a URL
  with a scheme, or starting `//` or `/\`, panics without it, naming
  the URL. Even with it, only `http:` and `https:` URLs are sent:
  `javascript:`, `data:` and the rest always panic. A `?next=` from a
  request could send visitors anywhere (an open redirect). Add
  `otherSite = true` where another site is meant, and check a URL from
  a request first, as `redirect`'s docs show.
- **`Route.fill` panics on a value whose link wouldn't lead back to
  its route**: `''`, `.` or `..` for a parameter or an item of a
  repeated one, and an empty array for `:name+`, naming the route, the
  parameter and the value. `..` gave `/names/..`, which a browser reads
  as `/`, and `''` a path no route matched. `Request.create`'s `params`
  are filled the same way. Check such a value where it's chosen (a
  user name at sign-up) so it never reaches a link.
- **`setBody` sandboxes a body a browser would run as a page**: with
  `text/html`, `application/xhtml+xml`, `image/svg+xml`,
  `application/xml`, `text/xml` or any `…+xml` type, the response
  carries `Content-Security-Policy: sandbox`, so its script doesn't
  run. An upload sent back with the type its visitor claimed (an SVG
  holding a script) ran as the site. A page the program makes goes
  through `setHtml` instead, and the development server says so the
  first time `text/html` goes through `setBody`; `setFile` sends an
  embedded file unsandboxed, as before.
- **`renderMarkdown`'s defaults are safe for text a visitor wrote**: a
  heading's `{#id}` writes no id unless the page gives the text a
  prefix, `idPrefix = 'post-7-'` (`post-7-install`, a link in the text
  to `#install` going there too), and a link to another site gets
  `rel="nofollow ugc"` unless `linkRel` says otherwise.
  `listHeadings` takes the same `idPrefix`, and `linkHeadings = true`
  without one panics. A visitor's ids could take the page's own, and
  a comment's links carried the site's endorsement. For the site's
  own text, keep its ids and links as they were with `idPrefix = '',
  linkRel = ''`. An image whose URL starts with two of `/` and `\`
  (`//host/cat.png`) is now shown as its description, as one from
  `http:` is; it passed as a relative URL.
- **A folder in `[files]` doesn't reach a name in it starting with
  `.`**: `'public/'` no longer lets the program read, write, inspect
  or list `public/.env` or `public/.git/config`, and `File.list`
  leaves such names out. A path built from a request (`public/{name}`)
  could read a secret deployed by accident. Name what the program
  should reach in an entry of its own, `'public/.well-known/'` or
  `'public/.env'`: the `FileError`'s reason gives the line, and
  `skate check` finds a path written in the code (E0719). A Postgres
  unix socket (`.s.PGSQL.5432`) needs its file listed, not its folder.
- **`request.cookies` leaves out a name whose first value doesn't
  decode**, where a later cookie of the same name took its place (a
  subdomain can set one for its parent), and a name `setCookie`
  couldn't write (`a b`). `setCookie` panics on a `Set-Cookie` line
  over 4096 bytes, as much as a browser keeps, and on `__Host-` or
  `__Secure-` in other capitals (`__host-`), which browsers don't all
  hold to the prefix's rules. Keep a short value in a cookie, such as
  an id. `Url.decodeComponent` refuses `%+f`, which it read as a byte.
- **`checkOrigin`, and a WebSocket's handshake, compare `Origin`'s
  scheme too** when a browser sends no `Sec-Fetch-Site`: it must be
  the request's own scheme, host and port (`request.url.destination`),
  where the host and port were enough, so a page on
  `http://example.com` could post to `https://example.com`. Behind a
  proxy that ends TLS, trust the proxy (`trustedProxies`, with
  `scheme = 'https'`) so the request is `https`.
- **Behind a trusted proxy, the profile says the scheme:
  `[profiles.<name>.http] scheme = 'https'` (or `'http'`) is required
  beside `trustedProxies`**, as `forwardedHeader` is (E0768, with the
  line to add), and `x-forwarded-proto` and `forwarded`'s `proto=` are
  no longer read. Add the line to every profile that trusts a proxy:
  a project that doesn't is refused. A request through the proxy has
  that scheme whatever header it carries; one from anywhere else has
  the connection's, `http`. A proxy no longer needs
  `proxy_set_header X-Forwarded-Proto $scheme;`: nothing shows whether
  the proxy or the client wrote the header, and a site whose proxy
  sent none looked like `http`. `scheme` at the top-level `[http]` is
  refused (E0704). One proxy serving both schemes to one app can't be
  described: have it redirect `http` to `https`.
- **An `integer` in a query has one spelling, as in a path**:
  `query.decode` refuses `?page=007`, `1e2`, `3.0`, `-0` and `+3` for
  an `integer` field (400, naming the parameter), where it read them
  all as numbers. A link that writes such a number writes it plainly.

- **`skate serve` answers only the host names `[http] hosts` lists**,
  and refuses to start `production`, or a profile you declare, that
  lists none (E0779). Any other `Host` is answered 421 before
  `onRequest`, and logged. Add the names your site is reached by:
  `[http] hosts = ['example.com', 'www.example.com']` (`*.example.com`
  for every subdomain). `development` lists `localhost`, `127.0.0.1`
  and `[::1]` until it writes its own. `request.url` was built from
  whatever `Host` the client sent, so a link mailed from it could
  point anywhere. Behind a trusted proxy the host checked, and the one
  `request.url` is built from, is the proxy's `x-forwarded-host` (or
  `forwarded`'s `host=`) when it sends one.
- **A profile you declare sets four more settings** (E0705 lists
  them): `server.connections = { maximum = 1024, stall = '30s' }`,
  `limits.bodies = '256MB'` and `limits.minimumUploadPerSecond =
  '8KB'`, the built-in profiles' defaults.
- **`skate serve` refuses a `limits.body` over `limits.memory` or
  over `limits.bodies`** (E0780), naming both settings: a request's
  body now counts under its memory, so such a body could never be
  served. Lower `body`, or raise the other.
- **A request that isn't well formed is answered 400 before
  `onRequest`**, logged with why, where the app used to see a guess at
  it: a broken percent-escape (`%zz`, a lone `%`), `%00` or bytes that
  aren't UTF-8 once decoded, in the path or the query (`/a%FFb` and
  `/a%EF%BF%BDb` were one path); a header value that isn't UTF-8; no
  `Host`, two, or one that isn't a host and a port from 1 to 65535;
  and a target that isn't a path (a full URL, a host and port, or `*`
  for any method but `OPTIONS`). `[::1]:8080` is now read as the host
  `[::1]` and the port 8080, where the port was 80.
- **A body's arrival no longer counts against `limits.time`**: a body
  is refused (408, the connection closed) only when, past its first
  30 seconds, it has arrived slower than `limits.minimumUploadPerSecond`
  on average. A client that relied on `limits.time` cutting a slow
  upload short now has about 17 minutes for an 8MB body at the
  defaults.
- **A route's handler gets its values from the request its steps hand
  on**, matched against its route, where it used to get the values its
  route matched before any step ran. A step that changes only the
  headers or the body changes nothing; one that hands on another path
  its route takes gives the handler that path's values; and one that
  hands on a path its route doesn't match now panics, naming the route
  and the path, where the handler used to run with the old values.
  Answer another path with `response.redirect` instead.

### Moved for you by `skate check --write`

- **An `html` template has one spelling for its markup**, as XML
  would: every attribute value is quoted, `class="card"` (an unquoted
  one, `class=card`, is now E0632; a boolean attribute written bare,
  `<input disabled />`, stays); names are lowercase and match exactly,
  `<div>`, `onclick` (E0626 for `<dIv>`, `</Div>` or `onClick`), except
  SVG's and MathML's mixed-case names, written as those specs spell
  them on their own elements, `viewBox`, `clipPath`, `definitionURL`;
  and the only named character references are XML's five, `&amp;`,
  `&lt;`, `&gt;`, `&quot;` and `&apos;`, so `&mdash;` is now E0619:
  write `—` itself, or a numeric reference, `&#160;`, for a character
  that's invisible. `skate check --write` makes each change. A page
  keeps its markup as written, so a test that looks for the old
  spelling in a page must be changed by hand.

### Other changes

- **SQLite is 3.55.0**, which fixes a vulnerability (CVE-2026-119375):
  opening a database file someone else prepared, with its `-wal` file,
  could show a query bytes from the program's memory.
- **Text in a SQLite column that isn't UTF-8 is a `QueryError`** naming
  the column and how to read its bytes. It stopped the request, script,
  or test as a bug in Skate.
- **A save the development server's watcher had no notification for
  is picked up.** macOS drops file notifications without a word while
  the disk is busy, as it is during a large build, and the save was
  never rebuilt for. The watcher now also checks each watched file's
  size and modification time every second, and looks at the files
  when one has changed.
- **`skate keys --format json` is refused** (exit status 2), where
  it printed the key as text as if the flag weren't there: a script
  asking for JSON is told, rather than handed a PEM. Leave the flag
  out; the key is text either way.
- **An error at a value in the wrong place in an `html`, `xml` or
  `sql` template names what you wrote**: "the interpolation
  `{user.id}` can't be inside `<script>`", or "the placeholder
  `{$userId}`" for a placeholder, where both were "an interpolation".
  The help is written for that kind, with your own names: a
  placeholder's `data-*` attribute is named after it,
  `data-user-id="{$userId}"`, and a placeholder that would choose a tag
  is filled with the whole element instead. A placeholder that is a
  whole `'…'` SQL text now gets the fix that removes the quotes, as an
  interpolation does.
- **`@skate.xml`: an `xml` template label**, `` xml`<loc>{url}</loc>` ``,
  for Atom feeds, sitemaps, and XML request bodies. It's written as
  `html` is, read by the same parser with XML's grammar: an `Xml` is
  well-formed whatever its interpolations hold, a value is escaped by
  where it sits (with a carriage return, and in an attribute a tab and
  a line feed, as references, and a character XML can't hold as
  U+FFFD), and fragments combine with `+`, `Xml[]`, and placeholders.
  `feed.toBytes()` checks the whole document (one root element, every
  namespace prefix declared, XML's own namespace under no prefix but
  `xml`) and gives it in UTF-8 after the XML declaration, or an
  `InvalidDocument` saying what to change: send it with
  `` response.setBody(try feed.toBytes(), 'application/atom+xml') ``.
  A literal refuses what XML can't hold, with new codes for a bare `&`
  (E0607), `]]>` in text (E0608), a `<!DOCTYPE>` (E0609), an XML
  declaration (E0610), an interpolation in `xmlns` (E0611), an
  attribute without a value (E0612), and a character XML can't hold
  (E0613); the rules it shares with `html` give `html`'s codes.
- **`Html` where a `string` is wanted (E0304) says how to show it**:
  a text template's interpolation writes its markup as text,
  `` `{page}` ``, as the docs now say too, where they said there was
  no conversion. A `string` where `Html` is wanted says how to put it
  in an `html` template, where it's escaped.
- **`file.toHashedPath(prefix = '/')` gives an embedded file a path
  with its hash in it**, `/site.eac0e790573f.css`, which changes
  whenever its bytes do, so a browser can keep it for good:
  `` .addFile(`{css.toHashedPath()}`, css, immutable = true) `` in the
  routes and `` page.addStylesheet(`{css.toHashedPath()}`) `` in the
  page. It's a `ResourceUrl`, so a template's `<link href>` takes it
  as it is. A prefix that isn't folders between `/`s (E0784), or a
  file whose name a path would have to escape (E0785), is refused.
- **A template's `{expr}` is called an interpolation**, in the docs,
  the diagnostics and `skate explain`, where it was a hole; `{$name}`
  is still a placeholder. The tree-sitter grammar's `template_hole`
  node is `template_interpolation`, so a highlight or injection query
  of your own that names the old node needs the new name.
- **`query.decode` reads at most 1,000 fields unless given
  `maxFields`**, as `decodeForm` does, so a filter form sent with
  `method="get"` follows the rule the same form posted does. A query
  with more is an `InvalidQuery` (400) naming `maxFields`; one that
  needs more raises it,
  `request.url.query.decode(Filters, maxFields = 5000)`. `maxFields` is
  the last parameter, after `rules`. The server doesn't count a query's
  parameters: a request with many reaches the app, whose
  `request.url.query` holds every one.
- **A server keeps one idle Postgres connection per worker**, up to
  `workers.maximum`, where it kept 16 whatever the workers: a server
  with more than 16 workers no longer closes and reopens connections
  under load. An idle connection is closed after five minutes (it was
  kept until a request found it ten minutes old), and one Postgres
  closed while it sat idle is replaced before the request's first
  statement, where the request used to fail with "connection closed".
  `@skate.sql`'s page says how to keep workers × servers under
  `max_connections`, and what PgBouncer in transaction mode breaks.
- **A Postgres connection is reset as it goes back to the pool**: what
  one request left on its session no longer reaches a later request
  that gets the same connection. Any open transaction is rolled back;
  the user and role go back to the ones it connected as; every setting
  a plain `SET` changed (`search_path`, `TimeZone`) is put back; and
  `LISTEN`, session advisory locks, temporary tables, cursors declared
  `WITH HOLD` and the sequence values `currval` and `lastval` return
  are undone, in one round trip. It's `DISCARD ALL` except that the
  statements prepared on the connection stay, and one whose reset
  fails is closed instead of pooled.
- **A picture's side may be 65,535 pixels, where it was 32,767**, the
  most a JPEG can hold, so a panorama up to that long is limited by
  `maxPixels` alone: `Image.parse(data, maxPixels = 40_000_000)` reads
  one 20,000 by 2,000. `resize` makes a side up to 65,535 too, and panics past it.
- **A request changes its own time and memory limits with
  `setLimits`**, from `@skate.process`:
  `setLimits(time = Duration.fromMinutes(2), memory = 512_000_000)`
  for a report that needs them, while every other request keeps the
  profile's default; a step does it for a group of routes. `[limits]
  time` and `memory` take a table, `time = { default = '30s', maximum
  = '2m' }`, and a request may raise its own as far as `maximum`;
  one value, as before, is both, so nothing changes for a project
  that writes one. Lowering is always allowed, the clock isn't
  restarted, asking past `maximum` panics with the line to write, and
  asking for more time while holding a `Lock` panics. Timers, tests
  and scripts call it too, held to the profile's `maximum`. A request
  stopped by its time or memory limit is logged with how to give it
  more. E0780 checks `body` against `memory`'s `default`, and the
  server gives up on a stuck worker after `time`'s `maximum`.
- **Computing the top-level values may take what `[limits] shared`
  allows**, or 512MB if that's more: it was a fixed 512MB, so a
  `shared` raised past it couldn't be used. A load stopped by its
  memory limit names `shared`.
- **TLS connections offer post-quantum key exchange first**: the HTTP
  client, PostgreSQL and Redis offer the hybrid X25519MLKEM768
  (ML-KEM-768 with X25519) ahead of classical groups, where it used to
  come last and most servers settled on X25519. A server without it
  still connects in one round trip. PostgreSQL accepts it once
  `ssl_groups` lists it (see `@skate.sql`).
- **A variable passed to a function inside an index, an operator or an
  assignment's key keeps its value for the rest of it**:
  `xs[xs.length - 1]`, `xs[xs.findIndex(…) ?? 0]`, `s + shout(s)`,
  `total = total + step(total)` and `slots[i] = label(i)` read the
  variable as `null` when nothing after the expression read it again,
  so `xs[xs.length - 1] ?? 'none'` gave `'none'`, `s + shout(s)` lost
  `s` and the assignment wrote to the wrong slot. The compiler moved the
  value into the call as if that were its last use, though the index,
  operator or store reads it afterwards.
- **A path only a script's table grants is refused saying so**: when
  the program opens a file, lists or creates a folder, makes a
  temporary folder or starts a command where only
  `[scripts.<name>.files]` grants it, the refusal says that grant applies
  only to `skate run <name>`, from its `main` on, and to add the path
  to `[files]` or make the call from `main`, where it used to say to
  add a `[files]` section the file already had.
- **`RouteIndex`, the lookup under `Routes`, for writing a router of
  your own**: `RouteIndex.create(Value)`, `index.add(method, route,
  value, location)`, `index.finish()`, which refuses two routes that
  conflict as the program loads (E0692, pointing at the lines the
  router's `add` was given and any `related` lines beside them, with
  no note about `Routes`' groups), and `matcher.find(request)`, which gives
  the value of the most specific route that takes the request or fails
  with `NotFound` or `MethodNotAllowed`. A handler gets its typed
  values from `route.match(request)`, which reuses what `find` just
  decoded. `Routes` is now written in Skate over it, so a router of
  your own follows the same rules at the same speed.
- **`finish` checks a large route table in milliseconds**: it compares
  only the routes a path could reach both of, segment by segment, where
  it compared every pair, and no longer compiles each route's regular
  expression to do it, so a table of 1,000 routes finishes in about
  4 ms instead of 0.4 s, and 1,000 embedded files in about 3 ms
  instead of 0.2 s.
- **Routing is faster**: a route whose segments are literals and whole
  `string` or `integer` parameters has its values read straight from
  the path, with no regular expression, so a typed hit takes about a
  fifth less time and half the allocations, and a regular expression is
  compiled only for a route that needs one, so a table's first request
  on each worker thread builds its index in about 2.5 ms at 500 routes
  instead of 12 ms.
- **A union is shown in the order your code wrote it**, in messages,
  hover and the docs: `Result<string, NotFound | SimpleError>` used to
  be shown as `Result<string, SimpleError | NotFound>`, the standard
  library's types always first. A union the checker works out keeps the
  order of the one it came from, and two branches joined show the
  first branch's members first. The order still doesn't change the
  type.
- **`routes.addFiles(prefix, files, folder)` serves a set of embedded
  files, one exact `GET` route per file**, for a frontend build's
  output: `.addFiles('/assets', embedFiles('dist/assets/**'),
  'dist/assets', immutable = true)` serves `dist/assets/app.3f9a1c.js`
  at `/assets/app.3f9a1c.js`, as `addFile` would. It's written in
  Skate over `addFile`, so `finish` checks its routes for conflicts
  like any other (E0692). `files` is any array of embedded files;
  `contentTypes = Map({ glb: 'model/gltf-binary' })` gives types by
  extension, in lower case without the dot (a key that can't be one,
  `GLB` or `.glb`, is refused). A prefix or folder written in quotes is checked by
  `skate check` (E0765, and the new E0781); the rest as the table is
  built, every problem at once: files outside `folder` (E0781), names
  a route can't hold as written (the new E0782), and extensions with
  no type (E0693). The new guide *Serve a frontend build* puts it
  together with Vite, whose manifest has to be written outside
  `dist/.vite/` to be embedded.
- **A database's JSON column is parsed checking the request's memory
  limit as it grows**, as a request's body is: 8MB of `[1,1,…]`, whose
  tree is many times its text, held about 516MB under a 128MB limit
  before the request stopped, and now stops near the limit.
- **Rate limits, in the new `@skate.ratelimit`**:
  `RateLimiter.create(name, limit, window)` makes a limiter, and
  `limiter.count(key)` records an attempt, failing with `RateLimited`
  (a 429 whose `Retry-After` is what's left of the window) once the key
  has had more than `limit` in its window; `check(key)` fails exactly
  when the next `count` would, without counting, and `reset(key)`
  forgets a key. A window starts at a key's first count. The counts are
  this process's by default, shared by its workers, kept across a
  reload, at most `capacity` keys (100,000) with the one nearest its
  window's end forgotten past that; `backend =
  RateBackend.fromRedis(cache)` counts on a Redis server instead, and a
  `RateBackend` of your own is a record of `count`, `read` and `reset`.
  Keys are hashed before they're kept. The file's docs have the
  recipes for limiting sign-in attempts and for marking an address as
  bad.
- **`TemporaryError` in `@skate.http`, an `HttpError` the client may
  send again later**: its `retryAfter` is how long to wait, and
  `response.answer` writes it as `Retry-After`, in whole seconds
  rounded up, in the text and the JSON format, as it writes `allow`
  for a 405. `SessionBusy` is one now, waiting its store's `lockWait`;
  it gains a `retryAfter` field, so a program that builds one writes
  `SessionBusy({ retryAfter: … })`.
- **A control character in a request's path or query is answered 400**
  before `onRequest`, logged with why: in the path, any that `%01` to
  `%1F` or `%7F` decodes to, and in a query name or value, any but tab,
  line feed and carriage return (`%09`, `%0A`, `%0D`), which a form's
  text may hold. Only `%00` was refused.
- **`[http] blockedCidrs` refuses clients before the program sees
  them**: each request whose client, read behind `trustedProxies` as
  `request.clientAddress` is, is in a listed CIDR is answered 403 and
  logged, before `onRequest`. A profile's list adds to the top-level
  one, and a reload applies a change. Each entry is a CIDR, read as
  `Cidr.parse` reads one: a bare address is refused (E0703), one IPv4
  address being written `/32`, and a bare IPv6 one offered its `/64`,
  since a client is usually given the whole `/64` (one address is
  `/128`). `0.0.0.0/0`, `::/0` and a CIDR holding a trusted proxy or
  loopback are refused too.
- **IP ranges, `Cidr` in `@skate.network`**: `Cidr.parse('198.51.100.0/24')`
  reads a range strictly (bits past the prefix, a bare address, a
  prefix too long for the family or with a leading zero are refused,
  each with what to write), `Cidr.fromAddress(address)` gives the
  range an address is in (the address alone for IPv4, its `/64` for
  IPv6), `cidr.contains(address)` says whether an address is in it,
  and `cidr.containsCidr(other)` whether a whole CIDR is.
  `address`, `prefixLength`, `{range}`, `==` and the orderings work
  as `IpAddress`'s do. `InvalidAddress` gains `kind`, `'address'` or
  `'cidr'`, which its message names.
- **A log message is cut at 8KB** (8,192 bytes as written), and so is
  each line of a trace, ending `…(cut: N bytes)` with the whole length,
  so a value logged by mistake can't fill the disk. U+2028 and U+2029,
  which some viewers break a line at, and the direction marks U+200E
  and U+200F are written `\u{…}`, as the other characters that could
  break or reorder a line are.
- **`Toml.decode` refuses text nesting tables and arrays more than 128
  deep in all** (an `InvalidToml` at the value that goes past), as
  `Json.decode` does. The parser limits each way TOML nests on its own,
  but inline tables opened by dotted keys multiplied: 50 tables of 51
  parts each read as 2,550 levels.
- **`Image.parse` stops when the request's time is up**, as the
  decoder reads more of the file, where a native ran to its end
  whatever the deadline: a file made slow to decode held a worker past
  `limits.time`.
- **A WebSocket client sending nothing but empty pieces or pings is
  closed 1008**: a message's pieces may spend 64KB on their headers
  beyond its own bytes, and a client may send 64 pings and pongs in
  one `websockets.ping`, each past it logged as a warning. Either held
  the connection, and the server's attention, without end.
- **`Url.parse` reads a host as a request's `Host` is read**: an IPv6
  address in brackets must be one (`[::zz]` was taken), a name may hold
  only letters, digits, `-`, `.` and `_` (`a]b` and `a:b` were taken;
  `_` was refused) with no empty part (`a..b`, `.a`), and a port has
  no sign (`:+80` read as 80). `HttpClient.configure` reads its
  destination the same way.
- **A trusted proxy's `x-forwarded-for` entry may carry a port**
  (`203.0.113.9:4711`, `[2001:db8::17]:4711`). An entry with a port
  didn't read, so every client was the proxy.
- **`escapeLike(text)` in `@skate.sql`** writes `\` before each `\`,
  `%` and `_`, so `` sql`… WHERE name LIKE {pattern} ESCAPE '\'` ``,
  with `` pattern = `%{escapeLike(search)}%` ``, finds what a visitor
  typed as written, on SQLite and PostgreSQL alike. A search for `50%`
  matched `500 pages`.
- **A route's literal beyond ASCII matches what a browser sends**:
  `/café` is matched, and filled, as `/caf%C3%A9`, UTF-8 in NFC. It
  matched only the raw UTF-8, which no browser sends, so such a route
  passed `skate check` and answered 404.
- **The server bounds what clients can make it hold.** At most
  `server.connections.maximum` connections are open (1024 by default);
  past it the server stops accepting until one closes, and its check of
  open files as it starts counts them in place of the queue. A
  connection whose client hasn't read what it's sent for
  `server.connections.stall` is closed, and TCP keepalive is on. A
  WebSocket or an event stream the server holds gives its place back,
  and an event stream's connection now closes when its stream ends.
- **Request bodies have a budget and a single buffer.** A body is read
  into one buffer sized from its `Content-Length` and handed to the
  program uncopied (an 8MB body of one-byte chunks took about 308MB);
  one over `limits.body` by its `Content-Length` is 413 before any of
  it is read, with no `100 Continue`; one that doesn't fit in what's
  left of `limits.bodies` is 503 with `Retry-After`; and a body counts
  under its request's `limits.memory`.
- **A request's head has fixed limits**, each logged naming it when
  passed: 64KB in all and 100 headers (431), and an 8KB target and
  128 path segments (414).
- **A standard function stops at the memory limit before it makes a
  result that won't fit**, where it used to make the result and be
  stopped after: under a 128MB limit, `padStart(500_000_000)` took
  1.4GB, `split` on 8MB of commas 700MB, and `Json.decode` and
  `Toml.decode` of 8MB of numbers 750MB and 1.5GB. `padStart`,
  `padEnd`, `split`, `replace`, `join` and `toCodePoints` work out
  their result's size first; `Json.decode` and a request's
  `decodeJson`, and a regex's `split`, `replace` and `matchAll`, check
  the limit as they go; `Toml.decode` asks room for the text's trees
  before reading it; and `fetchAll` on SQLite or Postgres stops at the
  row that won't fit, rather than after reading every row.
- **`Toml.decode` refuses a number whose value can't be read** (an
  integer past 64 bits, a float past `float`'s range such as `1e400`)
  as an `InvalidToml` where it starts, as the TOML standard says; it
  used to pass the text on, to be read or ignored by the type.
- **`decodeForm` takes `maxFields`**, the most fields a form may
  have, 1,000 unless given, where 1,000 was fixed: a form that sends
  more, such as an admin page editing many rows, raises it for that
  form alone, `request.decodeForm(Prices, maxFields = 5000)`. It counts
  a urlencoded body's fields and a multipart body's parts alike, and
  a form over it is still an `InvalidForm` (400), whose message now
  names `maxFields`. It's the last parameter, after `rules`, so a call
  that worked before still does.
- **A urlencoded form of more than 1,000 fields is an `InvalidForm`**,
  as a multipart one of more than 1,000 parts is.
- **Compiled regexes and routes are kept for the 256 used most
  recently on each thread**, rather than every one ever compiled:
  20,000 patterns built from a request's values held hundreds of
  megabytes, outside any limit.
- **`https://*` in `[network] destinations` connects to the address it
  checked**: the host is looked up once, with the exchange's deadline,
  so a name that answers differently a moment later can't reach a
  private address. Multicast, reserved, benchmarking (`198.18.0.0/15`)
  and `192.0.0.0/24` addresses are refused too, and so is an IPv6
  address carrying a refused IPv4 one (NAT64, 6to4), and any
  IPv4-compatible `::a.b.c.d`.

- **A deeply nested value no longer crashes the server.** A linked
  list built in a loop, 100,000 nodes deep, overflowed the worker's
  stack when it was compared with `==`, used as a `Map` key or `Set`
  item, written as JSON or shown in a message, which aborted every
  worker at once. `==`, keys and freeing a value now work at any depth,
  and a value shown in a log line, an error page or a failed test
  shows `…` past 128 levels. Three things stop the run with a panic at
  128 levels instead: `Json.encode` and `Json.fromData` of a value
  whose arrays and objects nest deeper (the most `Json.decode` reads;
  `fromData` used to fail as a compiler bug past it), comparing maps or
  sets whose keys hold maps or sets more than 128 deep, and a `fill`
  that nests the 129th translated message inside another's selector.

- **A value that holds one part many times over no longer hangs a
  request or runs the server out of memory.** A tree whose two halves
  are one tree (`tree = { left: tree, right: tree }` in a loop) is 41
  records at 40 levels, with 2^40 paths through them, and a walk that
  met each part once per path took hours: `==`, a `Map` key or `Set`
  item, `Shared.set`, a timer's or a subscription's context, a
  WebSocket's or an event stream's state, a form for `setForm`, and a
  value shown in a log line, an error page or a failed test. Freezing
  one for `Shared`, a timer or a WebSocket also made a copy per path,
  outside the memory limit. Each now meets a shared part once, and a
  kept copy shares it as the value did; a message shows a value's
  first 64KB and `…` for the rest. `Json.encode` and `Json.fromData`
  still write a part once per path, since that's the text, but the
  memory and time limits now stop them as they write, where they used
  to be checked only once the whole text was made.

- **The checker no longer crashes on a captured name passed first to
  a function whose last parameter is `context`**, from inside a lambda
  (`() => show(prefix, 'b')`).

- **The checker no longer crashes on a name assigned and then
  declared** in the same block (`total = 1;` before
  `constant total = 2;`). It reports the assignment (E0206), as it
  does for any name assigned before it's declared.

- **`@skate.diagnostics` is a new standard-library file, for locating
  mistakes in source.** It holds `SourceLocation`, a file, line and
  column, written `src/index.sk8:15:6`.
- **A library's check can refuse the program as it loads, said as
  Skate's own errors are**: `refuse(diagnostics)` from
  `@skate.diagnostics` stops the program with `Diagnostic` records (a
  code, a headline, a `primary` `Label` on the line to change,
  `related` labels, notes and a `help`), and
  `SourceLocation.readCaller()` gives the line that called the
  library's own function, for each entry to remember. `skate serve`, a
  reload, `skate test` and `skate run` show them with the lines they
  point at. The guide *Write a library's startup check* builds one.
  `finish`'s E0692 is now raised the same way.
- **A diagnostic's code takes three forms**, in the JSON too: Skate's
  own (`E0304`); a package's, after its name
  (`@acme.table/duplicateRoute`); and the app's own, after `app`
  (`app/unknownRole`). A tool reading the JSON that assumed the first
  form should take all three. `skate explain` on a package's or the
  app's code says whose it is and where it's explained, rather than
  that it isn't a code. The part a library writes is one word (a
  letter, then letters, digits, `-` and `_`) in any casing; a literal
  code that isn't is refused when the program is checked (E0778).
- **A check that refuses in `onStart` stops the start as one in a
  top-level constant does**, with the diagnostics shown with the
  source, rather than as a trap's text. During a request, a refusal is
  a 500 whose log entry shows the diagnostics and says to keep the
  check in a top-level constant; the development page shows the same.
- **`router.routes` lists a finished route table**, one `RouteEntry`
  per route in the order added: its method, its whole pattern (a
  group's prefix joined), its handler's and steps' names (`null` for a
  lambda), and the `SourceLocation` of the `add` that added it. It
  reads the table that dispatches, so a table built in a loop or from
  groups is listed whole; print it from a script under `skate run`.
- **`response.setFile(file, request)` sends an embedded file** as
  `addFile` does: its content type from the extension (or
  `contentType`), an `ETag`, `Cache-Control` (`immutable = true` for a
  hashed name), and `304 Not Modified` when the request's
  `If-None-Match` names the tag. `addFile` is now `add` with a handler
  that calls it, so a handler that chooses the file, or adds a header,
  serves it the same way. A file `skate check` can trace to its
  `embedFile` needs a type for an unknown extension (E0693); one chosen
  while the program runs goes as `application/octet-stream`.
- **A stack trace locates each call at the name it calls**: the `add`
  of `.add(…)`, the `f` of `f(x)`. It used to give where the call's
  statement started, so every call in one chain said the chain's
  first line.
- **A stack trace through a constant's initializer or a parameter's
  default locates it at its own source.** One first used beside a
  number literal (`1 + total`) could be placed at an unrelated line.

- **Building an opaque type outside its file (E0427) names the
  functions that make one**: ``make one with `Routes.create(…)` ``,
  rather than guessing at a `parse`.

- **The language server and `skate serve` check a change in a
  fraction of the time.** Each check used to check the whole standard
  library again, which was most of its work; now it's checked once,
  when they start, and each edit or reload checks only the project's
  own files: a one-file project goes from about 25 ms to about 2.

- **`[project] buildSize` sets the largest program `skate build`
  writes**, measured before compression: `buildSize = '1GB'` for a
  site that embeds its videos. It's 256 MB by default and at most
  `'4GB'`; a program over it isn't built, and the refusal gives the
  size it needs and the line to write. The `.sk8r` records it, and
  `skate serve`, `skate run` and `skate check app.sk8r` read the file
  up to it.

- **An opaque type with type arguments can be built and read in its
  own file.** `type Box<$Value> = opaque($Value);` was refused at
  `Box(value)` and at reading a `Box<$Value>` as its `$Value`, with
  "expected `$Value`, found `$Value`": what it holds kept the
  declaration's own `$Value` instead of the one the code was about.
  Encoding a field of one, `Box<integer>`, was refused as not plain
  data for the same reason, and `Box<string | null> | null` was
  accepted with two kinds of `null` in it (E0320 now refuses it).
  And a field of what an opaque type holds that holds a function can
  be called in its own file, `self.wrap(text)`, as it could be read:
  the call was refused (E0325) as if from another file.

- **A server whose address is taken says what to write instead.**
  `skate serve`'s refusal now names the table and the line, with the
  next port filled in: under `[profiles.development.server]`,
  `address = '127.0.0.1:8081'`.

- **The formatter no longer merges a comment into the one before
  it.** A comment on its own line after a line ending in a comment
  (`constant x = // one` then `// two`) was printed after the `=` and
  came out as one comment, `// two // one`; it now keeps its own line.

- **On macOS, a file saved just after the development server
  rebuilt is no longer missed.** Watching another folder restarts the
  system's notifications from that moment, so a save made meanwhile
  came with none and waited for the next change; the server now looks
  at its files again whenever the folders it watches change, and once
  as it starts.

- **The development server rebuilds when a file a path dependency
  embeds changes.** It looked for the library's `embedFile` and
  `embedFiles` files, and the message catalogs it reads, in the
  project's folder rather than the library's, so an edit to one was
  missed until something else changed. A package from the cache
  never changes, so nothing it embeds is watched.

- **The bytecode carries each function's signature**, its parameters'
  types and its result's, and a native's beside its name. Loading a
  `.sk8r` (and `skate check app.sk8r`) refuses one where a call passes
  a native, a requirement or a hook another number of arguments than
  its signature takes. `skate build --emit listing` shows each
  signature under the function's header:
  `; (order: Order) => string`. `skate test` tests every call's
  arguments and result against them as it runs, so a value of the
  wrong type, which only a compiler bug can make, stops the test as
  one rather than passing silently.

- **`enumerate()` gives an array's items with their indexes**, as
  `{ index, item }` records counted from 0:
  `for (constant { index, item as line } in lines.enumerate())`, with
  `index + 1` for a line number. It works in a chain too
  (`.enumerate().filter(({ index }) => index % 2 == 0)`), where a
  counter kept by hand can't go.
- **A position kept by hand beside a `for` is a warning, L0025.** A
  `mutable` counter declared just before a loop over an array, stepped
  by one as the body's first or last statement and read only in the
  body is the item's position, and the help rewrites the loop over
  `enumerate()`. Stepped last after a `continue`, the counter falls
  behind, and the warning says so. A tally (stepped in an `if` or an
  inner loop, or read after the loop) isn't reported.
- **Errors that meet a habit for positions and counting say what
  Skate writes.** `for (constant i, line in lines)` is E0173, and
  `for (constant [i, line] in lines)` E0345, each with the loop over
  `lines.enumerate()` as its fix; `withIndex`, `entries` and
  `enumerated` are renamed to `enumerate`. `xs.count(test)` is fixed
  to `xs.filter(test).length`, not `length`. `reduce(…, 0)` over
  decimals points at the `0` and starts it from `0.00`. `0..3` says
  Skate has no ranges yet, where its fix wrote `0.0.3`.
- **`integer.fromHex(text)` and `n.toHex()`** read and write an
  `integer` in hexadecimal, as `bytes.fromHex` and `toHex` do bytes:
  `integer.fromHex('200B')` is `8203`, and `(-255).toHex()` is `'-ff'`.
  `fromHex` takes either case and an optional `-`, but no `0x` and no
  whitespace; anything else, or a number too big for an `integer`, is
  an `InvalidNumber`. `toHex` writes lowercase with no leading zeros,
  so a code point is `point.toHex().toUpperCase().padStart(4, '0')`.
- **`text.toCodePoints()` and `string.fromCodePoints(points)`** turn
  text into its characters' Unicode code points and back:
  `'é!'.toCodePoints()` is `[233, 33]`, where Python writes `ord` and
  `chr` for one character. A number that isn't a character (negative,
  past `0x10FFFF` or a surrogate) is an `InvalidCodePoint` from
  `@skate.errors`, naming the first one and where it is.
- **`chr`, `ord`, `fromCharCode`, `codePointAt`, `hex` and
  `parseInt`**, written as Python, PHP or JavaScript spell them, are
  pointed at `string.fromCodePoints`, `toCodePoints`, `toHex` and
  `integer.fromHex`.
- **`\n`, `\t` or `\r` in a bare template is a warning, L0024.** A
  template keeps every backslash but its three escapes, so
  `` `{name}\n` `` ends in a backslash and an `n`, not a line break. The
  help writes the line break as a string in an interpolation, `{'\n'}`,
  or doubles the backslash, `\\n`, which is how to write it when it's meant.
  Labelled templates (`regex`, `html`, `sql`) aren't checked: their
  backslashes are their language's.
- **`clamp(minimum, maximum)` on `integer`, `float` and `decimal`**
  holds a number between two bounds: `(start - window).clamp(0, start)`
  where Python writes `max(0, start - window)`. A `minimum` above the
  `maximum` panics, as does a NaN given to the `float` one.
- **A project claims only the files under its `source` folder.** A
  `.sk8` file outside it belongs to no project, though the
  `skate.toml` is the nearest above it, and the search for its project
  carries on above that `skate.toml`. So a `skate.toml` at a
  repository's root, for its scripts (`source = 'tools'`), leaves the
  apps and files beside `tools/` alone: `skate check`, `skate doc` and
  editors treat a file there as no project's, and `skate run <path>`
  runs it on its own, with no grants, where it refused it. `skate
  check` of a project, or of a folder, leaves out a folder holding a
  `skate.toml` of its own, which is another project, and `--write` no
  longer formats its files. `skate init` starts a project inside
  another's source folder, where it refused (E0732, now retired),
  saying in a note that the new one is separate, with the
  `[dependencies]` line that uses a library there. `skate run <name>` and `skate package` still mean the nearest
  `skate.toml` above the folder they're run in.

- **`skate init`'s web app README says what production needs**: the
  host names under `[http] hosts`, and behind a proxy the profile's
  `trustedProxies`, `forwardedHeader` and `scheme`, so a new app's
  first production start isn't refused.

- **A project's source folder can't be another project's folder.**
  `skate init` refuses one (E0777), suggesting a folder inside it or
  beside it, and a `skate.toml` already in another's source folder
  itself stops the outer project loading with the same error, pointing
  at its `source`: the outer project would list every file there while
  the inner one claimed them.

- **A script in no project that opens a file or connects is told how
  to grant it.** It has no `skate.toml` to add a `[files]` or
  `[network] destinations` line to, so the refusal says it's in no
  project and to move it under a project's source folder, naming the
  nearest `skate.toml` above it and that project's `source` when there
  is one, then list the file or the destination there, rather than
  offering a line for a file that isn't there. HTTP, Postgres and Redis
  connections are told the same as files.

- **`File.list(path, recursive = false)` in `@skate.io` lists a
  folder**, each name as its path from the folder and a folder's ending
  in `/`, in an order that's the same on every computer; a symbolic
  link is listed, never followed. It needs a folder entry in `[files]`
  that is the folder or holds it, and `skate check` reads a path
  written in the call (E0719).
- **`File.read(path)` reads a whole file in one step**, as bytes, with
  nothing to close: `string(try File.read(path))` for its text. It
  needs what `FileReader.open` needs.
- **`File.write(path, data, mode)` writes a whole file in one step**,
  opened, written and closed, with the `mode` `FileWriter.open` takes
  and no default. It needs what `FileWriter.open` needs, and a
  `'create'` write that fails part way removes the file it made.
- **`File.inspect(path)` says what's at a path**: a `FileDetails` with
  its `kind` (`'file'`, `'folder'` or `'other'`), `size` (0 unless a
  file) and `modified` time as a `Timestamp`, or `null` when nothing is
  there. A symbolic link is followed inside the grant, as opening
  follows it. It needs the path under `[files] read` or `write`, as a
  file or a folder entry that is it or holds it, and a path no entry
  allows is refused before the disk is looked at; `skate check` reads
  a path written in the call (E0719).
- **`File.createFolder(path)` makes a folder**, and any missing above
  it, each its owner's only, and is happy with one that's already
  there. It needs a folder entry under `[files] write` that is the
  folder or holds it, and may make the folder the entry names but
  nothing above it (`write = ['target/book/']` makes `target/book`,
  and `target` must be there). A file in the way is `'exists'`;
  `skate check` reads a path written in the call (E0719).
- **`File.remove(path, recursive = false)` removes a folder**: an
  empty one as it is, and one with something in it only with
  `recursive = true`, where it refused every folder. A symbolic link
  is never followed at any depth, and a link at the path is removed
  wherever it leads, where one leading out of the grant was refused.
  The folder a `[files]` entry names is never removed: `skate check`
  says so for a path written in the call (E0719), with how to empty it
  instead.
- **`File.move(from, to, replace = false)` moves or renames a file or
  folder in one step.** Without `replace`, something at `to` is
  `'exists'`, said by the operating system in the same step as the
  move, so of two moving to one name exactly one wins. Across
  filesystems it's refused, saying so, never done as a copy and a
  removal. Both paths need `[files] write`.
- **`File.copy(from, to, replace = false)` copies a file**, a piece at
  a time, following a link at `from` inside the grant; the copy is its
  owner's only. Without `replace` a file at `to` is `'exists'`; with it
  the copy is put in place whole, as `'replace'` does. A folder is
  refused. `from` needs `[files] read` or `write`, and `to` `write`.
  `skate check` reads both paths written in a move or a copy (E0719).
- **`File.createTemporaryFolder(inside)` makes a folder for a while**,
  with a random name inside a folder `[files] write` lists, its
  owner's only, and returns its path. It's removed, with everything in
  it and never following a link, when the request, script or test that
  made it is done: a server's once `onRequest` has answered, before the
  response is sent, and a test's when that test ends, passed or
  failed. A process that's killed leaves its folder behind.
- **A `FileError` says which kind of failure it is**, in `problem`:
  `'missing'`, `'exists'`, `'notAllowed'` or `'other'`, so a program
  can skip a file that isn't there without comparing `reason`'s text,
  which stays the words for a person.
- **A script chooses its own exit status** by failing with a
  `ScriptExit({ status, reason })` from `@skate.errors`: `skate run`
  exits with `status` (1, or 3 to 125) and writes only `reason` to
  standard error, without the failure report. Under `skate test` and in
  the server it's an error like any other.
- **Skate is licensed under MIT OR Apache-2.0**, at your option; the
  editor packages in `editors/` are MIT.
- **A Prism grammar for Skate**, `editors/prism`, for sites that show
  Skate code: `html`, `sql` and `regex` templates are highlighted as
  their own languages, with interpolations as Skate. Its version is the
  Skate it describes.
- **The VS Code and Zed extensions carry Skate's version** (0.4.0; VS
  Code builds `skate-0.4.0.vsix`), as the Prism grammar does; the Zed
  extension is MIT too.
- **A package can be pinned to a commit in a SHA-256 repository**,
  whose ids have 64 digits: `commit` in `skate.toml` and `skate package
  add` took only the 40 of a SHA-1 one. The first 40 digits of a
  64-digit id are refused, with the whole id to write.
- **`skate package add` and `fetch` accept a package that embeds a
  file**: they checked its code without its folder, so every
  `embedFile` in it was refused (E0651).
- **The server no longer warns about a connection that sent nothing**:
  one a browser opened ahead of need, or kept open after its last
  request, closed after 10s with "request headers took longer than 10s
  to arrive". Headers that start arriving and don't finish are still a
  warning.
- **The docs have a `skate.toml` reference**: a page for each table,
  each setting under its own heading with its value, its default,
  where it's written and an example, written from the same source as
  `skate explain config`, whose comments now put values in backticks.
- **`[packages] minimumReleaseAge = '0s'` accepts a version of any
  age**, as its error's help said to write; it was refused as a
  duration that leaves nothing. A negative age is still refused.
- **The docs say how many workers to run when requests wait on a
  database**: `[server] workers` gives the rule, about the cores ×
  (a request's whole time ÷ its time computing), and what each worker
  costs in memory and open files; the new guide *Choose how many
  workers to run* measures the two times and keeps the workers of
  every server under the database's own connection limit. The default
  is still the number of CPU cores.

## 0.3 (2026-11-26)

### Needs doing by hand

- **The context comes last in every function the server calls**, so
  one that doesn't use it leaves it off: a handler is `(request,
  response, context)` (`Handler<$Context>`), a step `(request,
  response, next, context)`, `onRequest` `(request, response,
  context)`, a WebSocket's functions `(socket, state, …, context)`, an
  event stream's `(stream, state, context)`, and a channel's
  `onMessage` and `onMissed` `(message, context)` and `(channel,
  context)`; `onStart(context)` and a timer's `run(context)` are
  unchanged. Calls follow: `routes.dispatch(request, response,
  context)`, `next(request, response, context)`,
  `app.onRequest(request, createResponse(), context)`.
  `Application.create` takes `onRequest` first, then `context`, which
  can be left out, then `onStart`. Code in the old order is E0772,
  whose fix moves the context last in the function and in the direct
  calls to it, or in a call that passes it first; `skate check
  --write` doesn't apply it, since a reorder is safe only when every
  call moves with it, so read each one. A function in the old order
  that nothing hands the server isn't found: reorder it with its
  callers. Since `onRequest` now comes before `context`, a record
  written out as the context takes the type `onRequest`'s function
  names, and no longer needs `Context({ … })` around it.

- **A decoded key whose field can be `null` is no longer optional.**
  Every decoder (JSON, `readAs`, forms, queries, the environment,
  profile parameters, Redis maps) used to read an absent key as `null`
  for a field that allows it; now a key is required unless its field
  has a default, so a field that may be left out is written
  `note: string | null = null`. Add `= null` to each such field of a
  type you decode; a decode that relied on the old rule fails at run
  time naming the field (`` `/note` should be `null | string`, but it's
  missing ``), and `skate check` reports a profile parameter left out
  (E0708). A route's optional parameter that matched nothing is now
  left out rather than `null`, so its field needs a default too
  (E0691): `type { slug: string | null = null }`.
- **A subtype can no longer declare a field it inherits** (E0232),
  except with the same type and a new default. Redeclaring one with
  another type was accepted and ran on with a wrong value. Rename the
  subtype's field, or remove it.
- **A ternary nested in parentheses is refused** (E0115), as nested
  ternaries already were: `(a) ? b : ((c) ? d : e)` used to pass. Write
  it as a `match`, or an `if` with a `mutable`. A nested ternary is now
  read as the third part it sits in, so E0115 no longer comes with a
  type error about the wrong reading, and one whose own condition lacks
  parentheses says it's nested rather than offering parentheses that
  wouldn't fix it.
- **A type declaration's record body can't be in parentheses**
  (E0233). `type Point = ({ x: integer });` was an alias of a record
  with no name, which any value with those fields fit, while `type
  Point = { x: integer };` declares a type of its own. Remove the
  parentheses (`skate check` shows the fix); the same goes for `native`
  and `opaque(…)`.
- **A web program exports `app`, an `Application`, instead of
  `main`** (E0725). The server serves the entrypoint's exported
  constant named `app`, built with `@skate.http`'s
  `Application.create(onRequest, context, onStart)`: the context is
  built once, as the program loads, and handed last to `onRequest`,
  called for each request, which returns the `Response` to send. An
  exported `main(request, response)` is refused with the line that
  serves it as it is, `export constant app =
  Application.create(onRequest = main);`; there's no automatic
  rewrite. Most programs already have the function `onRequest` wants,
  `respond(request, response, context)`, and serve it directly:
  `Application.create(onRequest = respond, context = Context({ db, log
  }))`, then delete `main`. A test calls `app.onRequest(request,
  createResponse(), context)`. An `app`
  that isn't an `Application`, or an `onRequest` that returns a
  `Result`, is E0710; an `Application` under another name, or not
  exported, E0726.
- **`skate build` refuses a project whose entrypoint exports no `app`**
  (E0727), as `skate serve` does, since a `.sk8r` is for serving; the
  message gives the line to add, built from what the file has. In
  `skate check`'s JSON for a `.sk8r`, `runs.servesMain` is now
  `runs.servesApp`.
- **A hole in an SVG animation's target or values is refused** (E0642):
  in `attributeName`, `to`, `from`, `by` or `values` on `<set>`,
  `<animate>`, `<animateMotion>` or `<animateTransform>` inside `<svg>`,
  whole or in part. `<set attributeName="href" to="{target}"/>` in an
  SVG `<a>` could make the link a `javascript:` URL that escaping didn't
  stop. Write the animation's values in the template; a link to a URL
  from data takes it in its own `href`, where the scheme is checked.
- **A hole in an attribute Alpine or htmx runs as code is refused**
  (E0656): Alpine's `x-*`, `@*` and `:*` attributes, htmx's `hx-on*`,
  `hx-vars`, `hx-vals`, `hx-headers` and `hx-trigger`, each also as
  `data-hx-*`. The browser decodes the attribute before the library
  reads it, so `x-on:click="greet('{name}')"` ran whatever the name
  said. Put the value in a `data-*` attribute and read it there:
  `<button data-name="{name}" x-on:click="greet($el.dataset.name)">`,
  or `this.dataset.name` in htmx's code. For `hx-vals` and
  `hx-headers`, start the value with `js:` so it can read the element
  (htmx 2.0.5 or later):
  `data-token="{token}" hx-headers='js:\{"X-CSRF-Token": this.dataset.token}'`.
  A hole anywhere in `hx-trigger` could start a filter, so a poll's
  timing (`every {seconds}s`) is fixed text: choose between whole
  templates if it varies. The error's help shows the tag rewritten.
- **`stop`, `status` and `reload` are commands of `skate serve`.** A
  project in a folder with one of those names is served as
  `skate serve ./stop`; a bare `skate serve stop` there is refused as
  ambiguous.
- **`skate serve`, `skate build` and `skate test` take the project as
  a path**, told by its form as `skate run` tells a script: one with a
  `/`, starting with `.`, or ending in `.toml`, `.sk8r` or `.sk8`. A
  bare word is refused, kept for naming an app later: write
  `skate serve guestbook` as `skate serve ./guestbook`, and
  `skate serve stop guestbook` as `skate serve stop ./guestbook`.
- **SIGHUP reloads a server in the foreground instead of stopping it.**
  Stop one with SIGTERM (or Ctrl-C). Under systemd, `ExecReload=/bin/kill
  -HUP $MAINPID` makes `systemctl reload` reload it.
- **A profile you declare sets `[profiles.<name>.timers] maximum`**
  (E0705), as it sets every other setting: `maximum = 100000` is the
  built-in profiles' value. It's read as the server starts, so a reload
  that changes it is refused.
- **A profile you declare sets `[profiles.<name>.websockets]`** as it
  sets the rest (E0705 lists the five settings with production's
  defaults to copy): `maximum = 1024`, `message = '64KB'`,
  `state = '16KB'`, `buffer = '256KB'`, `ping = '30s'`.
- **`skate serve` checks it may open the files the profile needs**
  before it starts: `websockets.maximum`, the requests waiting and
  running, four for each worker and 32 for the server. It raises its own
  limit as far as the system lets it, and refuses to start (E0735) when
  that's still too few, giving the `ulimit -n` or systemd
  `LimitNOFILE=` line to write, or the `maximum` that would fit. With
  the defaults and 8 workers that's 1,352, over the 1,024 many Linux
  systems give a process by default.
- **A profile you declare sets `[profiles.<name>.eventStreams]`**
  (E0705), as it sets the rest: `maximum = 1024`, `buffer = '256KB'`,
  `ping = '30s'`, production's defaults. All three are read as the
  server starts, so a reload that changes one is refused.
- **The open files `skate serve` checks for count event streams too**:
  `eventStreams.maximum` is added to `websockets.maximum`, so with the
  defaults and 8 workers the need is 2,376 rather than 1,352 (E0735
  gives the `ulimit -n` or `LimitNOFILE=` line, or the maxima that would
  fit). Lower `eventStreams.maximum` if the program holds no streams
  and the limit can't be raised.
- **A profile you declare sets `[profiles.<name>.subscriptions]`**
  (E0705), as it sets the rest: `maximum = 10000`, `message = '64KB'`,
  `buffer = '1MB'`, production's defaults. All three are read as the
  server starts, so a reload that changes one is refused.
- **`SUBSCRIBE` and its family through a `Redis`'s `call` are still
  refused** (E0696), and the message now points at `Channel.subscribe`
  in `@skate.channel`, whose connection is the runtime's own.
- **A test that signs out or renews a session on a `Redis` backend
  calls `interceptChannels()` first.** Such a store now announces the
  end on `skate:session-ended` on that server, and under `skate test`
  a publish that isn't intercepted stops the test, as any channel's
  does.
- **Hidden characters that change how a line displays are refused**
  (E0017): the direction controls U+202A to U+202E and U+2066 to
  U+2069, and control characters other than tab and line breaks,
  anywhere in a file, strings and comments included. A file holding
  one was accepted and is now refused. In a comment, `skate check
  --write` removes it; in a string, write it as an escape
  (`'\u{202E}'`), and in a template as a hole holding one
  (`` `x{'\u{202E}'}y` ``). Any other invisible character in code,
  such as a zero-width space, is refused too (E0018), and `skate check
  --write` removes it; in strings and comments it's still text. A byte
  order mark that starts a file is skipped, and `skate fmt` removes it.

- **A Redis pipeline reads a record by name, not by position**
  (E0761). `cache.pipeline(Type, commands)` is now
  `cache.sendPipeline(Type, commands)` (the rename is moved for you),
  and its replies come back in the shape the commands went in: an
  array of commands as an array type, and commands named in a record
  written in the call, `{ count: redis`INCR …`, remaining: redis`PTTL …`
  }`, as a record, each reply into the field with its command's name.
  An array of commands read into a record is refused, with the record
  of named commands that keeps today's meaning as its fix; a name with
  no field, or a field with no command, is E0721; named commands held
  in a constant or spread in are E0762, since they're sent in the
  order they're written. `cache.call` still reads an array reply into
  a record by position, for pairs such as `ZRANGE … WITHSCORES`.
- **A `Request` has a `clientAddress`**, so one written out as a
  record, `Request({ method, url, headers, body, params })`, needs
  `clientAddress: null` added (E0305 names the field). `Request.create`
  gives it `null` by default.

- **Each test runs in a fresh, empty folder of its own.** Under
  `skate test`, a relative path a test opens, and every relative
  `[files]` entry, now starts at a temporary folder made for that test
  rather than at the profile's `workingDirectory`, so nothing leaks
  between tests or into the project. A test that read a file kept in
  the project (a SQLite fixture, a file of text) now finds nothing
  there: have the test write what it needs with `FileWriter.open`, or
  embed the file and write it out. The folder is removed when the test
  ends, unless it failed: then the report shows its path.
- **`skate.lock` is JSON**, since `skate package` writes it and no
  person does; it keeps its name and its fields, and its format
  version is now 2. A project with dependencies that kept 0.2's TOML
  lock is refused until it has a new one (`skate.lock is damaged: it
  isn't valid JSON`): delete `skate.lock` and run `skate package
  fetch`, which resolves `skate.toml` again and writes the lock. Check
  that each package's `commit` is the old lock's before committing
  it: a tag that moved since gives another. A version you added with
  `--skip-release-age` that is still too young is refused by `fetch`:
  add it again with the same `skate package add … --skip-release-age`.

- **A cookie name is letters, digits, `-`, `_` and `.`.** `setCookie`
  and `removeCookie` used to take any HTTP token character, `!` and `~`
  among them, though the documentation gave this rule; a name with any
  other character now panics, naming the rule. Rename such a cookie.
- **A top-level name can't be `sk8`, exported or not** (E0234): a
  file's documentation id is its import path then `.sk8`, so the
  name's id would be its own file's. Rename it (`sk8Version`); a
  local, a parameter or a field may still be called `sk8`.

### Moved for you by `skate check --write`

- **A void element in an `html` template closes itself**: `<br />`,
  `<input name="email" />`, so every tag visibly ends and there's one
  spelling (the browser ignores the `/`). A bare `<br>` is now E0655;
  `skate check --write` adds the ` />`, or add it by hand. Pages keep
  the tag as written, so a test that looks for `<br>` in a page must
  be changed by hand to look for `<br />`.
- **Every encoder takes the type it writes, first**, as decoding does:
  `Json.encode(Public, user)`, `Json.fromData(Public, user)`,
  `response.setJson(Public, user)`, `message.setForm(Public, user)`,
  `socket.sendJson(Public, user)`, `stream.sendJson(Public, user)`,
  `groups.sendJson(name, Public, user)` and
  `broadcast.sendJson(group, Public, user)`. It writes exactly that
  type's fields, named types included: a `User extends Public`
  written as `Public` no longer writes the fields only `User` has. The
  old form is E0419, whose fix names the value's own type, which
  writes what it wrote before unless the value was a subtype held as
  its parent; name a narrower type where fewer fields should leave
  the program. A type with arguments, `Map<string, decimal>`, has no
  fix: declare a name for it (`type Prices = Map<string, decimal>;`)
  and pass that. A function of your own that writes a value it's
  given takes the type as well, `($Body: type extends Data, value:
  $Body) => Json.encode($Body, value)`.
- **Every standard-library function's name starts with a verb.** An old
  name is refused where it's imported (E0202) or used (E0206, E0325),
  with its new name as the fix:
  - `@skate.test`: `it` is `test`, `logged()` is `readLog()` and
    `requested()` is `readRequests()`. A test client's `received` and
    `receivedBytes` are properties, read without `()` (E0422 removes
    them), as `closed` and `response` are.
  - `@skate.sql`: `db.all`, `db.one` and `db.oneOrNull` are
    `db.fetchAll`, `db.fetchOne` and `db.fetchOneOrNull`: `execute` runs
    a query for what it changes, `fetch…` for the rows it returns.
  - `@skate.json`: `Json.from(value)` is `Json.fromData(value)`, and
    `json.as(Type)` is `json.readAs(Type)`.
  - `@skate.secret`: `Secret.of(value)` is `Secret.create(value)`.
  - `@skate.crypto` and `@skate.bytes`: `bytes.random` is
    `bytes.generateRandom`, `hmac` is `computeHmac`,
    `equalInConstantTime` is `isEqualInConstantTime` (which `==` on a
    `Secret` now suggests), and a `Totp`'s `code` and `setupLink` are
    `generateCode` and `createSetupLink`.
  - `@skate.process`: `Environment.all()` is `Environment.read()`,
    `ProfileParameters.all()` is `ProfileParameters.read()`, and
    `profileName()` is `readProfileName()`.
  - `@skate.number`: `quotient` is `divideWhole` (`7.divideWhole(2)` is
    `3`), which `/=` on an `integer` now suggests.
  - `@skate.http`: `headers.all(name)` and `query.all(name)` are
    `getAll(name)`, beside `get`.
  - `keys` and `values` on a `Map`, `values` on a `Set`, and `keys` on
    `Headers` and `Query` are properties, read without `()` (E0422
    removes them), as `json.keys` and `length` already were.
  - `@skate.regex`: `wholeMatch`, `firstMatch` and `allMatches` are
    `matchWhole`, `matchFirst` and `matchAll`.
  - `@skate.redis`: `pipeline` is `sendPipeline`; a record of replies
    now needs its commands named (above).
- **A doc comment's link to a whole file ends in `.sk8`**:
  `[lib.money.sk8]`, `[@skate.http.sk8]`. A file's documentation id is
  its import path then `.sk8`, so a file `lib/users/admin.sk8` and an
  item `admin` exported by `lib/users.sk8` no longer share
  `lib.users.admin`. A link written the old way (`[lib.money]`) is
  L0012, whose fix adds the `.sk8`. A link to an item is unchanged.
- **`Status`, WebSockets and connection groups have files of their
  own**, so `@skate.http` stays small and a program that doesn't use
  WebSockets can leave them out. `Status` is imported from
  `@skate.http.status`; `WebSocket`, `WebSocketHandler`, `Closed`,
  `CloseCode` and `WebSocketClosed` from `@skate.http.websocket`; and
  `ConnectionGroups`, which holds event streams as well as WebSockets,
  from `@skate.http.groups`. An import of one from `@skate.http` is
  E0202, whose fix splits the import: `import @skate.http [Request,
  Status];` becomes `import @skate.http [Request];` and `import
  @skate.http.status [Status];`. `response.upgrade(…)` needs no
  import, as before. Event streams (`EventStream`,
  `EventStreamHandler`, `setEventStream`) and `UpgradeRequired` stay
  in `@skate.http`.

### Other changes

- **A dependency can be a library's folder: `'@local.shared' = { path
  = '../shared', allow = ['files'] }`**, for code several apps in one
  repository share, or a library developed beside its app. It's read
  in place, never fetched or hashed, so every `skate check` of the app
  compares what the library's code needs with its `allow` (E0776), and
  `skate.lock` records it by its folder alone; its own git packages
  lock with the app's. The name must be the library's own (E0773),
  both must name the same Skate (E0774), and the folder must hold a
  library (E0775). `skate package add @local.shared --path ../shared`
  writes the line; `upgrade` skips it. A package from git with a path
  dependency, or named under `@local`, is refused. A folder holding its
  own `skate.toml` is now left out of the project above it. *Sharing
  code between apps in one repository* is a new guide.
- **`embedFiles('docs/**/*.md')` embeds every file a pattern
  matches**, at least one, as an `EmbeddedFile[]` ordered by path,
  compared byte by byte (`@skate.embed`). Patterns, for it and for
  `embedFile`, gain **`**` as a whole part of the path, for any number
  of folders**: `docs/**/*.md` matches `docs/index.md` and
  `docs/learn/first-app/hello.md`, and `docs/**` every file below.
  `**` inside a part (`docs/**.md`) is refused (E0652), fixed to
  `docs/**/*.md`. Neither `*` nor `**` matches a name starting with
  `.`, so a `.DS_Store` or a `.git` folder is left out rather than
  refused, and a folder is never a pattern's match. Each file is read
  by `embedFile`'s rules; no match is E0766, and a folder's path is
  E0653, fixed to `docs/**`. `embedFile`'s several-matches error
  (E0767) offers `embedFiles` for code that wants them all. The
  development server watches a `**` pattern with every folder below,
  and `skate check app.sk8r` lists its files among the embedded ones.
- **The formatter keeps comments where they were written.** A block,
  record, array or argument list holding only comments keeps them
  inside, indented on their own lines: the comment used to be printed
  straight after the `{`, and moved after the `}` on the next run. A
  comment after the last statement, item or match arm stays at their
  indentation, not the `}`'s, and a comment above a statement no
  longer breaks its first line (`first ??` / `panic('a')`).
- **An operator after a call that breaks over several lines stays on
  its last line** with what follows when that fits: `) ??
  panic('git');` on one line, not two. Files with such a call are
  laid out differently the next time they're formatted.

- **A file newly embedded and saved again as its reload finished is
  rebuilt for.** The development server recorded such a file as it
  read it after the reload, so a save in between was taken as already
  built and served only after another change; it now records the file
  as the build read it.

- **Routes whose handlers take no context are `Routes.create()`**, and
  their `dispatch` is given none: `routes.dispatch(request, response)`,
  where it was `Routes.create(type {})` and `dispatch(request,
  response, {})`, which still work. `checkOrigin` is still the
  parameter after the type, so `Routes.create(checkOrigin = false)`.
  Routes made for a context are given it as before, and leaving it out
  of their `dispatch` is E0356, which says to pass it last. A group made
  with `Routes.create()` is for routes given no context: adding it to
  routes given one is E0728, whose fix makes the group for that
  context.
- **A `$Name: type` parameter can have a default**, a type written as
  the argument would be (`$Context: type = type {}`), which a call that
  leaves the parameter out passes. The default names no type variable
  (E0359, new) and fits the parameter's `extends`, checked where it's
  written.
- **Fixed: a type passed to a function of the program's own, with a
  parameter after it left to its default** (`read(User)` for `($Row:
  type, text: string = …)`), passed checking and then failed when the
  function used the type ("the value should be `$Row`").
- **A function may take fewer parameters than its type passes.** A
  callback leaves off the arguments it doesn't use: `(item) =>
  item.name` fits `(item: User, index: integer) => string`, and the
  arguments it doesn't take are dropped when it's called. The ones it
  takes are the type's first, in order. A function taking more than
  the type passes still doesn't fit, even when the extra ones have
  defaults, and E0304 says which it is: too many parameters, or one
  in the place of another.
- **A WebSocket or event-stream handler that never reads the context
  needs no type written.** `WebSocketHandler` and `EventStreamHandler`
  default both type arguments to `{}` (`WebSocketHandler<Context>` has
  no state, `WebSocketHandler` neither), and a handler none of whose
  functions takes the context has `{}` for it, which any context fits:
  `constant echoes = WebSocketHandler.create(onTextMessage = echo)`
  was E0405 ("can't tell what `$Context` is"). Behind it, a type
  variable nothing in a call decides takes the default its place in
  the function's result type has, after the arguments, the left-out
  parameters' defaults and the type the result is expected to have.
  So a step that leaves off `next` too (one that answers every request
  below it) no longer needs it written: the routes after it are given
  what `dispatch` is.
- **`Application.create`'s `context` can be left out**, for an app
  that shares nothing between requests: it's then `{}`, and
  `Application.create(onRequest = (request, response) =>
  response.setText('Hello, world!'))` is a whole app. Behind it, a
  left-out parameter's default now decides a type variable before a
  lambda's unannotated parameters take their types, where it used to
  be E0405 ("needs a type in this call"); an annotated parameter still
  decides it, as any argument does. A default that uses an earlier
  parameter (`second: $Second = first`) takes the type that parameter
  has in the call.
- **The documentation is in chapters, one folder per version.**
  `docs/language.md` is split into the pages of `docs/0.3/`: the
  language's eighteen chapters under `language/`, a page for each
  standard-library file under `std/`, the commands, `skate.toml` and
  the server under `tools/`, worked examples under `guides/`, and
  `about/`. `docs/0.3/contents.toml` lists them in reading order. A
  heading has an id (`{#field-defaults}`) instead of a section number,
  and a reference to one is a link. `docs/0.3/index.md` introduces
  Skate, with a first look at an app, its test and a script
  (`examples/hello`). Each standard-library page says, under its import
  line, which grants in `skate.toml` its functions need ("Needs the program in
  `[commands] run` for `Command.configure`"), or that they need none.
- **The standard library has files in folders**, as a package does:
  `packages/skate/http/status.sk8` is `@skate.http.status`, and its
  page is `std/http/status`.
- **`skate doc` prints a file's page** from its doc comments, as
  Markdown: `skate doc src/lib/users.sk8`. The file's project (the
  nearest `skate.toml` above it) is checked first, as `skate check`
  checks it, and the page is titled by the file's import path
  (`lib.users`, or `@acme.billing.money` in a library); its links to
  the project's other files are relative to where their pages would
  sit (`../index.md#Shelf`). A standard-library file is named by its
  path the same way (`skate doc packages/skate/toml.sk8`), and `make
  docs` writes every such page into the version's folder, with a test
  checking the committed pages are current. Each heading in a doc
  comment now needs an id, `## Reading {#reading}` (E0770).
- **A program can read TOML.** `import @skate.toml [Toml];`, then
  `Toml.decode(Contents, text)` reads a hand-written file by
  `Json.decode`'s rules: tables into records or a `Map<string, …>`,
  arrays of tables into arrays of records, integers range-checked, an
  offset date-time into a `Timestamp`. Unlike JSON's, a TOML float is
  never read into an integer type, even `3.0`: the issue says to write
  `3`. Text that isn't TOML is an
  `InvalidToml` with a line, column and reason; a value that doesn't
  fit is a `DecodeError` with every issue. A local date, time or
  date-time is an issue, since Skate has no type for one yet. A `Json`
  or `bytes` field can't be read from TOML (E0416). There's no
  `Toml.encode`.
- **A program can run another, if `skate.toml` lists it.** `import
  @skate.command [Command];`, then `Command.configure('git')` and
  `git.run(['fetch', '--', remote])`, for a program in `[commands] run`
  (a profile's and a declared script's lists add to it). Arguments are
  a list, with no shell; the program gets only the environment it's
  given and starts in an empty folder it can't write to unless
  `directory` names one `[files]` lists; it's stopped, with what it
  started, at its `timeout`, the run's deadline or `maxOutputBytes`. A
  status other than 0 is an `ExitError`. `configure` can narrow a
  command: `fixedArguments` start every run's arguments (end them with
  `--` and whoever runs it gives only values), and a `directory` fixes
  the folder every run starts in or inside. An `environment` variable
  starting with `LD_` or `DYLD_` is refused. A program, once started,
  is outside every check Skate makes, and listing one grants whatever
  it does with any arguments, so hand a package a function that runs
  one thing, or a narrowed command, not the whole one. `skate check`
  refuses a program written in the code that isn't listed (E0769), and
  `skate check app.sk8r` lists the programs. Under `skate test` no
  program starts: a test answers a command's runs with
  `interceptCommand(command, handler)` from `@skate.test`. A package
  that names one needs the `commands` capability, which replaces the
  unused `process`.
- **`==` or `!=` on a record type written in braces warns** (L0021):
  it compares every field the values hold, which can be more than the
  type lists. Compare the fields you mean, `user.name == 'ann'`, or
  convert both sides to a named type first.
- **A test for a record type written inline is structural.** `shape
  is { radius: integer }` and the arm `round: { radius: integer } =>`
  match a value that has each field, holding a value of the field's
  type, and narrow it to that record type. Among named types the
  checker decides which have the fields (`Circle` on `Circle |
  Square`) and tests their tags, so `match` coverage and what's left
  after a failed test follow; a `Json` is checked as `readAs` reads it
  and a type variable's value by its fields, as the program runs. On
  `{ x: integer } | null` the test means "isn't null": it was never
  true before, so `match` silently took `else`. A record type that
  can't be checked as the program runs is refused (E0523: a `Json`
  tested for one that isn't plain data, or a type variable for an
  opaque field such as a `Timestamp`), and one no alternative can have
  is a warning (L0022).
- **`skate check` no longer overflows its stack on an alias that is its
  argument.** With `type Same<$T> = $T;`, `Same<{ x: integer }>` is the
  record itself, and naming the record by it in a message named the
  argument the same way, without end.
- **A value held as an anonymous record type is written out with only
  the fields that type lists.** `(user: { name: string }) =>
  Json.encode(user)` given a `User` wrote its `passwordHash` too, and
  so did `setJson`, `setForm`, `Json.fromData`, `Map(record)` (and so
  `Query` and `Headers`) and an error's report in the log. A field's
  type now comes from the type the value is held as, so a wider
  value's `Timestamp` is written as an instant rather than a number.
  A multipart `setForm` matched a narrowed
  value's fields by position, and now matches them by name.
- **Record fields take defaults**, `theme: 'light' | 'dark' = 'light'`,
  on named record types and record types with no name: a field left
  out of a value being built, or of one being decoded (a database row
  included), takes its default, run each time, after the fields
  written and before the setters. A subtype may give an inherited
  field a new default by declaring it again with the same type. New
  diagnostics: E0172 (a default without the field's type), E0229 (a
  getter written as a default), E0230 (a default reading another field
  or a local name), E0231 (a default on a requirement or a hook), and
  the warning L0020 (a default in a type test, which does nothing).
- **The standard library's records have defaults** where the value
  means "nothing" or is one the library already applies, so a
  hand-built `Request({ method, url, params })` no longer writes its
  `headers`, `body` or `clientAddress`, nor a `Url` its `query` and
  `rawQuery`; a `Response`'s `status` is 200, an error's optional
  `code` or content type `null`, a handler's functions `null`, an
  `Application`'s `onStart` does nothing, and a `DecodeError`'s
  `truncated` is `false`. A field added to an exported standard record
  from now on has a default.
- `json.readAs(T)` now runs a type's setters, as every other decoder
  does.
- **Files, in `@skate.io`**: `FileReader.open(path)` and
  `FileWriter.open(path, mode)` read and write bytes (`readAll()`,
  `readLine()`, `write(data)`, `flush()`), and `File.remove(path)`
  removes a file. `mode` has no default, and each is safe when runs
  race for a file: `'create'` refuses a file that's there, atomically,
  so of two runs one wins; `'replace'` writes a hidden file and renames
  it over the old one when it's closed, so a reader never sees part of
  it and a run that panics leaves the old file; `'append'` hands each
  write to the system whole, so lines from two runs never mix.
  (`'truncate'`, which `main` had for a while, is `'replace'`, and the
  fix says so.) Every path goes through `[files]`: a path that isn't
  listed is an `OpenError` or `RemoveError` whose reason is the line to
  add, and `skate check` finds one written in the code (E0719, which
  covered only databases). `close()` can't fail, so it's deferred; a
  file left open is closed, and written out, when the run ends. A
  package that opens or removes a file needs the `files` capability.
- **File uploads: `decodeForm` reads `multipart/form-data`**, which a
  form with a file input sends, instead of refusing it with 415. A
  file arrives in a field of the new `FormFile` type, `{ clientName,
  clientType, contents }`, held in memory within `limits.body`:
  `FormFile`, `FormFile | null = null` for an input that may be left empty
  (never a file of no bytes), or `FormFile[]`. `clientName` arrives as
  the browser sent it, so store a file under a name the app makes.
  A `FormFile` field sent urlencoded is an issue saying to add
  `enctype="multipart/form-data"` to the form; a body with no
  boundary, one cut short, or one of more than 1,000 parts is an
  `InvalidForm`, whose message now reads `the body isn't a form that
  can be read: …, at byte …`. `setForm` writes multipart when its
  record holds a `FormFile`, so a test builds an upload with it, and
  it now refuses a `Map`, which no form can read back.
- **A test's folder holds the folders `[files]` lists, and the files
  it declares.** Under `skate test`, every folder entry (`uploads/`) is
  made, empty, in each test's folder, and `test(name, files = Map({
  'photos/cat.png': embedFile('test/fixtures/cat.png') }), body)` puts
  those files there before the body runs, so a test can read a file the
  program may only read. The body still runs under the grants as they
  are: nothing the program calls gets round `[files]`. A declared path
  outside the test's folder, or one `[files]` doesn't let the code
  open, fails the test saying why.
- **Names may use letters from any script**: `café`, `Élève`, `名前`,
  `नाम`, with the marks (accents, vowel signs) and digits that go with
  them after the first character, as Unicode's `XID_Start` and
  `XID_Continue` say. E0011 no longer refuses a letter outside ASCII;
  it now covers a name that starts with a mark on its own, and a
  number written in another script's digits. A name is its composed
  form (NFC), so `é` typed as one character and as `e` plus an accent
  is one name, and `skate fmt` writes it composed; the text of a
  string is never changed. Compatibility forms of letters (full-width
  `ｕｓｅｒ`, the ligature `ﬁ`, mathematical `𝐱`) are refused in a name
  (E0019) and `skate check --write` writes the ordinary letters; an
  invisible letter inside a name (a zero-width joiner, a Hangul
  filler) is E0018. File and folder names in
  an import path may use them too (`import lib.élèves [Élève];`),
  composed when read from disk; two files whose names compose to one
  are refused. So may a route's `:placeholder`, a regex group, a
  command-line option and a `.mf2` key, which E0746 no longer refuses
  for a letter outside ASCII. An incoming JSON, form or query key is
  still matched exactly, and a decode error says when a key is the
  field composed differently or in look-alike letters.
- **`skate fmt` measures a line in the columns it takes on screen**,
  not in characters: a Han character or a wide emoji takes two, a
  combining accent none. A file with wide characters, in strings
  especially, may wrap differently the next time it's formatted.
- **Two declared names that look the same are refused** (E0228):
  `paypal` beside `pаypal` with a Cyrillic `а`, or a look-alike of a
  standard library name such as `Rеsponse`. Two ASCII names are never
  a pair. A single name that mixes Latin with look-alike letters of
  another script (`аdmin`) is a warning, L0019. An unknown name, or a
  field the type lacks, says when it looks like one that exists, or
  when a quoted key spells a field with its letters composed
  differently.
- **Names may be made of emoji**: `🚀`, `👍🏽`, `🇫🇷🇩🇪`, `👨‍👩‍👧`, `$📦`,
  each one of Unicode's recommended emoji. A name is letters or emoji,
  never both: `deploy🚀` and `price➖discount` are refused (E0026). A
  skin tone or flag letter on its own, a joined pair Unicode doesn't
  list, and the keycaps (`1️⃣`) aren't emoji names (E0027). An emoji
  typed without its variation selector (`❤`) is the same name as with
  it, and `skate fmt` writes the full form. `👍` and `👍🏽` are
  different names that one program can't both declare (E0228).
  Diagnostics underline an emoji as wide as it shows. An emoji can't
  name a regex group (E0684).
- **`string` has `slice(start, end)`**, counted in code points as
  `length` and `indexOf` are, so `'héllo'.slice(1, 4)` is `'éll'` and
  a cut never lands inside a character's bytes. It has the array's
  rules: an `end` past the last character stops there, and a negative
  index panics. A cut can still split a grapheme, such as a flag.
- **A request says who sent it, behind a proxy too**:
  `request.clientAddress` is an `IpAddress`, the peer that connected,
  or `null` over a Unix socket. A forwarding header is never read
  unless the profile names the proxies:
  `[profiles.production.http] trustedProxies = ['127.0.0.1',
  '10.0.0.0/8']` (addresses, ranges, or `'unix'` for the server's own
  socket) with `forwardedHeader = 'x-forwarded-for'` or `'forwarded'`.
  From a trusted proxy the header is read from the right, past every
  trusted address, so a client can't choose its own; and
  `x-forwarded-proto: https` (or `proto=https`) makes `url.scheme`
  `'https'`. A dual-stack socket's `::ffff:192.0.2.1` is read as
  `192.0.2.1`. The first header ignored from an untrusted peer is
  logged once, with the lines that would trust it. `skate.toml`
  refuses an entry that isn't an address or a range, `0.0.0.0/0` and
  `::/0` (E0703), either setting without the other (E0768), and both
  under the top-level `[http]` (E0704); a reload applies a change.
  `Request.create(…, clientAddress = …)` sets it in a test.
- **IP addresses, in the new `@skate.network`**: `IpAddress.parse(text)`
  reads IPv4 or IPv6 into one type, or gives an `InvalidAddress`
  saying what to write instead (a zone such as `%eth0`, brackets, a
  port and a leading zero are refused). `{address}` writes it back in
  RFC 5952's canonical form, `address.bytes` is its 4 or 16 bytes and
  `address.version` its family; `==` compares addresses, and `<` puts
  IPv4 first, then numeric order. An IPv4-mapped address stays IPv6.
  L0009 and `fromHex`'s `InvalidHex` name `IpAddress.parse` for text
  that reads like an address, and colon-separated hex pairs
  (`'89:50:4e:47'`) get the spaces written for them.
- **Markdown, in the new `@skate.markdown`**: `renderMarkdown(text,
  topHeading = 1)` renders CommonMark, with tables, strikethrough and
  task lists, as `Html` for a page, such as a README under a page's
  own `<h1>` (`topHeading = 2`). It's safe for text from anyone: HTML
  in the text is shown as text, a link whose URL a URL hole would
  refuse (`javascript:`, `data:`) is its text alone, and an image
  loads only from an `https` or relative URL. A heading that ends in
  `{#id}` gets that `id` (`## Field defaults {#field-defaults}`). An
  id is ASCII letters, digits and `- _ . $ @ ( ) , [ ]`, so the ids
  `skate doc` gives an item (`{#Message.setHeader}`, `{#$Item[].map}`)
  work, and the std pages' item links go to their headings; other
  braces (`{.class}`, `{#a b}`) are shown as text, a repeated id stays
  on the first heading, and no id is ever generated.
  `linkHeadings = true` ends each heading with an id in a link to
  itself (`<a class="heading-link" href="#id" aria-label="Link to this
  section">#</a>`, with `[` and `]` written `%5B` and `%5D`), for a
  stylesheet to show on hover, and
  `listHeadings(text, topHeading = 1)` gives the headings in order,
  each a `Heading` with its level, plain text and id (`null` where
  `renderMarkdown` gives none), for a page's table of contents.
- **QR codes, in the new `@skate.qr`**: `QrCode.encode(text,
  correction = 'medium')` makes the smallest code that holds the text
  (UTF-8 in byte mode, versions 1 to 40), or a `QrTooLong` saying how
  far over it is, and `code.toSvg()` draws it as `Html` for a page, so
  a TOTP setup page needs no JavaScript: `examples/two-factor` is one.
  `modules` is the grid itself.
- **An embedded file by a pattern**, for frontend builds that put a
  content hash in each name: `embedFile('assets/app.*.css')` embeds the
  one file the pattern matches, where `*` stands for any characters
  within one part of the path, never `/`. No match (E0766) or more
  than one (E0767) is a `skate check` error saying what's there.
  `file.path` is now the path read, and the
  new `file.name` is its last part, so `` routes.addFile(`/{css.name}`,
  css, immutable = true) `` serves it under its own name, as a fixed
  route `skate check` still reads for conflicts and `skate routes`
  lists. `immutable = true` sends `Cache-Control: public,
  max-age=31536000, immutable` instead of `no-cache`. In development
  the server watches the pattern, not the file it last matched, so a
  new build's file is picked up with no restart, and so is a message
  catalog added beside the others for `addMessages`.
- **Steps and route groups.** A step is a handler with a `next:
  Handler<UserContext>` before its context: it can answer without
  calling `next`, run code after it, `.catch` what it returned, and
  call it with a context the app declares (`type UserContext extends
  Context = { user: User }`). `routes.addStep(requireUser)` runs it
  around the routes added after it, in the order the steps are
  written, so a handler that takes a `UserContext` can only be added
  below the step that makes one; a request no route takes runs no
  step. `routes.addRoutes(group, prefix = '/admin')` adds a group's
  routes, inside its own steps, under a prefix of fixed segments
  (E0765), judged with the table's for precedence and conflicts (E0692
  across groups); the group's routes keep its `checkOrigin`. A
  handler, group or step whose context no step above it makes is E0728,
  naming the steps in scope that do, in order. `Routes` now takes two
  type arguments, `Routes<$Given, $Inner>`, the second defaulting to the
  first, so `Routes<Context>` still means what it did.
- **An alias may take type arguments**: `type Step<$Context> =
  (context: $Context, count: integer) => integer;`, and `Step<string>`
  is that function type with `string` filled in, interchangeable with
  it both ways. Every variable must be used (E0763), an alias can't
  refer to itself, its variables have no defaults, and a wrong number
  of arguments says how many it takes, where it used to be accepted at
  the declaration and refused at every use as not generic. Messages and
  hover show an alias as the code they're about wrote it, with what it
  stands for where that matters. Calling one, `Step(value)`, is E0764.
  `@skate.http` exports `Handler<$Context>`, the type of a handler
  given that context.
- **Translated messages, `@skate.i18n`.** `Translator.create(default,
  complete, fallback).addMessages('i18n/pages')` reads the `.mf2`
  message catalogs `i18n/pages.<locale>.mf2` when the program is
  compiled, checking every message across the languages, and
  `translator.matchLocale(header = …, preferred = …)` gives the
  messages in the language that suits a visitor (`Accept-Language`
  with likely scripts, `fallback`, then the default) as typed
  templates: `t.entry.count.fill({ count })`. A message's `.match`
  chooses its variant by the language's plural rules (CLDR, through
  ICU4X) or by a string, and may be filled one placeholder at a time;
  numbers are written as the language writes them, placeholders are
  isolated as MessageFormat does, and markup is filled with the code's
  own tag (`` link: html`<a href="/rules">{$content}</a>` ``). A
  language served with gaps is announced when the program starts.
- **`skate check --translations[=missing|all]`** reports a program's
  translations: each partial language's missing messages with what
  they fall back to, or each `--locale`'s every message side by side,
  narrowed by `--match` and by prefix, and as data with `--format
  json`.
- Rendered strings (test failures, `skate run`'s result, a value in an
  error report) show characters a reader can't see, such as the
  isolates a translated message puts around a placeholder, as escapes:
  `'\u{2068}Ada\u{2069}'`.
- **`docs/0.3/learn/skate-for-javascript.md`** lists where Skate is close to
  JavaScript and TypeScript but spelt differently (`contains`, `test`,
  `Json.decode`, `== false`, `{}` in templates, `fetchAll`, `readAs`,
  `divideWhole`, …), and `docs/0.3/language/syntax.md` states the naming rule:
  every function's name starts with a verb.
- **`skate run` runs a script**: a `.sk8` file that exports `main`,
  named by its path, by its name under `[scripts.<name>]` in
  `skate.toml`, or by name in a `.sk8r` (`skate run app.sk8r prune`).
  `main`'s parameters are the command line (positional without a
  default, `--name value` with one; `--help` from the signature and its
  `///` comment), and a line that doesn't fit runs nothing (status 2).
  It exits 0, 1 for a failure, panic or limit (reported as a log entry),
  or by the signal for SIGINT and SIGTERM; it runs in the profile's
  working directory under its memory limit and no time limit. A
  declared script gets grants of its own, `[scripts.<name>.files]` and
  `.network`, and is built into the `.sk8r`, which `skate check
  app.sk8r` lists. New errors: E0736 (a `main` parameter the command
  line can't give), E0737 and E0738 (a declared script with no file or
  no `main`), E0739 (a script's `main` returning a value).
- **`skate run -d` runs a script in the background**, returning once
  it's ready (its arguments read and its top-level values computed), or
  reporting in the terminal why it couldn't start. Its files are named
  in `[scripts.<name>.daemon] logFile` and `pidFile`, or with `--log`
  (required) and `--pid-file`; a flag for a file the table names is
  refused. The log's last line says how it ended.
- **A file may start with `#!/usr/bin/env skate-run`** to run as a
  script; such a file must export `main` (E0024, reworded).
- **`@skate.io` has `print`, `stdout` and `stderr`**, the streams as
  `Writer`s with `write`, `writeLine` and `flush`. Standard output is
  line-buffered and standard error unbuffered, and neither splits a
  log line.
- **`skate serve` and `skate build` compile only the files the
  entrypoint reaches by import**, followed file by file into packages
  too, instead of every file under the source root. A file nothing
  imports, a test file among them, no longer stops the server or the
  build with an error in it, and isn't shipped in the `.sk8r`; a
  package nothing imports isn't recorded in it. `skate check` still
  checks every file and reports it, and `skate test` loads the test
  files and what they import. `skate check app.sk8r` lists the source
  files a build holds (`Source`; `sources` in the JSON). Watching
  rebuilds only when a file the entrypoint reaches changes.
- **Routing cost no longer grows with the number of routes.** A
  `Routes` table is indexed in a tree of its patterns' segments the
  first time it's dispatched, so finding a route costs in proportion to
  the path's segments, and a path no route's first segment matches is
  turned away without trying any. Which route takes a request is
  unchanged.
- **`dispatch` checks a request's origin once a route has taken it**,
  not before: a cross-origin request for a path no route has is now
  `NotFound` (404), and one for a method the path has no route for
  `MethodNotAllowed` (405), rather than `Forbidden` (403), and neither
  is logged as a refusal.
- **Under the development profile, `skate serve` watches the project
  and rebuilds on every change**: `skate.toml`, the `.sk8` files under
  the source root (a new import needs no restart) and the files
  `embedFile` names, in the foreground and with `-d`. A change reloads
  the server as SIGHUP does, once the files have been quiet for 150 ms,
  and logs one line (`reloaded in 84ms after src/index.sk8 changed:
  …`). While the latest build fails, every request gets a page showing
  the errors (JSON for a client that doesn't ask for HTML) until a save
  fixes it; a `skate.toml` change that needs a restart gets a page
  naming the setting. Production never watches.
- **A Postgres query cancelled for running out of time is cancelled
  from a thread of its own**, with 5 seconds to reach the server
  rather than 250 ms, so a database far away or behind TLS still hears
  it, and the request's answer no longer waits for it. A cancel that
  doesn't arrive is a warning in the log, where the query may still
  be running.
- **Under `interceptChannels()`, a publish on Postgres goes through the
  database**, so a test hears it when Postgres delivers it: inside a
  transaction at commit, not at once, and never if it rolls back; the
  same text twice in a transaction once. Such a test needs the
  database to be there. A test of a Redis channel is unchanged.
- **A private `main` in the entrypoint is warned about (L0002)** like
  any other unused function: the server reads `app` and never calls
  it, so it's left over from before `app`.
- **Sessions on WebSocket connections**, in `@skate.session`, still
  plain Skate. `sessions.read(socket.request)` reads the session live
  in any of a connection's runs. `sessions.updateExisting(request,
  change)` changes a session that exists where no cookie can be sent,
  such as an event; with none it fails with the new `SessionEnded`.
  `sessions.guard(handler)` wraps a `WebSocketHandler` so its
  connections close with 3000 (`session ended`) when the session ends
  (sign-out, `renew`, its `lifetime`, or its going from the backend,
  found within the hour), and keeps an open connection's session from
  going idle, never past its `lifetime`; `sessions.guardStream(handler)`
  does the same for an event stream's `EventStreamHandler`, which ends
  rather than closing with a code. `SessionStore.create` gains
  `endedChannel`, the `Channel` an ended session is announced on so
  other processes close their connections too: on a `Redis` backend
  it's `skate:session-ended` on that server unless given another;
  elsewhere none until given one, and other processes' connections
  close at their next check.
- **Recording a session's use no longer undoes a change made
  meanwhile.** A read that recorded a use saved what it had read, with
  the new time, and could put back what a request changing the session
  had just saved; it now takes the session's lock only if it's free,
  reads the session again, and skips the record when the lock is busy.
- **Taking a lock with no wait on a key the run already holds is
  `LockBusy`**, as for a key another run holds, from `Lock.acquire`
  and `cache.lock` alike. Waiting for one still stops the run.

- **Channels, in the new `@skate.channel`**: a message published on a
  Redis channel runs a function in every process subscribed to it.
  `Channel.configure(cache, 'prices_changed')` describes one (no I/O;
  `pattern = true` for a Redis glob); `channel.subscribe(context,
  onMessage, onMissed)` runs `onMessage(message, context)` for each
  message, a `ChannelMessage { channel, text }`, one at a time in the
  order they arrived, each as a short run of its own, and
  `onMissed(channel, context)` whenever messages may have been lost (a
  dropped connection, falling more than `subscriptions.buffer` behind,
  a message too large or not text, Redis unreachable as `subscribe`
  was called). `onMissed` is required. `unsubscribe()`, `subscribed`
  and `publish(text)` complete it. Delivery is at most once and every
  subscribed process runs the handler, so a subscription handler does
  what every process must each do, and work that must happen once is a
  job. A subscription belongs to the version that made it: one made in
  `onStart` runs once `onStart` returns `ok`, both versions run during
  a reload's overlap, and the release line names what the old one
  dropped (`version 1: 1 subscription was dropped (prices_changed)`).
  `interceptChannels()` in `@skate.test` keeps a test's publishes in
  the test, running its subscribers at once, and `loseMessages(channel)`
  runs `onMissed`.
- **Channels on Postgres**: `Channel.configure(db, 'jobs')` on a
  Postgres `Database` is a `LISTEN`/`NOTIFY` channel, so an app already
  on Postgres gets pub/sub with no Redis to run, and a trigger's
  `pg_notify('jobs', NEW.id::text)` reaches it with no Skate on the
  sending side. The name is taken as written (`LISTEN "jobs"`), 63
  bytes at most, with no patterns. `publish` is `pg_notify` on the
  run's own connection, so inside a transaction it's sent at commit and
  not at all on rollback; a name and text over 7,900 bytes together is
  a `PublishError` before anything is sent. Each process listens on
  one connection of its own per database, which must reach Postgres
  itself: through PgBouncer in transaction mode it hears nothing. A lost
  connection is a warning (`the listening connection to … was lost`), a
  reconnect, and `onMissed` for its channels, as on Redis. A SQLite
  `Database` is still refused, the message now naming Postgres too.
  A query that runs `LISTEN` itself is now a `QueryError` on Postgres:
  its connection would go back to the pool still listening, where
  nothing reads it; subscribe to the channel instead.
- **A Redis command in a request no longer fails with the memory limit
  when the request had let go of values older than its run**: the room
  a native asks for before it allocates was counted as none.
- **`Timers` and `Shared` in `@skate.process`**: how code runs later,
  and one value the process keeps between runs. `timers.set(key, at,
  context, run)` calls `run(context)` at `at` as a run of its own, once;
  setting a key again replaces its timer and `cancel(key)` forgets it.
  `Shared.create(initial)` holds one `Data` value that `get` reads and
  `set` replaces for every run on every worker, counted under `[limits]
  shared`. Both belong to the version that made them: a reload's old
  version keeps running its timers until it's released, and the log
  then names the ones it dropped (`version 1: 2 timers that hadn't fired
  were dropped (reminder:17, reminder:18)`); the new version starts its
  `Shared` values from `initial`. What a version always wants, its
  `onStart` sets. `advanceTime(by)` in `@skate.test` moves a test's
  clock, running the timers that come due, and `Timestamp.now()` follows
  it. `examples/reminders` is the pattern for a timer a request asks
  for: a row is the truth, and one timer sweeps the table.
- **WebSockets in `@skate.http`.** A `GET` handler accepts one by
  returning `response.upgrade(request, handler, context, state)`, which
  checks the handshake and always its `Origin` (against the request's
  own host and `[http] trustedOrigins`; refused with `Forbidden`), and
  picks a subprotocol from `protocols`. The handler is a plain record
  built by `WebSocketHandler.create(onOpen, onTextMessage,
  onBinaryMessage, onClose)`, each optional; each runs as a short run of
  its own, one at a time per connection, given the `WebSocket`, the
  state the last one returned and the context, the state any `Data`
  and capped by `websockets.state`. `onTextMessage` is given a `string`
  and `onBinaryMessage` the message's `bytes`, and one connection can
  carry both, in order. A failure, or a state over the cap, is logged
  and closes the connection with 1011; a message of a kind with no
  function for it closes it with 1003. `socket.sendText`, `sendJson`,
  `sendBytes`, `close(code, reason)`, `request` and `id`; `CloseCode`
  names the codes, and one that can't be sent (E0433) or a reason over
  123 bytes (E0434) is an error when written in the code. A message
  counts against its run's `[limits] memory`. `connectWebSocket(app,
  request)` in `@skate.test` drives a connection with no server:
  `sendText` and `sendBytes` run the handler there and then, and
  `received()` (text), `receivedBytes()` and `closed` say what came
  back. `response.answer` sends an `UpgradeRequired` as a 426 with the
  headers a handshake needs.
- **`ConnectionGroups` in `@skate.http`** send one message to many
  WebSocket connections with no run per connection: a send appends it
  to each member's queue, and the server's own threads write it.
  `ConnectionGroups.create()`, made at the top level and passed in the
  context; `add(connection, name)` and `remove(connection, name)`;
  `sendText(name, text)` and `sendJson(name, value)`, in one order for
  every member, a member more than `websockets.buffer` behind closed
  with 1013 while the others still get it; `close(name, code, reason)`
  and `closeAll(code, reason)`; and `count(name)`. A name is any text up
  to 255 bytes, and a connection leaves its groups when it closes.
  Nothing is shared with another process, and each version of the
  program has its own. A `WebSocketClient` in a test now reads what was
  sent to it from elsewhere, and a close sent that way, when the test
  next uses it.
- **Event streams (server-sent events) in `@skate.http`**: a `GET`
  handler answers with `response.setEventStream(request, handler,
  context, state = {})`, a `text/event-stream` response the server
  keeps open on its own threads with no worker waiting on it, for a
  browser's `EventSource`. `EventStreamHandler.create(onOpen, onClose)`,
  both optional, run as short runs of their own with the
  `EventStream`, the state (held to `websockets.state`) and the context;
  `stream.sendText(text)` and `stream.sendJson(value)` write one event
  each (a `data:` line per line of the text), `stream.close()` ends it,
  and `stream.request` and `stream.id` are the stream's own. The server
  writes a `retry:` of one to five seconds, different per stream, and a
  comment line after `eventStreams.ping` with nothing sent; a client
  more than `eventStreams.buffer` behind, or one that reads nothing for
  `ping`, is dropped, and one stream past `eventStreams.maximum` is
  answered 503. **`ConnectionGroups.add` and `remove` take a
  `WebSocket | EventStream`**: one group feeds both kinds, with no run
  per member, and its `close` ends a stream. A reload ends the old
  version's streams as it closes its WebSockets, and a shutdown every
  stream; the startup log sizes them (`event streams: up to 1024, at
  most 278MB (6MB when idle)`). `connectEventStream(app, request)` in
  `@skate.test` reads one as a browser would: `received()`, `close()`,
  `closed` and `response`.
- **Groups of connections across processes, in the new
  `@skate.broadcast`**: `Broadcast.create(channel)` joins this
  process's groups to every other process's through a `Channel`, on
  Redis or Postgres (with none, it's this process's only).
  `add(connection, group)`, `remove`, `count`, and `sendText(group,
  text)` and `sendJson(group, value)`, which publish one envelope that
  every process, this one included, forwards to its own members in one
  run, and return the publish's `Result<void, PublishError>`. It
  listens from the first `add` in a process, and when messages may have
  been lost it closes every connection with 1013 (`missed messages`),
  so clients reconnect and read where things stand. It's plain Skate,
  built from `ConnectionGroups` and `Channel`, to copy and change when
  a program wants another policy. Worked examples: `examples/progress`
  (a progress bar over event streams, on Postgres) and `examples/chat`
  (a chat over WebSockets with sessions, on Redis), beside
  `examples/inbox`, a channel per user built from the same primitives
  with nothing from this library; the back office moved to
  `examples/backoffice`.
- **Where a standard-library type made by its own `create` is expected
  and another type is given** (E0304), the help now says to make one
  with it (`EventStreamHandler.create(…)`), rather than to build the
  record by hand or declare a type that extends it.
- **The server can hold WebSocket connections**, on its own threads
  with no worker waiting on them. `[profiles.<name>.websockets]`
  limits them: how many are open at once (one more handshake is
  answered 503), the largest message (over it: 1009, as the fragment
  that passes it arrives), the largest state, what may wait to be sent
  to a slow client (past it: 1013) and the ping interval. All five are
  read only as the server starts, so a reload that changes one is
  refused. The startup log says what they could take: `websockets: up
  to 1024, at most 278MB (6MB when idle)`; `skate check` on a `.sk8r`
  lists them per profile. On shutdown each connection is sent 1001 and
  given until `shutdown_timeout` to answer, and the warning about what
  was left open now counts it.
- **A reload closes the old version's WebSockets with 1012**, spread
  evenly over ten seconds (or `shutdown_timeout`, if that's shorter) so
  the clients don't all reconnect at once, each after its run in
  flight, with its `onClose` on the old version, which is let go of
  once the last has gone. New handshakes go to the new version at once;
  a reload that fails closes nothing. The reload line counts them:
  `closing 3,412 connections of version 1 over 10s (code 1012)`. A
  shutdown runs each connection's `onClose` (with 1001) within
  `shutdown_timeout`.
- **A WebSocket's log lines all carry its handshake's reference**, and
  with `log.requests` on it gets two of the server's own: the handshake
  (`GET /chat 101 2ms`) and its end (`GET /chat closed 1000 after
  12m31s: 48 received, 310 sent`).
- **`skate serve status` shows what the server is doing**: the workers
  busy, the requests waiting, the WebSockets and event streams open
  (`3412 open of 10000 (3398 WebSocket, 14 event streams)`, the maximum
  being both tables' together; `eventStreams` beside `webSockets` in the
  JSON), the groups and their
  members, the connections closed for falling behind, the timers waiting
  and the subscriptions, and how long ago they were counted. The server
  rewrites them beside its pid file every five seconds, as
  `<pidFile>.status`. In `--format json` they're the `server` object's
  new `counts` (`null` when it isn't running): an addition to the
  document, whose `schemaVersion` stays 1.
- **`skate init <directory>` starts a project**: a web app (an HTML
  page, a JSON endpoint, a stylesheet and their tests), or with
  `--kind library --name @scope.name` a library. What it writes passes
  `skate check` and `skate test` as it is, and a web app serves at
  once. It never replaces a file: a directory that's already a project,
  sits inside one or holds a file it would write is refused before
  anything is written (E0730 to E0734).
- `skate serve` and `skate build` on a library say it's a library,
  with nothing to serve, instead of asking for an `app`; `skate build`
  no longer writes a `.sk8r` of one.
- **An application's `onStart` runs once per version, before its first
  request**: after the top-level values are computed, as a run under
  `[limits] time` and `memory`, in each process, and again for the
  version a reload loads. It's for what a version needs done once,
  such as creating a table. A failure in it fails the load: `skate
  serve` (and `skate serve -d`, in the terminal) doesn't start, and a
  reload keeps the old version serving; the log gives the error, and
  where it failed, after "the application's `onStart` failed".
- **A running server reloads** on SIGHUP or `skate serve reload`: it
  reads `skate.toml` again (a `.sk8r` from the disk), compiles the
  project and computes the top-level values while it goes on serving.
  Running requests finish on the old version and new ones run on the
  new; the old version's constants and pooled database and Redis
  connections are let go after its last request. A reload that fails
  (an error in the code or the settings, a top-level value that fails,
  constants over `[limits] shared`) keeps the old version serving and
  logs why. A `skate.toml` that changes a setting read only as the
  server starts (`server.address`, `server.workers`, `server.queue`,
  `server.shutdown_timeout`, `limits.time`, `limits.body`,
  `workingDirectory`, the `[daemon]` files) is refused, naming each; restart to change
  those. `skate serve reload` compiles the project and compares those
  settings first, and sends SIGHUP only when it finds nothing wrong; it
  exits with 3 when no server is running. A server with a `pidFile`
  records the settings it started with beside it, in
  `<pidFile>.settings`. The startup line names the code it runs
  (`version 1, code 0b44e1d97a2c`).

- `skate serve -d` runs the server in the background, and returns once
  it's serving, or says why it couldn't start, as the foreground would,
  and fails. It needs two files in the profile,
  `[profiles.<name>.daemon] pidFile` and `logFile`, and gives the lines
  to add when they're missing (E0722). The server writes its log, and
  anything else it prints, to `logFile`; SIGUSR1 opens the file again
  after log rotation has moved it.
- A server started with `-d` rotates its log itself with
  `[profiles.<name>.daemon] rotateLog = '1d'` and `keepLogs = 14`: every
  so many hours that divide a day, or whole days, on boundaries counted
  in UTC. The old file is renamed for its period
  (`app.log.2026-11-16`, hourly `app.log.2026-11-16T09`), compressed to
  `….gz`, and those beyond `keepLogs` deleted. Another interval is
  refused, listing the ones that work (E0723); `keepLogs` is required
  with `rotateLog`, and neither works alone (E0724). A reload applies
  them from the next boundary. Use this or logrotate, not both.
- A profile's `pidFile` is written whenever it's set, in the foreground
  too, and locked while the server runs: a second server with the same
  file refuses to start, naming the first, and a file left by a server
  that stopped without removing it is replaced.
- `skate serve stop` stops the server and waits for its running requests
  to finish; `skate serve status` says whether it's running, for people
  or with `--format json`, exiting with 0 if it is and 3 if not; both
  find it through `pidFile`.
- `skate serve` binds its address before it computes the top-level
  constants, so an address in use is reported without running any code,
  with what to change. It accepts connections only once its signal
  handlers are in place, so SIGTERM sent as soon as its port answers
  stops it cleanly instead of killing it.
- A handler that configures its own `Database`, `Redis` or `HttpClient`
  in every request, rather than at the top level, no longer makes the
  server grow: what the process kept for each request's handle is let
  go when the request ends. Connections are pooled by settings, so a
  `Redis` configured again with the same ones reuses the last request's
  connection instead of opening one per request and keeping it open.
- Handles of two kinds are never equal. A `Database` and a `Redis` held
  as one union (`Database | Redis`) could compare equal with `==`, and
  be taken for one key in a `Map` or one item in a `Set`, when each was
  the first of its kind a program configured.
- A record literal's fields, and a call's named arguments, are evaluated
  in the order they're written. They ran in the order of the field
  names and of the parameters, so in `{ second: log('second'), first:
  log('first') }` the call written second ran first. A parameter's
  default now runs after every argument written. Everything else was
  already evaluated left to right.
- A getter in the body of a type declared inside a function is a
  member, as a top-level type's is. Reading it was E0325, "no field,
  property or function".
- `>=` straight after a list of type arguments closes the list and
  then assigns: `constant tags: Map<string,string>=Map();` parses as
  `Map<string, string> = Map()`. It was two E0100 errors about `>=`.

## 0.2 (2026-11-16)

### Needs doing by hand

- **A program opens only the files `skate.toml` lists.** List each file
  under `[files] read = […]` or `write = […]` (write includes reading,
  creating and deleting); a profile adds its own under
  `[profiles.<name>.files]`. With no `[files]` section, a program opens no
  files at all. `skate check` names each database file written in the
  code and gives the lines to add (E0719); a path the program builds while
  it runs is refused when it's opened.
- **A declared profile sets `[limits] shared`.** It caps the memory
  shared across requests (the top-level constants each worker keeps, plus
  `bytes` such as embedded files, kept once), checked when the program
  loads; `skate serve` refuses to start over it (E0720). The default
  profiles use `'256MB'`.
- **A custom `SessionBackend` drops `extend` and gains `lock`.** The
  interface is now `load`, `save`, `remove`, `removeExpired` and
  `lock(self, key, wait): Result<Lock, Error>`; a read saves the whole
  session instead. `lock` keeps two requests from changing one session
  at once, among every process sharing the backend, failing with
  `LockBusy` when another still holds it: for a backend only one
  process uses, write
  `` constant lock = (self: MyBackend, key: string, wait: Duration): Result<Lock, Error> => { constant held = try Lock.acquire(`session/{key}`, wait); return ok(held); }; ``
- **A package that reads `profileName()` needs the `environment`
  capability**, and so does one that makes a `SessionStore`, which reads
  it. Apps are unaffected.
- **Some `html` template holes are refused that were accepted**, because
  escaping didn't make them safe: a hole after a fixed `javascript:` in
  any attribute, or after a scheme other than `http:`, `https:`,
  `mailto:` and `tel:` in a URL attribute (E0649); a hole after another
  hole and a `:`, as in `href="{a}:{b}"` (E0643); and a hole in a
  `<script>` or `<style>` inside SVG or MathML (E0635, E0636). Pass the
  value through a `data-*` attribute, or join a URL's parts in one hole.
- **`data-*` attributes are text, not URLs.** A hole in `data-url` or
  `data-src` is no longer scheme-checked or percent-encoded, so a script
  that puts one in `location` or an `src` must check it itself. Only
  the HTML standard's URL attributes are URLs: `href` and `src`
  anywhere, `action` on `<form>`, `formaction`, `cite`, `poster`, `data`
  on `<object>` and `xlink:href`.

### Moved for you by `skate check --write`

- `skate = '0.1'` becomes `skate = '0.2'`.
- `[http] destinations` moves to `[network] destinations` (E0701).

### Other changes

- A top-level constant is copied once per worker and kept between
  requests, instead of once per request, and embedded files are shared
  rather than copied. Reading a constant is never charged to a request's
  `[limits] memory`.
- The server uses `max(2, workers / 2)` I/O threads instead of two.
- A `<meta>` tag takes holes in `name`, `property` and `content` like
  any other attribute, so `og:title`, `twitter:title`, `csrf-token` and
  `theme-color` can be filled from data; only `content` beside
  `http-equiv` stays fixed (E0642).
- A hole that is the whole body of a `<script type="application/json">`
  or `<script type="application/ld+json">` takes plain data and writes
  it as JSON, with `<`, `>`, `&`, U+2028 and U+2029 escaped so it can't
  end the script: `<script type="application/ld+json">{recipe}</script>`.
  A hole in part of such a body is still refused (E0635), and its help
  now shows this form instead of a `data-*` attribute.
- A hole that starts a `<pre>`, `<listing>` or `<textarea>` keeps a
  newline its value starts with. The browser drops one there, so the
  template now writes a newline of its own before the hole.
- A bare `{` in CSS or JSON in a template is one error, saying to write
  `\{`, instead of three.
- `@skate.redis` writes Redis commands as `redis` templates and names a
  server with `Redis.configure`, listed in `[network] destinations` as
  `redis://` or `rediss://`, or a socket in `[files] write`.
  `cache.call(Type, command)` sends one and reads the reply as `Type`,
  failing with a `ConnectError`, a `CommandError` (Redis's error code,
  and the command with `?` for each value) or a `DecodeError`.
  `cache.pipeline(Type, commands, atomic = false)` sends several in one
  write and reads their replies, in order, into an array or a record by
  position; `atomic = true` keeps other clients' commands out from
  between them, but rolls nothing back (E0721 for a record without one
  field per command).
- `cache.lock(key, wait, queue = 4)` takes a `Lock` among every process
  that uses one Redis server (`SET key token NX PX lease`, given back
  by a script that deletes only its own token, at `release` or when the
  request ends). It holds while that one server stays up.
- `RedisBackend({ redis })` keeps sessions in Redis, one key each that
  Redis expires itself, under the server's lock; `SessionStore.create`'s
  `backend` also takes a `Redis`. Keep sessions on a server set to
  `maxmemory-policy noeviction`.
- A session whose backend can't be reached is a 500, no longer
  `SessionBusy` (429): only another request holding the session's lock
  is a reason to try again.
- A server certificate that Postgres or `rediss://` refuses is described in
  plain words, with what to do: signed by an authority this machine
  doesn't trust (name it with `sslrootcert` or `rootCertificate`), not by
  the one named, or for another name, instead of rustls's or macOS's own
  text.
