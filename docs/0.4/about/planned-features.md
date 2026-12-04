# Planned features

What Skate doesn't have yet. [*The language*](../language/syntax.md) describes the
language as currently designed; this file lists what comes after it.

- **Planned** features are part of Skate's direction: they will be
  designed and built, though the details may not be settled yet.
- **Possible** features have been considered but not committed to. Each
  one waits for real Skate code to show whether it's needed. Following
  "strict first, loosen later", adding any of them would only make more
  code valid.

## Planned {#planned}

- **Prebuilt programs and packages.** Skate is installed from source
  today ([Install](../learn/install.md)); a CI that builds each release
  will publish its programs, ready to run, and packages for package
  managers.
- **A package registry.** Packages come from git today
  ([Packages](../tools/packages.md)); a registry gives each release a publish time
  it vouches for, which `minimumReleaseAge` can trust as it can't trust a
  git tag's date. It will refuse a package with a path dependency, or
  named under `@local`, as `skate package` already refuses one from git.
- **Semantic versions checked from the exported API.** `skate package`
  compares a new version's exports with the last one's and refuses a
  breaking change that isn't a new major (`skate.lock` reserves the
  `api` field for it).
- **Compiled mode.** Native binaries for general-purpose and systems
  programming, built by `skate build` from a `main` entry point, most
  likely through Cranelift. Still to design: the memory model.
- **More for scripts** (`skate run` is built, [`skate run`](../tools/run.md)):
  limits of a script's own, as keys in its `[scripts.<name>]` table;
  short options and abbreviations, if asked for; `--dry-run` accepted
  beside `--dryRun`; catching a signal to finish a batch first; an
  executable `.sk8r`.
