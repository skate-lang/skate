# Planned features

What Skate doesn't have yet. [`language.md`](language.md) describes the
language as currently designed; this file lists what comes after it.

- **Planned** features are part of Skate's direction: they will be
  designed and built, though the details may not be settled yet.
- **Possible** features have been considered but not committed to. Each
  one waits for real Skate code to show whether it's needed. Following
  "strict first, loosen later", adding any of them would only make more
  code valid.

## Planned

- **Compiled mode.** Native binaries for general-purpose and systems
  programming, built by `skate build` from a `main` entry point, most
  likely through Cranelift. Still to design: the memory model.
- **Running a file as a script.** `skate run file.sk8` runs a file once on
  the web-mode interpreter, for migrations, scheduled jobs and admin
  commands (PHP's command-line role).
- **The request pipeline.** Typed middleware (for example,
  authentication producing a context with a `user`), prefix groups of
  routes, and sessions (the current direction: read-only unless a route
  declares that it writes them). Routing itself is below.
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
- **Cookies**, designed with sessions, in `@skate.http`: `request.cookies`
  (a `Map`, parsed like `query`), `response.setCookie(name, value, …)` and
  `response.removeCookie(name)` (`remove`, as for `removeHeader`), with secure defaults (`HttpOnly`, `Secure`,
  `SameSite=Lax`, `Path=/`) that are switched off explicitly. Several
  cookies are several `Set-Cookie` headers, which `addHeader` already
  sends.
- **URLs** (`@skate.http.url` or similar): parsing, validating and
  building URLs, including query strings for redirects.
- **Subset types.** `type Percent = integer where (value >= 0 && value <= 100);`
- **Streamed responses.** `response.stream((body: Writer) => …)`: the response
  holds a function, and the server calls it after `main` returns, so a large
  body needs no second signature for `main`. Waits for `@skate.io`.
- **Long-lived connections and background jobs.** WebSockets and
  server-sent events on top of streamed responses, and jobs run by a worker
  from a database-backed queue.
- **Worked examples** of what isn't the language's job: a test database
  (tests build their own `Database.configure('sqlite::memory:')` and
  context).
- **Project initialisation.** How a new project is created: directory
  layout, a starter entry point, configuration.
- **Reloading a running server.** In production, SIGHUP reloads the
  program and `skate.toml`: requests in flight finish on the old version,
  each request is pinned to one, and a failed reload keeps the old one
  serving. Under the development profile, files are watched and rebuilt
  on change. SIGUSR1 and SIGUSR2 are left unused.
- **Doc comments**, probably `///`.
- **More guards against a secret in `skate.toml`'s parameters.** A
  `Secret<…>` field in a type passed to `ProfileParameters.decode` refused
  when the program is checked, naming the environment (with `Secret`); and
  a warning on credential-like key names (`password`, `token`, `api_key`),
  built once its false positives are measured against real configuration
  files (`token_lifetime = '1h'` is the kind it would misfire on). A URL
  with a password in it is already refused.
- **TOML dates and times as parameters.** Refused for now: of TOML's four
  kinds only the offset date-time is an instant, so reading the others into
  a `Timestamp` needs its own decision.
- **The rest of `@skate.process`:** `arguments` (blocked on script mode's
  entry point -- args may arrive as a `main` parameter instead), `exit`,
  `pid` and signal handling. `arguments` and `exit` are refused in web
  mode: the arguments belong to `skate serve`, and an exit would take a
  worker down. Graceful shutdown stays the server's job.
- **`@skate.system`:** what the program is running on, in one package --
  the machine (hostname, CPU count, memory) and the build target (OS,
  architecture, runtime version). Sketched, fully commented, in
  `packages/planned/system.sk8` -- outside `packages/skate/`, which is
  globbed as the standard library, so an empty file there would be
  advertised as an importable package. Spawning other processes is
  deliberately not here, and is not planned.

- **Cryptography, `@skate.crypto`** (decided 2026-11-11, not built).
  CNSA 2.0 parameters wherever Skate chooses, one build, NIST-approved
  algorithms, not FIPS 140-3 validated. `bytes.random(length)`;
  `hash(data, 'sha256' | 'sha512')` and `hmac(key, data, 'sha1' |
  'sha256' | 'sha512')`, the algorithm always named; constant-time
  comparison; `hashPassword` and `verifyPassword` (PBKDF2-HMAC-SHA-512,
  PHC format, `'correct' | 'outdated' | 'incorrect'`); `EncryptionKey`
  with `encrypt(data, context)` and `decrypt` (AES-256-GCM under a key
  derived per context); `Totp` for authenticator apps; base32 on
  `bytes`. Signatures (`SigningKey`, `VerifyingKey`, ML-DSA-87) last.

- **Routing** (decided 2026-11-11, not built). A router in
  `@skate.http`: `Routes.create(Context).add('GET', '/entries/:id',
  handleEntry)`, patterns in URL Pattern syntax, the parameters' type
  taken from the handler's `Request<{ id: integer }>`, the most specific
  route winning whatever the order, conflicts refused by `skate check`.
  `pages.dispatch(context, request, response)` fails with `NotFound` or
  `MethodNotAllowed` (405 with `Allow`) for `answer` to send. `GET`
  routes answer `HEAD`. Below it, `Route.create(pattern, type)` with
  `match(request)` and `fill(values)` for apps with their own dispatch
  and for links. Queries decode into types (`InvalidQuery`, 400).
  Needs default type arguments (`Request<$Params = {}>`) and generic
  records as subtypes of what they extend.

- **Regular expressions, `@skate.regex`** (decided 2026-11-11, not
  built). A checked literal, `` regex`(?<year>\d\{4})-…` ``, run by a
  linear-time engine; `wholeMatch`, `firstMatch`, `allMatches`,
  `matches` (whole text), `replace` with a template of the groups, and
  `split`; named groups typed; a `string` hole escaped. `\d` is
  `[0-9]`. Constants: `Regex.email`, `hostname`, `ipv4`, `uuid`,
  `e164`, `slug`, `hexColor`, `semanticVersion`. Also planned beside it:
  `Url.parse` and `IpAddress.parse`.

## Possible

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

- **Requirement members with their own type variables.** `get: (self:
  Self, $Value: type extends Data, key: string) => $Value | null`, so any
  `Cache` can read any type. Refused for now (E0352); built for the first
  real requirement that needs it, possibly the codec protocols.

- **An official migrations package.** Creating and changing a database's
  schema isn't a language question; an `@skate` package could do it, as
  Laravel, Rails and goose do for their ecosystems.

- **Bulk queries.** A database function that runs one query with open
  placeholders once per set of values (`Sql<$Params>` with `$Params[]`),
  preparing it once. Its name, and whether the rows run in one
  transaction, are open. Precedent: Python's `executemany`, JDBC batches.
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
- **Base64url.** The URL-safe alphabet (`-` and `_`), usually unpadded,
  which JWTs and URL parameters use. Most likely
  `data.toBase64(urlSafe = true)` and the same argument on
  `bytes.fromBase64`, rather than a second pair of names — decided when
  a use case lands. Trigger: a JWT or a URL parameter carrying bytes.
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
- **Setters and private fields** (decided, next after getters; row
  *Members in a record body*): `setter name = …` entries in a record
  type's body, a gate under a stored field (`sku: string,` then
  `setter sku = (sku) => sku.trim(),`) or a computed write under a
  getter; `private name` and `private(set) name` fields, scoped to the
  type's file. A setter can't fail: a write that can refuse is a `set…`
  function returning a `Result`. Also a stored field providing a
  required getter, and required setters (which need write-back for a
  call through an abstract type, refused by E0349 today).
- **Type operators** such as `typeof`, `Pick` and `Omit` (`typeof` is
  reserved), if public and private variants of a type become tedious.
- **Components in HTML templates** (`<UserCard user={user} />`). PascalCase
  tags are reserved; today templates compose by calling functions that
  return `Html`.
- **A `Url` type**, so URL values can be checked once and allowed in more
  places (for example `data:` URLs for inline images, which templates
  block today).
- **Schemas as values** (`Schema<$T>`), for functions that take a schema
  rather than a type.
