# skate-std

The Rust side of Skate's standard library: the body of every `=> native`
declaration in the `.sk8` files under `packages/skate/`, and the
process-wide state that those bodies need (grants, connection pools,
handles' settings, locks, timers).

## What it's for

A std file such as `packages/skate/string.sk8` is ordinary Skate, except
that it may declare a function or a type whose body is `native`:

```sk8
export constant trim = (self: string): string => native;
export type HttpClient = native;
```

This crate holds those bodies. `natives()` in `src/lib.rs` builds the
`skate_vm::NativeTable` that maps each declaration's symbol
(`@skate.string.string.trim`) to a Rust function, and every host that runs
a program hands that table to the VM. The crate also holds the checks that
limit what a program can do on the machine: `[files]`, `[network]`,
`[commands]`, and the other grants of a profile.

It is **not** responsible for:

- **The `.sk8` declarations, their types, and their docs.** Those are the
  std files in `packages/skate/`, compiled into `skate-semantics` by its
  `build.rs`. Plain-Skate parts of the library (`@skate.session`,
  `@skate.broadcast`, `@skate.result`, `File.read`, `Routes`) never reach
  this crate.
- **The language's own natives** (iteration, building maps and sets,
  `bytes(text)`, `string(data)`): `skate-vm`'s `src/builtins.rs`, which
  `NativeTable::new()` registers before this crate adds its own.
- **Deciding which capabilities a package needs.** That's
  `skate-semantics/src/capabilities.rs`, which classifies natives by
  symbol at check time.
- **Serving HTTP** (sockets, the worker pool, keeping a WebSocket open):
  `skate-runtime`, driven by `skate-serve`. This crate builds the
  `Request` value and reads the response. The server sends and receives
  the bytes.
- **Self-contained codecs** that have their own crates: zstd
  (`skate-compression`), RESP3 (`skate-resp`), route patterns
  (`skate-route`), durations (`skate-duration`), HTML escaping and
  parsing (`skate-html`), MessageFormat 2 (`skate-mf2`).

## Place in the system

The pipeline is parse (`skate-syntax`) → check and lower to IR
(`skate-semantics`) → emit bytecode (`skate-compile`) → execute
(`skate-program` over `skate-vm`). This crate is used in the last stage:
the VM calls it when bytecode executes `Op::CallNative`.

**How a `native` declaration reaches Rust**

1. `skate-semantics/build.rs` embeds every `packages/skate/**/*.sk8` as
   the `@skate` files (`http.sk8` is `@skate.http`, `http/groups.sk8` is
   `@skate.http.groups`). Only a std file may say `native`
   (`skate-semantics/src/resolve.rs` resolves the name only when
   `is_std`), so a package can use the machine only through the std.
2. Lowering gives every function a symbol (`skate-semantics/src/symbols.rs`):
   the file's import path, then `Type.name` for a `self` or associated
   function, else the name. So `trim` on `string` is
   `@skate.string.string.trim`, `HttpClient.configure` is
   `@skate.http.HttpClient.configure`, and a generic receiver keeps its
   written form (`@skate.array.$Item[].length`).
3. `skate-compile` emits `Op::CallNative` and records each native it
   calls, by symbol, in `Code::natives`.
4. When a program loads, `NativeTable::resolve` (`skate-vm/src/vm.rs`)
   looks each symbol up once. Loading refuses a program that calls a
   native this build has no body for, and `skate check app.sk8r` runs the
   same check (`skate_program::validate`).
5. At run time the VM calls the `NativeFn`,
   `fn(&mut Vm<'_>, Args) -> Result<Value, Trap>`, with its arguments
   already type-checked.

A few natives have plain names, and the checker calls them directly, not
through a declaration: `shape_test` and `shape_read` (`src/shapes.rs`, for
`value is { x: integer }`). Some declared natives never run, because the
checker rewrites every call to them. These are `embedFile`/`embedFiles`
(`src/embed.rs`), and the public `Translator` functions, which lower to the
private `make`, `addMessageFiles`, and `bindLocale` (`src/i18n.rs`).

