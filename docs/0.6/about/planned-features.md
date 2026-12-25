# Planned features

What Skate doesn't have yet. [*The language*](../language/syntax.md) describes the
language as currently designed; this file lists what comes after it.

- **Planned** features are part of Skate's direction. They will be
  designed and built, though the details may not be settled yet.
- **Possible** features have been considered but not committed to. Each
  one waits until real Skate code shows whether it's needed. Under
  "strict first, loosen later", adding any of them would only make more
  code valid.

## Planned {#planned}

- **More ways to install Skate.** Each release has a `.deb` and an `.rpm`
  for Linux ([Install](../learn/install.md)). On other systems, you build
  Skate from source. Homebrew and other package managers come later.
- **A package registry.** Packages come from git today
  ([Packages](../tools/packages.md)). A registry gives each release a
  publish time that the registry vouches for. `minimumReleaseAge` can
  trust that time, but it can't trust a git tag's date. The registry will
  refuse a package that has a path dependency or is named under `@local`,
  as `skate package` already refuses one from git.
- **Semantic versions checked from the exported API.** `skate package`
  will compare a new version's exports with the last version's, and refuse a
  breaking change that isn't a new major (`skate.lock` reserves the
  `api` field for this).
- **Compiled mode.** `skate build` will make native binaries from a
  `main` entry point, for general-purpose and systems programming, most likely
  through Cranelift. The memory model is still to be designed.
- **More for scripts** (`skate run` is built, [`skate run`](../tools/run.md)):
  - limits of a script's own, as keys in its `[scripts.<name>]` table;
  - short options and abbreviations, if people ask for them;
  - `--dry-run` accepted beside `--dryRun`;
  - catching a signal, to finish a batch first;
  - an executable `.sk8r`.
