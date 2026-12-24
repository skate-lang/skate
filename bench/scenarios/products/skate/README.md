# Skate: products scenario

`src/index.sk8` does what the other stacks' apps do. For each request:

1. Query every row of `products` (`SELECT id, name, category,
   description, price, added_on FROM products ORDER BY id`).
2. Read each row into a `Product` record with typed fields.
3. Render the page in an `html` template, which escapes every value;
   show the price with exactly two decimals (`toFixed(2)`), and
   everything else as stored.
4. Send it with `Content-Type: text/html; charset=utf-8`.

Nothing is cached between requests. The database is configured once at
load (`Database.configure` does no I/O); each request takes a connection
from the runtime's pool and returns it when the request ends.

Skate can't read environment variables yet, so instead of `BENCH_DB` the
app opens `data.sqlite` next to its `skate.toml`. `SkateStack` in
`bench/run.py` writes a `skate.toml` in `bench/.work/products/skate/`
(the source directory, the port, and the workers), links `data.sqlite`
there to the scenario's database, and serves that `skate.toml`. The
`skate.toml` in this directory is for `skate check` and the editors.
