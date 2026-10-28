# Skate: products scenario (placeholder)

Skate can't serve pages yet, so this directory only holds this note and the
runner skips the `skate` stack.

## What the app will do

The same as the other stacks' apps in this scenario, per request:

1. Open the database named by the `BENCH_DB` environment variable,
   read-only.
2. Query every row of `products` (`SELECT id, name, category, description,
   price, added_on FROM products ORDER BY id`).
3. Map each row to a `Product` record with typed fields.
4. Render the page with every value HTML-escaped: the price with exactly
   two decimals, everything else as stored.
5. Return it with `Content-Type: text/html; charset=utf-8`.

Nothing may be cached between requests. `scenario.py` in the parent
directory renders the exact page expected (`expected_page`); the runner
compares the app's response with it after normalising whitespace and the
spelling of quote references (`&#39;`, `&#039;` and `&apos;` are all
accepted), so the app may lay out its HTML however it likes.

The app goes here, for example as `app.sk8`.

## Adding Skate to the runner

In `bench/run.py`, fill in `SkateStack` (it already has a name and port):

- `unavailable()`: return `None` when the app exists and the `skate`
  programs are installed, and a reason otherwise.
- `setup()`: anything needed before starting, such as compiling to
  bytecode ahead of time.
- `start()`: start the server with `spawn(...)`, listening on
  `127.0.0.1:<port>` with `ctx.workers` worker processes, and passing
  `BENCH_DB` (and `PORT` and `WORKERS`, if the server takes them from the
  environment). Every process must stay in the process group `spawn`
  creates: don't daemonise, so the runner can measure and stop them all.
- `versions()`: the `skate` version, for the results.

Then add `"skate"` to `DEFAULT_STACKS`.