- **`skate check` reading `setLimits`** ([`setLimits`](../std/process.md#setLimits)
  is built). If the code asks for a literal time or memory past a
  profile's `maximum`, `skate check` would report it before the program
  runs, against every profile, as it reports a file path past `[files]`
  (E0719). Today the call panics.
- **More of `@skate.io`:** `stdin`, an in-memory buffer, the adapters over
  a `Writer`, permissions other than the owner's, and copying a folder
  with `File.copy`. [`@skate.io`](../std/io.md) already has `stdout`,
  `stderr`, `print`, and files and folders.
- **Codec protocols**, one abstract type per boundary: `JsonCodec`,
  `SqlCodec`, and so on. The format declares its protocol, not the
  language. With one, a type that hides what it holds can cross a wire.
  Today the compiler has a table of special cases, per boundary, for the
  standard library's own types (`Timestamp`). The protocols replace that
  table with an open family. `Data` becomes the structural base case, and
  `JsonData` means "plain data structurally, with any opaque type resolved
  by its `JsonCodec`". Each other boundary works in the same way.

  **Codec members are not hooks.** They follow Rust's orphan rule instead:
  an implementation is in the file of either the type or the protocol. A
  third-party `@skate.protobuf` may therefore implement its codec for the
  standard library's `Timestamp`. If two files implement one protocol for
  one type, Skate refuses them. This is safe where operator glue was not,
  because code reaches a protocol member only through a signature that
  names the protocol in a constraint. What an expression means still never
  depends on which files are imported. An implementation written outside
  the type's file has only the type's public API to work from, which is
  why `Timestamp` exports the microsecond pair.
- **Translated messages, `@skate.i18n`.** Built, with `skate check
  --translations` ([*Translated messages*](../std/i18n.md#translated-messages)).
  Later: dates (they wait for time zones), `:currency` and
  `:percent`, Unicode names for keys outside ASCII, exchange with
  translation platforms (`skate build --emit xliff`), and selection in
  template literals.
- **Building URLs**: making a `Url` from its parts, with its query string
  encoded, for redirects and links. Reading one is built (`Url.parse`,
  [`@skate.http`](../std/http.md)).
- **More for iterators.** `map` and `filter` on an `Iterator`, which are
  lazy and give an `Iterator` (it has only `toArray` today). With them
  comes `Iterator.enumerate()`, which gives each item with its count from
  0, such as a database row's number. An array's `enumerate()` already
  gives its items with their indexes
  ([*Collections and lookup*](../language/collections.md)).
- **Subset types.** `type Percent = integer where (value >= 0 && value <= 100);`
- **Streamed responses.** `response.stream((body: Writer) => …)`: the response
  holds a function, and the server calls it after `onRequest` returns. A
  large body then needs no second signature for `onRequest`. [`@skate.io`](../std/io.md)
  has the `Writer` that it needs.
- **Waiting for several things at once.** Two standard functions,
  `parallel([…])` and `race([…])`, will return ordinary values: Skate will
  have no async functions. The group that they start will own the timeout and
  the cancellation. The names aren't final.

  A request runs on one VM, so its Skate code never runs in parallel. What
  these functions can do is wait for several things at the same time, as
  JavaScript's `Promise.all` does. We haven't decided what a program may
  pass in: only operations on handles, which the runtime can start, or any
  function, which would need a VM of its own. That decides whether
  `parallel` is an honest name.
- **Long-lived connections and background jobs.** A worker will run jobs
  from a database-backed queue. WebSockets (with binary messages), event
  streams, and their groups are already built
  ([`@skate.http.websocket`](../std/http/websocket.md),
  [`@skate.http`](../std/http.md#event-streams)).
- **Worked examples** of what isn't the language's job: a test database
  (tests build their own `Database.configure('sqlite::memory:')` and
  context).
- **More from doc comments.** `skate doc` writes one file's page today.
  To come:
  - every page of a project at once, into a folder;
  - the documentation as JSON (`--format json`);
  - links from a project's page to the published standard-library pages;
  - ```` ```sk8 ```` examples run as tests;
  - pages rendered as HTML, with raw HTML in a comment shown as text.
- **Subresource Integrity for what a page loads.** A [`ResourceUrl`](../std/html.md#resource-urls)
  says where a script or stylesheet comes from. A hash of the file
  (`integrity`) would also say what the file must be, so a browser doesn't
  run a changed file from a listed CDN.
- **More for rate limits and blocked addresses.** Built:
  [`@skate.ratelimit`](../std/ratelimit.md) and
  [`[http] blockedCidrs`](../tools/skate-toml/http.md#blockedCidrs).
  To come:
  - a token bucket for API quotas;
  - ready-made middleware for a route;
  - `RateBackend.fromDatabase`, for several servers with Postgres and no
    Redis;
  - the counts in `skate serve status`;
  - a limit on connections per address;
  - an `allowedAddresses` beside the blocked ones;
  - `skate serve block <address>` over the control socket.
- **The minimum Skate version against the code and the packages.** From
  1.0, using standard-library API newer than `[project] skate` is an
  error. If a project names an older minimum than one of its packages,
  Skate refuses it, with a fix that raises the minimum. Before 1.0, a
  project and its packages can only name the running minor version, so
  neither can happen yet.
- **More guards against a secret in `skate.toml`'s profile parameters.** A
  warning on key names that look like credentials (`password`, `token`,
  `api_key`). Before we build it, we must measure its false positives
  against real configuration files: `token_lifetime = '1h'` is one it
  would wrongly report. Skate already refuses a URL with a password in it,
  and a `Secret` field in a type passed to `ProfileParameters.decode`
  (E0358).
- **Wiping a `Secret`'s memory when it is dropped**, so a password doesn't
  stay in freed memory until something reuses that memory.
- **TOML dates and times as parameters.** Refused for now. Of TOML's four
  kinds, only the offset date-time is an instant, so reading the others
  into a `Timestamp` needs its own decision.
- **The rest of `@skate.process`:** `pid` and signal handling. A
  script's arguments are `main`'s parameters, and a script ends by
  returning from `main`, so there's no `arguments` and no `exit`. Graceful
  shutdown stays the server's job.
- **`@skate.system`:** what the program is running on, in one package:
  the machine (hostname, CPU count, memory) and the build target (OS,
  architecture, runtime version). There's a sketch, fully commented out,
  in `packages/planned/system.sk8`. It's outside `packages/skate/` because
  every file there is part of the standard library, so an empty file there
  would be advertised as an importable package. Spawning other processes is
  deliberately not in this package, and is not planned.

- **Beside regular expressions** (built: [`@skate.regex`](../std/regex.md)):
  - `Regex.compile(text)`, with `InvalidRegex`, for a pattern whose syntax
    arrives at run time (a search box, rules kept in a database);
  - a computed replacement, under its own name;
  - a `string` interpolation inside `[…]`;
  - `Url.parse` on the WHATWG URL Standard, because a pattern can't answer
    "is this a URL".

- **More of `@skate.network`.** Built: `IpAddress`
  ([*IP addresses*](../std/network.md#ip-addresses)) and `Cidr`
  ([*CIDRs*](../std/network.md#cidrs)). To come, each under its own
  name and not as part of `==`:
  - whether two CIDRs overlap;
  - splitting a CIDR, and going through its addresses;
  - an address made from its 4 or 16 bytes;
  - the IPv4 address inside a mapped one (`::ffff:192.0.2.1`).

- **More of `@skate.image`.** Built: `Image.parse`, `resize` with
  `'cover'` and `'inside'`, `toJpeg`, and `toPng`. To come, as functions on
  `Image` that give a new one, `toWebp` first (encoding through libwebp).
  Then:
  - crop with an anchor, and `'contain'` with a background colour;
  - rotate and flip, blur and sharpen, and overlays and text;
  - reading AVIF and HEIC, and animation;
  - reading a JPEG at a reduced size;
  - converting a file's colour profile to sRGB (today, the colours stay as
    the file has them).

- **More compression.** `@skate.compression` has `compress` and
  `decompress` for gzip and zstd on whole `bytes`. To come:
  - streaming, with `@skate.io`;
  - brotli, for pre-compressed static files;
  - compressing a response for the client that asked, by
    `Accept-Encoding`;
  - zstd in the HTTP client;
  - the zlib format and raw deflate, if something needs them.
- **More for serving embedded files.** `addFile` and `addFiles` send a
  whole file, as stored. To come: precompressed variants (a `.br` or
  `.gz` beside a file, sent to a client that accepts it, each with its
  own `ETag`), and range requests, for audio and video.

  Two more things are being considered. One is an `index` flag on
  `addFiles` that also serves a folder's `index.html` at the folder's path.
  The other is serving a file whose name a URL has to escape (a space,
  `(`), which `addFiles` refuses today.
- **More of `@skate.qr`.** Built: `QrCode.encode`, `modules`, and
  `toSvg`. To come: PNG output, once an `Image` can be made from
  pixels. After that, each when something needs it: colours, a logo in the
  middle, Micro QR, kanji mode, structured append, and `bytes` input.
- **More of `@skate.markdown`.** Built: `renderMarkdown`, with the
  ids headings write (`{#id}`) under the page's prefix, `rel` on links
  to other sites, a link from each such heading to itself
  (`linkHeadings`), and `listHeadings`, the headings as a list for a
  table of contents. To come: footnotes, syntax highlighting, a base
  URL for a README's relative links, a plain-text excerpt, front
  matter, and rendering doc comments with it.
- **Reading XML** (built: writing it, [`@skate.xml`](../std/xml.md)):
  decoding a document into the program's own types, as `Json.decode`
  does. A document type is refused outright. A reader never makes an
  `Xml`, which only a literal builds.
- **More for a library's startup check** (built:
  [`refuse`](../std/diagnostics.md#refuse)):
  - a fix as edits that a tool applies, beside the `help` text;
  - explain pages that a package ships for its own codes, which
    `skate explain` would show;
  - a label that points into a file that isn't Skate (a TOML table a check
    read) and shows the file's lines. Today, that label is a note with its
    line.

## Possible {#possible}

- **Ranges**, for a loop that runs a number of times. We still have to
  decide whether they are syntax (`0..3`) or a function, and whether the
  end is included. `0..3` is refused today (E0010). For now, a `while` loop
  counts, and `enumerate()` gives an array's positions
  ([*Collections and lookup*](../language/collections.md)).
- **Shaping Markdown's elements.** Like react-markdown's `components`:
  `renderMarkdown(text, elements = { link: html`<a class="x" href="{$href}">{$content}</a>` })`,
  each element an `Html` template with typed interpolations (`content`, plus
  `href`, `level`, `language`…), as i18n fills markup. Escaping and the
  URL check still apply. `topHeading` would become one case of it.
- **A block list the program adds to**, `@skate.blocklist`. A handler or a
  step would call `blocks.add(request.clientAddress, reason, duration)`,
  and the server would enforce the block before `onRequest` (403), as it
  does `blockedCidrs`. The list would be in a JSON Lines file, read at
  startup and never watched, or in a database or Redis
  (`backend = BlockBackend.fromDatabase(db)`, `fromRedis`, `fromFile`),
  because every store in the standard library takes its backend.

  It isn't built while a limiter with a long window does the same job
  ([*Marking an address as bad*](../std/ratelimit.md#marking)). A
  saved block survives a restart, and so would a mistake, such as a missing
  `trustedProxies`, which blocks the proxy and so everyone. It's worth
  building when blocked traffic visibly costs workers, when people need to
  see who is blocked and why, or once the server has a control socket.
- **Bit operations as functions** (`combineBits`, `shiftBits`), never
  operators. Not needed yet: the QR encoder is native, and the registry
  needs none. Add them when a real Skate program, such as a binary format
  or protocol, is hard to write without them.
- **`bytes` from an array of `u8`** (`bytes.fromArray(values)`), for
  Skate code that writes a binary format. Not needed yet.
- **Top-level statements in a script.** A script's top level would hold
  statements, run from top to bottom, as a short form of a `main` with no
  parameters. We would add this only if real scripts show that
  `export constant main = …` is unnecessary work, and only if statements
  and constants run in the order written.
- **A `*` in file allowlist entries.** The `*` would be allowed only in the
  last part of a path (`'/var/images/*.png'`). It would never cross a `/`
  or match a leading `.`, and would compare capitals as everywhere else. A
  folder permission covers nearly every case, and a pattern limits names, not
  contents.

- **A lint for keywords used as names.** It would warn wherever a keyword
  names something, starting with the positional keywords (`property`,
  `getter`, `setter`), which are ordinary names outside their one
  position. If you want the name, you would suppress the warning with the
  usual `// allow L…: reason`. The lint would have to leave alone the names
  that *Keywords as names* allows on purpose: those only reached through
  `.` (fields, object keys, `self` functions such as `routes.match`).
  Otherwise it would undo that rule.

- **Building from the intermediate representation.** `skate build
  app.sk8intermediate --emit listing` would let you experiment with the
  compiler, and find obscure bugs, by editing what the checker produced. First, the
  intermediate text must be frozen into a format that parses. It also needs
  a second type check for what's read in, because the compiler trusts the
  intermediate representation only when its own checker made it.

- **Bytecode in a `.sk8r`, for faster starts.** Skate compiles a `.sk8r`'s
  source each time it starts. The file could also hold the bytecode, which
  Skate would use only if its version is exactly the one that built the
  file. Which versions run the file wouldn't change.

- **A typed bytecode verifier.** When Skate loads a program, it would check
  the type of every value that flows through the registers, not only the
  structure, as the JVM's verifier does. It would then refuse, for every
  program, bytecode that the checker's types don't describe. Today only a
  test catches it. The bytecode already carries each function's signature,
  and `skate test` checks each call against it as the call runs.

- **Abstract functions with their own type variables.** `get: (self:
  Self, $Value: type extends Data, key: string) => $Value | null`, so any
  `Cache` can read any type. Refused for now (E0352); built for the first
  real requirement that needs it, possibly the codec protocols.

- **An official migrations package.** Creating and changing a database's
  schema isn't a language question. An `@skate` package could do it, as
  packages do for Laravel, Rails, and Go (goose).

- **Bulk queries.** A database function would prepare one query with unfilled
  placeholders once, and run it for each set of values
  (`Sql<$Placeholders>` with `$Placeholders[]`). Its name, and whether the
  rows run in one transaction, are undecided. Python's `executemany` and
  JDBC's batches do this.
- **An array in a `sql` interpolation.** `WHERE id IN {ids}` (SQLite, as one
  placeholder per item) and `= ANY({ids})` (Postgres, as one array
  parameter). Reading a Postgres array into `T[]` is already built.
  Binding one waits for this, so that both drivers get it at once.
- **More PostgreSQL types.** `interval` with `Duration` in a column
  (which SQLite has no type for), and reading a `timestamp` without a
  time zone as UTC. That is refused for now, because the column doesn't
  say that it's UTC. Multi-dimensional arrays could follow, if a `T[][]`
  field ever needs one.
- **Encrypted but unverified Postgres connections.** Refused for now:
  every `sslmode` but `disable` checks the certificate, and a private
  authority is named with `sslrootcert`.
- **More of Redis.** We'd consider each of these if the need in brackets
  came up:
  - `WATCH`, as `watch(keys)` before an atomic `sendPipeline` (a change
    that neither a script nor `SET … IFEQ` covers);
  - a helper that sends a script by its SHA-1 (a measured cost of sending
    a script whole);
  - a reply value read without a declared type (a reply that no declared
    type reads);
  - `interceptRedis`, a scripted server for tests (a CI that can't run a
    Redis);
  - `disconnect` and `connected` (a slow handler that holds a connection it
    no longer needs);
  - pub/sub and client-side caching (each needs a connection that outlives
    a request);
  - client certificates;
  - Cluster and Sentinel;
  - a lint for a command name that Redis doesn't have.
- **A session save fenced by its lock.** `RedisBackend` could save only
  while the lock's key still holds this request's token, in one script.
  After a failover, a holder that lost the lock would then have its write
  refused, not applied. We'd consider it if people keep something in
  sessions that a lost update would seriously harm.
- **A lock in the database.** `db.lock(key, wait)` on Postgres (advisory
  locks) would give `DatabaseBackend` a lock that holds across
  machines, as `RedisBackend`'s does. Until then, its lock is the
  process's own. We'd consider it if people keep sessions in Postgres
  behind more than one `skate serve`.
- **External parameter labels.** A parameter would have one name for
  callers and another for the body:
  `(piece: Piece, from as start: Square, to as end: Square) => …`,
  called as `move(piece, from = a2, to = a4)`. Named arguments make
  parameter names part of a function's interface, so labels would also let
  you rename the local name without breaking callers. Swift and Gleam have
  this.
- **Named constructors for the other map sources.** Today, the only
  conversion that builds a `Map` is from a record
  (`Map({ apple: 1.20 })`). `Map([[1, 'one'], [2, 'two']])` was removed
  with the tuple type, because `[1, 'one']` can only be typed as a tuple. To
  build a map with keys of another type, make an empty one and fill it with
  `set`.

  Two named constructors would bring the removed forms back without a
  second meaning for `Map(…)`: `Map.fromArrayPairs(pairs)`, from an array
  of two-item arrays, and `Map.fromRecords(entries)`, from an array of
  `{ key, value }` records. A map's entries iterate in that second shape,
  so `Map.fromRecords` would round-trip. We'd consider them if writing out
  `set` calls for a literal table becomes a nuisance in real code.
- **A byte literal.** `b'89504e47'` or similar. Skate would check the hex
  when it compiles the file, so the literal needs no `?? panic(…)`. Today
  the only way to write a byte that isn't UTF-8 is
  `bytes.fromHex('ff') ?? panic(…)`, though the compiler could have checked
  that text. It was deliberately not built with the type, for two reasons:
  three tokenizers that the compiler knows (`sql`, `html`, templates) are
  already a lot, and the uses are few (file signatures, protocol frames,
  crypto fixtures). Python (`b'…'`) and Rust (`b"…"`) have this. We'd
  consider it if tests often need `?? panic` on hex literals.
- **Typing an array by its length.** `string[3]`: items of one type, and a
  fixed length. The question came up while removing tuples, but this is
  *not* a substitute for them: a tuple types each position, and that is
  separate from typing the length. The main benefit would be that `arr[0]`
  gives `T` and not `T | null`, which needs reasoning about literal indexes
  as well as the length in the type. The uses are few here: matrices, fixed
  buffers, and RGB triples, and `bytes` already covers fixed-size binary.
  Rust (`[T; N]`) and Zig (`[N]T`) have this. Go has it too, but Go code
  mostly uses slices. We'd consider it for a real case that the `T | null`
  from indexing makes awkward.
- **Generators (`yield`).** A function that suspends to produce values, so
  that a user can write a lazy iterator in Skate. The suspended frame
  holds the state, so this needs no reference-identity feature.

  Generators were rejected as the *foundation* for lazy iterators, because
  the pull interface gives lazy iterators without a new compiler feature.
  Also, Skate blocks, so one `Iterator<T>` serves both a DB stream that
  waits and a `map` that doesn't, where async languages must maintain two
  protocols. Generators would only make an iterator easier to write.

  Generators are **not** async functions: a function that calls one doesn't
  have to change. But frame suspension is how async arrived in Python,
  JavaScript, and C#, which is a reason for care. `yield` is not a reserved word, so adopting this would
  break code that uses it as a name.
- **An expression form for "same type, one field changed".** A spread
  gives a structural type by design, so it can't keep a named type or a
  type variable. The only way to change one field and keep the type is
  `mutable updated = person; updated.name = n;`, which can't appear in a
  lambda body, a `match` arm, or the right of `??`.

  There are two answers that only add to the language. One is a
  `with`-style member on records (C# 9's `person with { Name = name }`,
  Kotlin's `copy`, OCaml's `{ r with field = v }`). The other is row
  polymorphism, which would also let a generic function return the caller's
  concrete type. We'd consider one if real code needs this and finds only
  the mutable copy.
- **A pipeline operator** (`|>`, as in Elixir, F# and PHP 8.5) for
  left-to-right chaining of free functions: `count |> s16 |> format`.
- **Narrowing constants and parameters.** They can't be reassigned, so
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
- **Type suffixes on number literals** (`0xFFu8`, `3.14f32`), if writing
  annotations becomes too much work.
- **`not`** as a word for boolean negation, if `== false` reads badly in
  practice. (`!` won't be added: it's too easy to miss when reading.)
- **Constant fields.** `type User = { constant id: integer, name: string };`,
  where `id` is set only when the value is built, even in a `mutable`
  binding (as Swift's `let` fields). You could still replace the whole
  value. A type with a constant field couldn't fit a shape whose field can
  be changed. Fields can't be marked today, so adding this breaks nothing.
- **Measuring a value's memory**: an imported function (for example
  `import @skate.memory [measureMemory];`) that gives the approximate bytes
  a value takes, as the memory limit counts them. You could use it to find
  what fills the memory of a request or a script. The figure is approximate and specific to the
  interpreter, so it isn't a general "size" of a value. For a text's
  encoded size, use `byteLength`.
- **Required setters**: `setter name,` with no function in a type's
  body, which asks each subtype for one (refused by E0168 today). A call
  through an abstract type needs write-back, which E0349 refuses for
  abstract functions today.
- **Type operators** such as `typeof`, `Pick`, and `Omit` (`typeof` is
  reserved), if writing public and private variants of a type becomes
  too much work.
- **Components in HTML templates** (`<UserCard user={user} />`). PascalCase
  tags are reserved. Today, to compose templates, call functions that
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
