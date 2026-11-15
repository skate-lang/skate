# Web benchmarks

A small suite that serves the same pages from PHP, TypeScript, Python and
Skate, to see roughly how Skate's web mode compares
with them, to catch performance regressions and to find hotspots.

It isn't part of `cargo test` or the git hooks: run it by hand now and
then. Numbers from a laptop are noisy, so compare runs from the same
machine, with as little else running as possible, and treat small
differences as noise.

## Running

```sh
make bench                                # every scenario and stack, 30 s each
make bench STACKS=php                     # one stack
make bench STACKS=php,python SCENARIOS=products
make bench DURATION=10s CONCURRENCY=32
make bench REQUESTS=20000                 # a fixed number of requests instead of a duration
python3 bench/run.py --help               # the same options as flags
```

| Variable / flag              | Default                  | Meaning                                         |
|------------------------------|--------------------------|-------------------------------------------------|
| `STACKS` / `--stacks`        | `php,typescript,python,skate` | stacks to run                              |
| `SCENARIOS` / `--scenarios`  | all                      | scenarios to run                                |
| `DURATION` / `--duration`    | `30s`                    | how long to apply load                          |
| `REQUESTS` / `--requests`    | unset                    | send this many requests instead                 |
| `CONCURRENCY` / `--concurrency` | `16`                  | concurrent connections                          |
| `WARMUP` / `--warmup`        | `5s`                     | unmeasured load before measuring (`0`: none)    |
| `WORKERS` / `--workers`      | `4`                      | server worker processes, the same for each stack |

### Requirements