- **`skate check` reading `setLimits`** ([`setLimits`](../std/process.md#setLimits)
  is built): a literal time or memory past a profile's `maximum`
  reported before the program runs, against every profile, as a file
  path past `[files]` is (E0719). Today it panics where it's called.
- **More of `@skate.io`:** `stdin`, an in-memory buffer and the
  adapters over a `Writer` ([`@skate.io`](../std/io.md) has `stdout`,
  `stderr`, `print`, and files and folders); permissions other than
  the owner's, and copying a folder with `File.copy`.
- **Codec protocols**, one requirement bundle per boundary, declared by
  the format rather than by the language: `JsonCodec`, `SqlCodec` and so
  on, which is how a type that hides what it holds crosses a wire. Today
  the standard library's own types (`Timestamp`) are special-cased per
  boundary in the compiler, and the protocols replace that table with an
  open family. `Data` becomes the structural base case, with `JsonData`
  meaning "plain data structurally, with any opaque type resolved by its
  `JsonCodec`", and likewise per boundary. **Codec members are not
  hooks**: they follow Rust's orphan rule instead, so an implementation
  lives in the file of either the type or the protocol — a third-party
  `@skate.protobuf` may implement its codec for the standard library's
  `Timestamp` — and two files implementing one protocol for one type is
  a refusal. That is safe where operator glue was not, because a
  protocol member is reached only through a signature that names the
  protocol in a constraint, so what an expression means still never
  depends on which files are imported. An implementation written outside
  the type's file has only its public API to work from, which is why
  `Timestamp` exports the microsecond pair.
- **Translated messages, `@skate.i18n`.** Built, with `skate check
  --translations` ([*Translated messages*](../std/i18n.md#translated-messages)).
  Later: dates (they wait for time zones), `:currency` and
  `:percent`, Unicode names for keys outside ASCII, exchange with
  translation platforms (`skate build --emit xliff`), and selection in
  template literals.
- **Building URLs**: a `Url` from its parts with its query string
  encoded, for redirects and links. Reading one is built (`Url.parse`,
  [`@skate.http`](../std/http.md)).
- **More for iterators.** `map` and `filter` on an `Iterator`, lazy
  and giving an `Iterator` (it has only `toArray` today), and with them
  `Iterator.enumerate()`: each item with its count from 0, such as a
  database row's number, as `enumerate()` gives an array's items with
  their indexes ([*Collections and lookup*](../language/collections.md)).
- **Subset types.** `type Percent = integer where (value >= 0 && value <= 100);`
- **Streamed responses.** `response.stream((body: Writer) => …)`: the response
  holds a function, and the server calls it after `onRequest` returns, so a
  large body needs no second signature for `onRequest`. Waits for
  `@skate.io`.
- **Long-lived connections and background jobs.** Jobs run by a worker
  from a database-backed queue, beside WebSockets (with binary
  messages), event streams and their groups, which are built
  ([`@skate.http.websocket`](../std/http/websocket.md),
  [`@skate.http`](../std/http.md#event-streams)).
- **Worked examples** of what isn't the language's job: a test database
  (tests build their own `Database.configure('sqlite::memory:')` and
  context).
- **More from doc comments.** `skate doc` writes one file's page; next,
  every page of a project at once, into a folder, the documentation as
  JSON (`--format json`), links from a project's page to the published
  standard-library pages, ```` ```sk8 ```` examples run as tests, and
  pages rendered as HTML, with raw HTML in a comment shown as text.
- **Subresource Integrity for what a page loads.** A [`ResourceUrl`](../std/html.md#resource-urls)
  says where a script or stylesheet comes from; a hash of the file it
  should be (`integrity`) would say what it is, so a changed file on a
  listed CDN isn't run.
- **More for rate limits and blocked addresses.** Built:
  [`@skate.ratelimit`](../std/ratelimit.md) and
  [`[http] blockedCidrs`](../tools/skate-toml/http.md#blockedCidrs).
  To come: a token bucket for API quotas, a ready-made step for a
  route, `RateBackend.fromDatabase` for several servers with Postgres
  and no Redis, the counts in `skate serve status`, a cap on
  connections per address, an `allowedAddresses` beside the blocked
  ones, and `skate serve block <address>` over the control socket.
- **A block list the program adds to (possible).** A request blocking
  its own address, with a reason and an expiry, enforced by the server
  before `onRequest` and kept in a file, a database or Redis
  (`BlockList.create(backend)`, `add`, `remove`, `find`, `list`). Not
  built, since a limiter with a long window already marks an address
  as bad ([*Marking an address as bad*](../std/ratelimit.md#marking)),
  and a block that's saved would keep a wrong `trustedProxies` locking
  everyone out across a restart. To revisit when blocked traffic
  visibly costs workers, or people ask who is blocked and why.
- **The minimum Skate version against the code and the packages.** From
  1.0, a use of standard-library API newer than `[project] skate` is an
  error, and a project naming an older minimum than one of its packages
  is refused, with a fix raising it. Before 1.0 a project and its packages
  can only name the running minor version, so neither can happen yet.
- **More guards against a secret in `skate.toml`'s parameters.** A
  warning on credential-like key names (`password`, `token`, `api_key`),
  built once its false positives are measured against real configuration
  files (`token_lifetime = '1h'` is the kind it would misfire on). A URL
  with a password in it is already refused, and so is a `Secret` field in
  a type passed to `ProfileParameters.decode` (E0358).
- **Wiping a `Secret`'s memory when it is dropped**, so a password doesn't
  linger in freed memory until it is reused.
- **TOML dates and times as parameters.** Refused for now: of TOML's four
  kinds only the offset date-time is an instant, so reading the others into
  a `Timestamp` needs its own decision.
- **The rest of `@skate.process`:** `pid` and signal handling. A
  script's arguments are `main`'s parameters, and it ends by returning
  from `main`, so there's no `arguments` and no `exit`. Graceful shutdown
  stays the server's job.
- **`@skate.system`:** what the program is running on, in one package --
  the machine (hostname, CPU count, memory) and the build target (OS,
  architecture, runtime version). Sketched, fully commented, in
  `packages/planned/system.sk8` -- outside `packages/skate/`, which is
  globbed as the standard library, so an empty file there would be
  advertised as an importable package. Spawning other processes is
  deliberately not here, and is not planned.

- **Beside regular expressions** (built: [`@skate.regex`](../std/regex.md)):
  `Regex.compile(text)` for a pattern whose syntax arrives at run time (a
  search box, rules kept in a database), with `InvalidRegex`; a computed
  replacement, under its own name; a `string` interpolation inside `[…]`; and
  `Url.parse` on the WHATWG URL Standard, since "is this a URL" is what a
  pattern can't answer.

- **More of `@skate.network`.** Built: `IpAddress`
  ([*IP addresses*](../std/network.md#ip-addresses)) and `Cidr`
  ([*IP ranges*](../std/network.md#ip-ranges)). To come: whether two
  CIDRs overlap, splitting a range
  and going through its addresses, an address made from its 4 or 16
  bytes, and the IPv4 address inside a mapped one (`::ffff:192.0.2.1`),
  each under its own name rather than folded into `==`.

- **More of `@skate.image`.** Built: `Image.parse`, `resize` with
  `'cover'` and `'inside'`, `toJpeg` and `toPng`. To come, as functions on
  `Image` that give a new one: `toWebp` (encoding through libwebp) first,
  then crop with an anchor, `'contain'` with a background colour, rotate
  and flip, blur and sharpen, overlays and text, reading AVIF and HEIC,
  animation, reading a JPEG at a reduced size, and converting a file's
  colour profile to sRGB (colours are kept as the file has them today).

- **More compression.** `@skate.compression` has `compress` and
  `decompress` for gzip and zstd on whole `bytes`. To come: streaming,
  with `@skate.io`; brotli, for pre-compressed static files; compressing
  a response for the client that asked, by `Accept-Encoding`; zstd in
  the HTTP client; and the zlib format and raw deflate, if something
  needs them.
- **More for serving embedded files.** `addFile` and `addFiles` send a
  whole file, as stored. To come: precompressed variants (a `.br` or
  `.gz` beside a file, sent to a client that accepts it, each with its
  own `ETag`), and range requests, for audio and video. Being
  considered: an `index` flag on `addFiles` that also serves a folder's
  `index.html` at the folder's path, and serving a file whose name a
  URL has to escape (a space, `(`), which `addFiles` refuses today.
- **More of `@skate.qr`.** Built: `QrCode.encode`, `modules` and
  `toSvg`. To come: PNG output, once an `Image` can be made from
  pixels; then colours, a logo in the middle, Micro QR, kanji mode,
  structured append and `bytes` input, each when something needs it.
- **More of `@skate.markdown`.** Built: `renderMarkdown`, with the
  ids headings write (`{#id}`) under the page's prefix, `rel` on links
  to other sites, a link from each such heading to itself
  (`linkHeadings`), and `listHeadings`, the headings as a list for a
  table of contents. To come: footnotes, syntax highlighting, a base
  URL for a README's relative links, a plain-text excerpt, front
  matter, and rendering doc comments with it.
- **More for a library's startup check** (built:
  [`refuse`](../std/diagnostics.md#refuse)): a fix as edits a tool
  applies, beside the `help` text; explain pages a package ships for
  its own codes, which `skate explain` would show; and the lines of a
  file that isn't Skate (a TOML table a check read) shown under a label
  pointing into it, where today the label is a note with its line.

## Possible {#possible}

- **Ranges**, for a loop that runs a number of times. Whether they are
  syntax (`0..3`) or a function, and whether the end is included, is
  still to be decided; `0..3` is refused today (E0010). A `while` loop
  counts, and an array's positions come from `enumerate()`
  ([*Collections and lookup*](../language/collections.md)).
- **Shaping Markdown's elements.** Like react-markdown's `components`:
  `renderMarkdown(text, elements = { link: html`<a class="x" href="{$href}">{$content}</a>` })`,
  each element an `Html` template with typed interpolations (`content`, plus
  `href`, `level`, `language`…), as i18n fills markup. Escaping and the
  URL check still apply. `topHeading` would become one case of it.
- **A block list the program adds to**, `@skate.blocklist`:
  `blocks.add(request.clientAddress, reason, duration)` from a handler
  or a step, enforced by the server before `onRequest` (403) as
  `blockedCidrs` is, kept in a JSON Lines file read at startup and
  never watched, or in a database or Redis
  (`backend = BlockBackend.fromDatabase(db)`, `fromRedis`, `fromFile`),
  as every store in the standard library takes its backend. Not built
  while a limiter with a long window does the same job: a saved block
  outlives a restart, so a mistake such as a missing
  `trustedProxies`, which blocks the proxy and so everyone, would
  outlive one too. Worth building when blocked traffic visibly costs
  workers, when people need to see who is blocked and why, or once
  the server has a control socket.
- **Bit operations as functions** (`combineBits`, `shiftBits`), never
  operators. Not needed yet: the QR encoder is native, and the registry
  needs none. Add them when a real Skate program, a binary format or
  protocol, is painful without them.
- **`bytes` from an array of `u8`** (`bytes.fromArray(values)`), for
  Skate code that writes a binary format. Not needed yet.
- **Top-level statements in a script.** A script's top level holding
  statements, run top to bottom, as sugar for a `main` with no
  parameters. Only if real scripts show `export constant main = …` as
  ceremony, and only with statements and constants running in the
  order written.
- **A `*` in file allowlist entries.** Only in the last part of a path
  (`'/var/images/*.png'`), never crossing a `/` or matching a leading
  `.`, with capitals compared as everywhere else. A folder grant covers
  nearly every case, and a pattern limits names, not contents.

- **Fingerprinted static file names.** A content hash in a static file's
  URL (`bootstrap.min.3f2a9c.css`) lets browsers cache it for a year
  without asking again. An `ETag` already makes caching correct, at the
  cost of one small request per file per page view; this would remove
  that request.

- **A lint for keywords used as names.** A warning wherever a keyword
  names something, suppressed with the usual `// allow L…: reason` when
  the name is wanted, starting with the positional keywords (`property`,
  `getter`, `setter`), which are ordinary names outside their one
  position. It would have to leave alone the names *Keywords as names*
  allows on purpose, those only reached through `.` (fields, object
  keys, `self` functions such as `routes.match`), or it would undo that
  rule.

- **Building from the intermediate form.** `skate build app.sk8intermediate
  --emit bytecode`, for experimenting with the compiler and finding
  obscure bugs by editing what the checker produced. It needs the
  intermediate text frozen into a format that parses, and a second type
  check for what's read in, since the compiler trusts the intermediate
  form only because its own checker made it.

- **A typed bytecode verifier.** Loading a `.sk8r` would check the type
  of every value flowing through its registers, not only its structure,
  as the JVM's verifier does, so bytecode the checker's types don't
  describe is refused for every program rather than caught by a test.
  The bytecode already carries each function's signature, which
  `skate test` checks each call against as it runs.

- **Requirement members with their own type variables.** `get: (self:
  Self, $Value: type extends Data, key: string) => $Value | null`, so any
  `Cache` can read any type. Refused for now (E0352); built for the first
  real requirement that needs it, possibly the codec protocols.

- **An official migrations package.** Creating and changing a database's
  schema isn't a language question; an `@skate` package could do it, as
  Laravel, Rails and goose do for their ecosystems.

- **Bulk queries.** A database function that runs one query with open
  placeholders once per set of values (`Sql<$Placeholders>` with `$Placeholders[]`),
  preparing it once. Its name, and whether the rows run in one
  transaction, are open. Precedent: Python's `executemany`, JDBC batches.
- **An array in a `sql` interpolation.** `WHERE id IN {ids}` (SQLite, as one
  placeholder per item) and `= ANY({ids})` (Postgres, as one array
  parameter). Reading a Postgres array into `T[]` is already built;
  binding one waits for this, so both drivers get it at once.
- **More PostgreSQL types.** `interval` with `Duration` in a column
  (which SQLite has no type for), and reading a `timestamp` without a
  time zone as UTC, which is refused for now because the column doesn't
  say so. Multi-dimensional arrays, if a `T[][]` field ever needs one.
- **Encrypted but unverified Postgres connections.** Refused for now:
  every `sslmode` but `disable` checks the certificate, and a private
  authority is named with `sslrootcert`.
- **More of Redis.** Each waits for its trigger. `WATCH`, as
  `watch(keys)` before an atomic `sendPipeline` (a change neither a script
  nor `SET … IFEQ` covers); a helper that sends a script by its SHA-1
  (a measured cost of sending one whole); a reply value read without a
  declared type (a reply no declared type reads); `interceptRedis`, a
  scripted server for tests (a CI that can't run one); `disconnect` and
  `connected` (a slow handler holding a connection it no longer needs);
  client certificates; Cluster and Sentinel; pub/sub and client-side
  caching (each needs a connection that outlives a request); and a lint
  for a command name Redis doesn't have.
- **A session save fenced by its lock.** `RedisBackend` could save only
  while the lock's key still holds this request's token, in one script,
  so that after a failover a holder that lost the lock has its write
  refused rather than applied. Trigger: sessions used for something a
  lost update would really hurt.
- **A lock in the database.** `db.lock(key, wait)` on Postgres (advisory
  locks) would give `DatabaseBackend` a lock that holds across
  machines, as `RedisBackend`'s does; until then its lock is the
  process's own. Trigger: sessions in Postgres behind more than one
  `skate serve`.
- **External parameter labels.** A parameter with one name for callers and
  another for the body: `(piece: Piece, from as start: Square, to as end: Square) => …`,
  called as `move(piece, from = a2, to = a4)`. Since named arguments make
  parameter names part of a function's interface, labels would also let
  you rename the local name without breaking callers. Precedent: Swift,
  Gleam.
- **Named constructors for the other map sources.** `Map` is built by
  converting a record (`Map({ apple: 1.20 })`), and that is now the only
  conversion: `Map([[1, 'one'], [2, 'two']])` went with the tuple type,
  since `[1, 'one']` can only be typed as a tuple. A map with keys of
  another type is built empty and filled with `set`. Two named
  constructors would bring the removed forms back without a second
  meaning for `Map(…)`: `Map.fromArrayPairs(pairs)` from an array of
  two-item arrays, and `Map.fromRecords(entries)` from an array of
  `{ key, value }` records — the shape a map's entries iterate as, so the
  second would round-trip. Owner's note when dropping the pair form.
  Trigger: writing out `set` calls for a literal table becomes a
  nuisance in real code.
- **A byte literal.** `b'89504e47'` or similar: hex validated when the
  file is compiled, so it needs no `?? panic(…)`. Today the only way to
  write a byte that isn't UTF-8 is `bytes.fromHex('ff') ?? panic(…)`,
  and the `?? panic` is noise on text the compiler could have checked.
  Deliberately not built with the type: three compiler-known tokenizers
  (`sql`, `html`, templates) are already a lot, and the uses are narrow
  — file signatures, protocol frames, crypto fixtures. Precedent: Python
  `b'…'`, Rust `b"…"`. Trigger: `?? panic` on hex literals accumulating
  in tests.
- **Typing an array by its length.** `string[3]`: homogeneous, fixed
  length. Asked about while removing tuples, and *not* a substitute for
  them — length typing and per-position typing are separable, and a tuple
  is the second. Its real payoff would be `arr[0]` yielding `T` instead of
  `T | null`, which needs literal-index reasoning as well as the length in
  the type. The uses are thin here: matrices, fixed buffers and RGB
  triples, with `bytes` already covering fixed-size binary. Precedent:
  Rust `[T; N]`, Zig `[N]T`; Go has them and slices dominate anyway.
  Trigger: a real case that the `T | null` from indexing makes awkward.
- **Generators (`yield`).** A function that suspends to produce values,
  letting a user write a lazy iterator in Skate — the suspended frame
  holds the state, so it needs no reference-identity feature. Rejected as
  the *foundation* for lazy iterators (decision batch 7 #11): the pull
  interface gets them without a new compiler feature, and because Skate
  blocks, one `Iterator<T>` serves both a DB stream that waits and a `map`
  that doesn't — where async languages must maintain two protocols. The
  payoff would be implementor ergonomics only. Note for whoever revisits
  it: generators are **not** async functions and colour nothing, so they
  break no decided row — but frame suspension is how async arrived in
  Python, JavaScript and C#, which is a reason for care. `yield` is not a
  reserved word, so adopting this would break code using it as a name.
- **An expression form for "same type, one field changed".** A spread
  yields a structural type by design, so it can't preserve a named type or
  a type variable; the only way to change one field and keep the type is
  `mutable updated = person; updated.name = n;`, which can't appear in a
  lambda body, a `match` arm or the right of `??`. Two additive answers:
  a `with`-style member on records (C# 9's `person with { Name = name }`,
  Kotlin's `copy`, OCaml's `{ r with field = v }`), or row polymorphism,
  which would also let a generic function return the caller's concrete
  type. Trigger: real code reaching for it and finding only the mutable
  copy. See the decided row *Spread from a subtype*.
- **Field defaults in type declarations.**
  `type Settings = { theme: string = 'light', pageSize: integer = 20 };`,
  so that `Settings({ pageSize: 50 })` fills in the missing fields.
- **A pipeline operator** (`|>`, as in Elixir, F# and PHP 8.5) for
  left-to-right chaining of free functions: `count |> s16 |> format`.
- **Narrowing constants and parameters.** Since they can't be reassigned,
  `if (payment is Card) { payment.lastFour }` would be sound (Kotlin's
  smart casts). Today a test binds a new name:
  `if (payment is card: Card) { card.lastFour }`.
- **`is` bindings in ternaries:** `(person is admin: Admin) ? admin.name : 'guest'`.
- **A shorthand for `Result`**, probably errors first:
  `(NotFound | DatabaseError)!User` (as in Zig).
- **Distinct types.** `type UserId = distinct integer;` would be a new
  nominal type that keeps `integer`'s operations but doesn't mix with
  other integers, without a `.value` field (as in Odin).
- **Conversions for your own types through `TypeName(value)`**, with a
  conversion hook. Today `TypeName(value)` only constructs, and
  conversions are named functions such as `Fahrenheit.fromCelsius(c)`.
- **Automatic lossless widening** between number types (`s32` to `s64`).
- **Type suffixes on number literals** (`0xFFu8`, `3.14f32`), if
  annotations get tedious.
- **`not`** as a word for boolean negation, if `== false` reads badly in
  practice. (`!` won't be added: it's too easy to miss when reading.)
- **Constant fields.** `type User = { constant id: integer, name: string };`,
  where `id` is set only when the value is built, even in a `mutable`
  binding (as Swift's `let` fields). Replacing the whole value would still
  work, and a type with a constant field couldn't fit a shape whose field
  can be changed. Fields can't be marked today, so adding this breaks
  nothing.
- **Measuring a value's memory**: an imported function (for example
  `import @skate.memory [measureMemory];`) giving the approximate bytes a
  value takes, as the memory limit counts them, for finding what fills a
  run's memory. Approximate and specific to the interpreter, so not a
  general "size" of a value; a text's encoded size is `byteLength`.
- **Required setters**: `setter name,` with no function in a type's
  body, asking each subtype for one (refused by E0168 today). A call
  through an abstract type needs write-back, which E0349 refuses for
  requirements today.
- **Type operators** such as `typeof`, `Pick` and `Omit` (`typeof` is
  reserved), if public and private variants of a type become tedious.
- **Components in HTML templates** (`<UserCard user={user} />`). PascalCase
  tags are reserved; today templates compose by calling functions that
  return `Html`.
- **A `Url` type**, so URL values can be checked once and allowed in more
  places (for example `data:` URLs for inline images, which templates
  block today).
- **Interpolations in JSON strings in `hx-vals` and `hx-headers`**, escaped for
  a JSON string inside the attribute, so `hx-vals='\{"id": "{id}"}'`
  could be allowed. Refused by E0656 today; the value goes in a
  `data-*` attribute that a `js:` value reads
  ([*Templates*](../language/templates.md)).
- **Schemas as values** (`Schema<$T>`), for functions that take a schema
  rather than a type.