**Workspace dependencies**

- `skate-vm`: `Vm`, `Value`, `Trap`, `NativeTable`, `Resource`, the heap
  estimates that natives count against a run's memory limit.
- `skate-bytecode`: `TypeDesc`, the runtime type a decoder reads values
  into (`Json.decode`, `Environment.decode`, a route's parameters).
- `skate-config`: the `skate.toml` types that describe the grants
  (`FileGrants`, `Destination`, a profile's limits).
- `skate-log`: log levels, for `@skate.log` and for warnings at a run's end.
- `skate-hub`: the connections a server holds, which `ConnectionGroups`
  and WebSockets send to.
- `skate-diagnostics`: the rule a library's diagnostic code follows, which
  `refuse` checks.
- `skate-compression`, `skate-resp`, `skate-route`, `skate-duration`,
  `skate-html`, `skate-mf2`: the codecs above.

**Callers**

- `skate-program` (the loader and runner every host shares) calls
  `natives()`, `stopping_writers`, `keep`, and `end_run` around a program's
  load and each run, and reads `testing::Recorder` and `shared::Budget`.
- `skate-serve` (`skate serve`) sets the grants per worker, calls
  `remove_temporary_folders` once `onRequest` has answered, and `retire`
  when a reload replaces a version (`src/reload.rs`).
- `skate-run` (`skate run`) and `skate-test` (`skate test`) set the
  profile's grants and build the table.
- `skate-check` (`skate check`) validates a compiled `.sk8r` against
  `natives()` and uses `is_wire_timestamp` when checking parameters.
- `skate-keys` (`skate keys`) calls `new_encryption_key` and
  `new_signing_key`.
- `skate-conformance` runs the corpus with the development grants.
- `skate-explain` uses it only in its tests.

## Important pieces

Read in this order.

1. **`src/lib.rs`**: `natives()` chains every module's `NATIVES` list
   into one table. Below it is the run lifecycle that every host
   follows: `stopping_writers`, `end_run`, `keep`, `retire`, and the
   `configured` bookkeeping. The private helpers `panic` (a
   `TrapKind::Panic`) and `wrong` (`TrapKind::Unreachable`, "a compiler
   bug") are the helpers that every module uses to stop a run.
2. **`src/string.rs`**: the simplest complete example. A `pub(crate) const
   NATIVES: Natives` list of `(symbol, fn)` pairs, then one function per
   native reading `vm.arg(args, i)` and returning a `Value`.
   `to_code_points` shows `vm.room_for(...)` before an allocation;
   `from_code_points` shows a failure (a `Result` error value), not a
   panic.
3. **`src/files.rs`**: every path that a program chooses goes through
   this file before the disk. `set_files` takes the profile's grants,
   `path` checks a path against them, and `open`, `remove`, `move_path`,
   `copy_file`, `create_folder`, `inspect`, and `open_database` are the
   only functions through which the rest of the crate uses a path. Its
   unit tests include the check that `clippy.toml` still forbids the
   members.
4. **`src/client.rs`**: a typical **resource**. `HttpClient.configure`
   checks `[network] destinations`, keeps the client's settings in a
   process-wide table by id, calls `crate::configured("HttpClient", id)`,
   and returns a `Value::Resource`. `forget`, `retire`, and `kept_for` are
   functions that `lib.rs` calls. `sql.rs`, `redis.rs`, `command.rs`,
   `shared.rs`, `channel.rs`, and `groups.rs` have the same structure.
5. **`src/http.rs`**: the `Request` value the server builds and the
   response `onRequest` returns, plus `@skate.test`'s `request` and
   `response`, which build them as the server does.
6. **`src/json.rs`**: the strict JSON parser (`parse`) and the typed
   decoder behind `decode_text`, which `decode_toml`, `decode_form`,
   `decode_query`, `decode_path`, `decode_environment`, and
   `decode_parameters` reuse. So a decoding rule is the same for JSON,
   TOML, forms, query strings, route parameters, and environment
   variables.

This table lists the other files, by area. Most `.sk8` files have one
Rust file of the same name, and the table shows the exceptions.

| Area | Files | `.sk8` file |
|---|---|---|
| Values | `array.rs`, `bytes.rs`, `string.rs`, `number.rs`, `collections.rs` (map, set, iterator), `timestamp.rs`, `network.rs`, `secret.rs`, `errors.rs` (each error's `message`), `shapes.rs` | one each |
| Text formats | `json.rs`, `toml.rs`, `markdown.rs`, `xml.rs` (`toBytes`'s document check), `multipart.rs` (form bodies), `regex.rs`, `qr.rs`, `image.rs`, `compression.rs` | one each |
| HTTP | `http.rs`, `route.rs` + `route/tree.rs` (the route index), `client.rs`, `event_stream.rs`, `websocket.rs`, `groups.rs`, `html.rs` (resource URLs) | `http.sk8`, `http/websocket.sk8`, `http/groups.sk8`, `html.sk8` |
| Storage | `sql.rs` (SQLite), `postgres.rs`, `redis.rs` + `redis/` (pool, replies, locks), `tls.rs` (verified TLS for Postgres and Redis) | `sql.sk8`, `redis.sk8` |
| Files and output | `files.rs` (the path checks), `io_files.rs` (`FileReader`, `FileWriter`, `File`), `io.rs` (stdout, stderr), `embed.rs` | `io.sk8`, `embed.sk8` |
| Process | `process.rs` (environment, profile, limits), `shared.rs`, `timers.rs`, `command.rs`, `lock.rs`, `ratelimit.rs`, `channel.rs` + `channel/` (Redis and Postgres pub/sub) | `process.sk8`, `command.sk8`, `lock.sk8`, `ratelimit.sk8`, `channel.sk8` |
| Tooling | `testing.rs` (`describe`, `test`, assertions; a `Recorder` in the VM's host slot), `diagnostics.rs` (`refuse`), `log.rs`, `i18n.rs`, `crypto.rs` | `test.sk8`, `diagnostics.sk8`, `log.sk8`, `i18n.sk8`, `crypto.sk8` |
| Shared helper | `recent.rs`: a bounded most-recently-used cache for compiled regexes and route patterns | none |

Each file's `//!` comment says what the file does and why. Read it
before you change the file.

## Grants and capabilities

Two separate mechanisms limit what a program can reach. This crate
implements the first, and `skate-semantics` implements the second.

**Grants (run time, this crate).** `skate.toml` and the running profile
say what the program may use. The host passes those settings to this
crate before it runs anything:

| Setter | `skate.toml` | Checked in |
|---|---|---|
| `set_files` | `[files]` | `src/files.rs`, for every path |
| `set_destinations` | `[network] destinations` | `src/client.rs`; `client::allowed` for databases and Redis, where `https://*` never counts |
| `set_commands` | `[commands] run` | `src/command.rs` |
| `allow_limits` | `[limits]` | `src/process.rs` (`setLimits` may lower, never raise past these) |
| `set_profile` | the profile's name | `src/process.rs` (`readProfileName`) |
| `set_trusted_origins` | `[http] trustedOrigins` | `src/route.rs` (`checkOrigin`) |
| `set_resource_origins` | `[html] resourceOrigins` | `src/html.rs` |
| `channel::set_limits`, `event_stream::set_settings` | subscriptions, event streams | their modules |

Each takes `thread: bool`. `false` sets the process's value, once, as
`skate serve`, `skate run`, and `skate test` do. `true` sets it for the
calling thread only, and the thread's value has priority. With `true`,
`skate-program`'s development loader, `skate-conformance`, and tests can
run several projects with different grants in one process. **With
nothing set, nothing is allowed**: `files()` falls back to an empty
`Files`, and the destination and command lists start empty.

A refusal is a value, not a panic: `HttpClient.configure` for an unlisted
host returns a `ConfigurationError`, and a path outside `[files]` a
`FileError` whose `problem` is `'notAllowed'`. Each reason names the line
to add to `skate.toml`. If another profile has that line, the reason also
names the profile that lacks it.

**Capabilities (check time, `skate-semantics`).** A package declares
what its code needs (`network`, `files`, `commands`, `environment`,
`log`, `crypto`), and `skate check` infers it from the natives the
package reaches. `classify` in `skate-semantics/src/capabilities.rs`
maps a native's symbol to capabilities; every other native is listed in
`NEEDS_NONE`. Only access to something outside the program counts. To
open a `Database` needs `network` and `files`, but to query one that the
app passed in needs nothing.

## Change recipes

### Add a function to a std file

1. Declare it in `packages/skate/<file>.sk8` with `=> native`, and a `///`
   doc comment. Its name must start with a verb (checked by
   `skate-conformance/tests/std_names.rs`; `to`/`from` + what is converted
   count).
2. Write the body in `crates/skate-std/src/<file>.rs` and add
   `("@skate.<file>.<Type>.<name>", body)` to that module's `NATIVES`.
   Check the symbol against the rules in *Place in the system*: a typo
   compiles without an error, and only `every_std_native_is_implemented`
   finds it.
3. Classify it in `crates/skate-semantics/src/capabilities.rs`: add it to
   `classify` if it uses files, the network, programs, the environment,
   the log, or cryptography, and otherwise to `NEEDS_NONE`
   (`every_std_native_is_classified` in `skate-program/tests/natives.rs`
   fails until you do).
4. Write a corpus case in `corpus/features/<feature>/src/index.sk8` with
   `// describes: "@skate.<file>.sk8"` and a hand-written `// expect:`,
   plus `rejects/` cases for what the checker refuses. Run `make bless`
   and read the new `tree.snap`, `ir.snap`, and `bytecode.snap`.
5. Run `make docs` to regenerate `docs/<minor>/std/<file>.md` from the doc
   comments (`skate-conformance/tests/std_pages.rs` fails if it's stale).
6. Add a line to `CHANGELOG.md` under the top entry, `(unreleased)`.

### Add a new std file

Follow the steps above. Also create `packages/skate/<name>.sk8` with a `//!`
comment (the build script finds it), add `mod <name>;` to `src/lib.rs` and
`.chain(<name>::NATIVES)` to `natives()`, and list `std/<name>` in
`docs/<minor>/contents.toml`. Give the file its own Rust module. If it needs
a third-party crate, call that crate only in that module (see *Invariants*),
so that a smaller build of Skate can leave the file out.

### Add a resource (a handle with settings, like `HttpClient`)

1. Declare `export type <Kind> = native;` and its `configure` in the
   `.sk8` file.
2. In the Rust module, keep settings in a process-wide table by id, call
   `crate::configured("<Kind>", id)` from `configure`, and return
   `Value::Resource` with that `kind`.
3. Add `forget` and `retire` functions and call them from `end_run` and
   `retire` in `src/lib.rs`; add `kept_for` to `kept` if it pools
   connections. `skate-program/tests/handles.rs` shows how to test that
   memory doesn't grow when every request configures a handle.
4. Classify `<Kind>.configure` in `capabilities.rs`.

### Add or change a grant

1. Add the setting to `skate-config` (its schema and `skate explain
   config`), then `make docs` regenerates `docs/<minor>/tools/skate-toml/`.
2. Add a `set_*(value, thread: bool)` here with the process-wide
   `RwLock` and the thread-local override, with "nothing allowed" as the
   default.
3. Call it from every host: `skate-serve/src/main.rs`,
   `skate-run/src/main.rs`, `skate-test/src/main.rs`,
   `skate-program/src/lib.rs` (development), and
   `skate-conformance/src/lib.rs`.
4. Describe it in `docs/<minor>/tools/permissions.md`, and if `skate check` can
   see a literal value in the code, give it a checker diagnostic as
   E0716 and E0769 do for destinations and commands.

### Fix a bug in a native

Add the case that would have found the bug, at the stage that missed it:
a corpus case if the behaviour is visible from Skate, a unit test in the
module for a pure helper, or a `skate-program`/`skate-serve` test for
what needs threads, servers, or a deadline.

## Testing it

- **Unit tests** are in `#[cfg(test)] mod tests` blocks in about thirty
  of the modules (`json.rs`, `files.rs`, `markdown.rs`, `route/tree.rs`,
  `redis/reply.rs`, …). They test the Rust helpers directly, without
  compiling Skate. `markdown.rs` runs CommonMark's own examples from
  `tests/commonmark/spec-0.31.2.json`. There are no `tests/*.rs` targets.
  Run them with `cargo nextest run -p skate-std`.
- **Most native behaviour is tested from Skate, in other crates:**
  - `corpus/features/`: one folder per feature, run through every stage
    by `skate-conformance` (`cargo nextest run -p skate-conformance --test
    features`; `CASE=<name>` narrows it). This is where a std function's
    expected result is written by hand.
  - `crates/skate-program/tests/`: `natives.rs` (every native has a body
    and a classification; std files check and are formatted), and tests
    for what the corpus can't show: `files.rs`, `file_races.rs`,
    `handles.rs`, `native_memory.rs`, `client.rs`, `command.rs`,
    `timers.rs`, `channels.rs`, `websocket.rs`, `event_stream.rs`,
    `refusals.rs`.
  - `crates/skate-test/tests/redis.rs` and `postgres.rs` run `corpus/redis/`
    and `corpus/test/database_portable` against real servers. They start a
    throwaway `redis-server` or `initdb` cluster if one is on `PATH` (or
    `SKATE_TEST_REDIS_BIN` / `SKATE_TEST_POSTGRES_BIN`), use
    `SKATE_TEST_REDIS_URL` / `SKATE_TEST_POSTGRES_URL` if given, and
    otherwise are skipped and say so. `SKATE_TEST_REDIS=required` or
    `SKATE_TEST_POSTGRES=required` makes a skip a failure.
  - `crates/skate-serve/tests/` covers the natives under a real server
    (`postgres_pool.rs`, `postgres_channels.rs`, `session_connections.rs`,
    `connection_groups.rs`, `timers.rs`).
- **Snapshots** for the corpus are rewritten with `make bless`; review
  them with `git diff`.
- **Fuzzing.** The workspace's `fuzz/` (`make fuzz`) has targets for this
  crate's readers of untrusted input: `json_parse`, `toml_build`,
  `multipart`, `form`, and `url_parse`. Each one compares the result with
  a second implementation. The image decoders have their own target,
  `crates/skate-std/fuzz/fuzz_targets/image_parse.rs`, run with `cargo
  +nightly fuzz run image_parse` from `crates/skate-std`.
- No skate-std test is in `.config/nextest.toml`'s run-alone list.
- `make test` before pushing runs the whole suite.

## Invariants and gotchas

- **Paths go through `src/files.rs` only.** `clippy.toml` in this crate
  forbids `std::fs::read`, `File::open`, `rename`,
  `rusqlite::Connection::open`, `UnixStream::connect`, and the rest
  everywhere but `files.rs`, so if a native doesn't use `files.rs`, `cargo
  clippy -- -D warnings` fails. A relative path starts at the profile's
  working directory (under `skate test`, the test's folder), never the
  process's.
- **One file per outside library or effect.** `crypto.rs` is the only
  caller of `aws-lc-rs`, `client.rs` of `ureq`, `command.rs` the only
  file that starts a program, `toml.rs` of the `toml` crate, `image.rs`
  of the image crates, `qr.rs` of `qrcodegen`, `postgres.rs` of
  `tokio-postgres` (the comments in `Cargo.toml` say so). Keep it that
  way. Then a validated crypto module can replace one file, and a
  smaller build of Skate can leave out a std file.
- **A run is a thread.** Each request, test, or timer runs on its own VM
  on one worker thread; `Value` is `Rc`-based and never crosses threads.
  The state that runs share (lock tables, rate-limit counts, pools,
  handles' settings, `Shared`) is in statics behind a `Mutex` or
  `RwLock`. Per-run state (open files, connections a run holds,
  `CONFIGURED`) is thread-local and is cleared by `end_run`, which a
  host must call at the end of every run.
- **The order in `end_run` matters**: first it closes files (a
  `FileWriter` writes its buffered data), then it removes temporary
  folders. It releases locks *before* connections, because the run's own
  connection releases a Redis lock.
- **A trap must not leave half-written files.** Code that a trap can stop
  runs inside `stopping_writers`, which deletes a `'replace'` writer's
  temporary file.
- **Top-level handles outlive the run that made them.** `keep` removes them
  from `CONFIGURED` after a program's load; `retire` releases them when a
  reload replaces the program. If a new resource kind is missing from
  either, its settings leak or are lost.
- **Natives must honour the run's limits.** Call `vm.room_for(bytes)`
  before a large allocation (libzstd's and the decoders' working memory
  isn't counted by the allocator, so `compression.rs` and `image.rs` ask
  for an estimate), and never wait past `vm.deadline()`: `postgres.rs`
  bounds every `block_on` by it, and `command.rs` stops a program at it.
- **Panic or failure.** A failure the program should handle (bad input, a
  refused grant, a server error) is a `Value::failure` of a std error
  record built with `vm.std_record("<Type>", fields)`. A `Trap` is for
  misuse that the types can't prevent (`panic`), or for a value that the
  checker should have refused (`wrong`). `std_record` finds the type and
  its fields by name. A misspelt type gives `null` and a misspelt field
  gets its default, with no error, so the corpus case must check the
  fields.
- **Caches are bounded.** A regex or route pattern can be built from
  request values, so `regex.rs` and `route.rs` keep compiled patterns in
  a per-thread `Recent` cache (`src/recent.rs`), outside any run's memory
  limit. Don't add an unbounded cache whose keys are text from the
  program.
- **`https://*` never covers a database or Redis.** `client::allowed`
  ignores the wildcard. Only `HttpClient` may use it, and only for
  public addresses. It then connects to the same address that it
  checked.
- **`unsafe` is forbidden** in the whole workspace, so process-group
  signalling and `renameat2`/`renameatx_np` use `rustix`.
- **Natives that never run** (`embed.rs`, the public `i18n.rs` ones) still
  need a body and a classification, or loading and `natives.rs` fail.

## See also

- [`../README.md`](../README.md): what every crate is for.
- [`../skate-vm/README.md`](../skate-vm/README.md): `Vm`, `Value`,
  `NativeTable`, and the builtins.
- [`../skate-semantics/README.md`](../skate-semantics/README.md): symbols,
  the std files' embedding, capabilities.
- [`../skate-program/README.md`](../skate-program/README.md): the loader
  and runs that call `end_run`, `keep`, and `stopping_writers`.
- [`../skate-serve/README.md`](../skate-serve/README.md) and
  [`../skate-runtime/README.md`](../skate-runtime/README.md): the server.
- Codec crates: [`skate-compression`](../skate-compression/README.md),
  [`skate-resp`](../skate-resp/README.md),
  [`skate-route`](../skate-route/README.md),
  [`skate-duration`](../skate-duration/README.md),
  [`skate-html`](../skate-html/README.md),
  [`skate-mf2`](../skate-mf2/README.md).
- User docs: the std pages in `docs/<minor>/std/` (generated from the `.sk8`
  files' doc comments), *What a program may reach* in
  `docs/<minor>/tools/permissions.md`, `docs/<minor>/tools/skate-toml/files.md`,
  `network.md`, and `commands.md`, package capabilities in
  `docs/<minor>/tools/packages.md`, handles in
  `docs/<minor>/language/data-and-handles.md`, and what's closed when a run
  ends in `docs/<minor>/learn/how-skate-code-runs.md`.