- Python 3.10 or later for the runner (standard library only).
- [`oha`](https://github.com/hatoo/oha), the load generator:
  `brew install oha`.
- PHP 8.4+ with `php-fpm` and the PDO SQLite driver, and nginx.
- Node 23.6+ (it runs `.ts` files directly and has `node:sqlite`).
- Python 3.10+ with `venv`. The runner creates `bench/.venv` and installs
  Flask, Jinja2 and gunicorn there from `stacks/python/requirements.txt`.
  It uses the Python that runs it, or `BENCH_PYTHON` if set.
- Rust's `cargo`, for Skate: the runner builds `skate-serve` from this
  checkout (`cargo build --release`), so a run measures the code you have.
  Set `BENCH_SKATE` to a directory holding `skate-serve` to use other
  programs instead (an installed release, say).

Nothing is installed globally or needs `sudo`. nginx and php-fpm run in the
foreground as you, from configs the runner generates in `bench/.work/`, on
their own ports; they never read or touch a system nginx or php-fpm
configuration or service.

## What a run does

For each scenario and stack, the runner:

1. sets up what's missing: the scenario's SQLite database (in
   `bench/.work/`), the virtualenv, generated configs;
2. starts the server and waits until it answers;
3. checks the response against the page the scenario expects;
4. warms the server up;
5. applies load with `oha`, sampling the servers' memory with `ps` four
   times a second;
6. stops the server, then checks no process is left behind (also on
   failure or Ctrl-C).

It prints a table at the end, and writes the results to `bench/results/`
(gitignored) as `<timestamp>.json`, with every measurement and oha's raw
output, and `<timestamp>.txt`, the table. The server logs of the last run
are in `bench/.work/<scenario>/<stack>.log`.

Measured:

- **Latency** in milliseconds at p50, p95 and p99, plus the maximum, both
  to the first byte of the response (TTFB) and to the last byte. The table
  shows TTFB p50 only; the JSON has the rest.
- **Throughput** in requests per second.
- **Errors**: failed requests plus responses with any status but the
  scenario's (200, or its `STATUS`).
- **Memory**: peak and average RSS, summed over every process of the
  stack, in MiB.

### The stacks

All of them use the same number of worker processes (`WORKERS`), each on
its own port, and keep no query results or rendered output between
requests.

| Stack        | Port  | Server                                                                 |
|--------------|-------|------------------------------------------------------------------------|
| `php`        | 18081 | nginx (one worker) in front of PHP-FPM with a static pool of `WORKERS` workers over a Unix socket; opcache on without timestamp checks, JIT off (`stacks/php/`). PDO SQLite, a new connection per request. |
| `typescript` | 18082 | Node running `server.ts` directly (type stripping), a `node:cluster` primary with `WORKERS` workers, `node:http`, `node:sqlite` with one connection per worker. |
| `python`     | 18083 | gunicorn with `WORKERS` gthread workers of one thread each running Flask; Jinja2 with autoescaping; stdlib `sqlite3` with a new connection per request. |
| `skate`      | 18084 | `skate serve` with `WORKERS` worker threads in one process, from a `skate.toml` the runner writes in `bench/.work/products/skate/` (next to a link to the database). SQLite connections are pooled by the runtime and reused across requests. |

Each app does what is natural for its stack: PHP and Flask connect per
request, and a long-running Node worker keeps its connection open. Every
stack uses HTTP keep-alive. gunicorn's default sync worker doesn't, so it
uses gthread workers with one thread: they handle one request at a time,
like the sync worker, but keep connections open. With the sync worker the
load generator ran out of local ports within seconds (each closed
connection holds one in TIME_WAIT).

The memory figure counts every process: nginx's master and worker plus
PHP-FPM's master and workers; gunicorn's master and workers; Node's
primary and workers; Skate's one process.

## Scenarios

### `products`

A SQLite table of 100 products (id, name, category, a description of one
to nine sentences, a price and a date), some with values that need
escaping (`<`, `>`, `&` and quotes) and some with non-ASCII text. Per
request, each app queries all the rows, maps them to its natural typed
row (a readonly class, an interface, a dataclass), renders a complete HTML
page with a table, escaping every value, and returns it (about 30 KB).

### `stylesheet` and `stylesheet-revalidated`

A generated 150 KB CSS file (committed, in the Skate app), served at `/site.css` from memory with an
`ETag` of its contents and `Cache-Control: no-cache`. Skate embeds it in
the program (`embedFile` and `routes.addFile`); the TypeScript app reads
it once at start. `stylesheet` asks for it as a browser does the first
time (`200`, the whole file); `stylesheet-revalidated` sends its tag in
`If-None-Match`, as a browser does on every later visit, and is answered
`304` with no body. Only Skate and TypeScript have these apps: PHP and
Python would hand the file to nginx or a static-file middleware, which
measures something else.

### `routes`

A `Routes` table of 20 routes, built at load: a listing and a detail
route for each of seven sections of 100 items, whose handlers hold the
section's items, and five pages whose handlers hold their text. The
request is `GET /status`, whose handler holds nothing and answers `ok`,
so it measures what a request pays for the routes it doesn't take.
Only Skate has an app: the cost it looks for is how Skate's top-level
constants reach a request.

### Response check

`scenario.py` renders the expected page from the database. Before
measuring, the runner fetches the page from the stack and compares it
with that after normalising whitespace and the spelling of the quote
references, which differ between `htmlspecialchars`, Jinja2 and the
TypeScript escape function (`&#39;`, `&#039;` and `&apos;`; `&quot;` and
`&#34;`). Any other difference fails the stack, with a diff.

### Adding a scenario

Create `scenarios/<name>/` with:

- `scenario.py` defining `PATH` (the URL path to request),
  `create_database(path)` (deterministic) and `expected_page(db_path)`;
- one directory per stack, following the same conventions as
  `products`: `php/index.php` (the front controller nginx sends every
  request to), `typescript/server.ts`, `python/app.py` (a WSGI `app`).
  Every app reads the database path from `BENCH_DB`; the TypeScript app
  also reads `PORT` and `WORKERS`.

A scenario can also set, all optional:

- `create_files(directory)` instead of (or as well as) `create_database`:
  writes the files its apps serve. The runner writes them into a fresh
  `bench/.work/<name>/files/`, copies them next to the Skate stack's
  `skate.toml` (where `embedFile` reads from) and gives the TypeScript
  app the directory in `BENCH_FILES`;
- `REQUEST_HEADERS`, a dict sent with every request (the check's and
  oha's);
- `STATUS` (default 200) and `CONTENT_TYPE` (default `text/html`, always
  with `charset=utf-8`; `None` for a response without a body), which the
  check expects;
- `APP`, another scenario's name, to serve its apps with this
  scenario's requests.

`expected_page` may return bytes, compared exactly, instead of text.

A stack whose directory is missing is skipped. The runner finds the new
scenario by itself.

## Finding hotspots

The runner only measures. To see where the time goes, start a stack's
server by hand (the commands are in `run.py`, and `bench/.work/` holds the
generated configs after a run) and profile it while `oha` applies load,
for example `oha -z 20s -c 16 http://127.0.0.1:18082/`. None of these
tools are installed by the suite.

**TypeScript (Node)**

- `node --cpu-prof server.ts` writes a `.cpuprofile` per process on exit;
  open it in Chrome DevTools (Performance tab) or speedscope. Set
  `WORKERS=1` to get one profile to read.
- `node --prof server.ts`, then `node --prof-process isolate-*.log`, for
  V8's tick profiler.
- `node --inspect server.ts` and Chrome's `chrome://inspect` for live CPU
  and heap profiles; `--heap-prof` for allocation sampling.
- `0x` or `clinic flame` (npm) for flame graphs.

**Python**

- [py-spy](https://github.com/benfred/py-spy):
  `py-spy record -o profile.svg --pid <worker pid>` (or `--subprocesses`
  on the gunicorn master) gives a flame graph without changing the app;
  `py-spy top` shows a live view. It may need `sudo` on macOS.
- `python -m cProfile` on a single request, or a WSGI profiling
  middleware such as `werkzeug.middleware.profiler.ProfilerMiddleware`.

**PHP**

- [SPX](https://github.com/NoiseByNorthwest/php-spx): a low-overhead
  profiler with a web UI; enable it in `stacks/php/php.ini` with
  `extension=spx.so` and `spx.http_enabled=1`.
- Xdebug's profiler (`xdebug.mode=profile`) writes cachegrind files for
  KCachegrind or QCacheGrind; it is slow, so use it to find hotspots, not
  to measure.
- Set `pm.max_children = 1` in the generated `php-fpm.conf` to profile one
  worker.

**Any stack**

- macOS Instruments (Time Profiler) or `sample <pid> 10` for native
  stacks, including Skate's VM; on Linux, `perf
  record -g -p <pid>`.

## The checker

`make bench-checker [FILES=300] [RUNS=10]` generates a project of valid
Skate in `bench/.work/checker/` and times `skate check` on it. The time
includes starting the program and parsing, so it's an upper bound on
what the language server spends re-analysing a project after an edit.
Run it after changes to the checker; the language server should stay
well under about 100 ms per re-analysis.
