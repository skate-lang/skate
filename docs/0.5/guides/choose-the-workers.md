# Choose how many workers to run

A worker is one of the server's threads that run requests, one request at a time ([*The request lifecycle*](../tools/request-lifecycle.md)). By default, there are as many workers as the machine has CPU cores. That is right when requests spend their time computing.

A request that waits on a database on another machine keeps its worker waiting too. With the default, every worker can then be busy, and requests can queue, while most of the cores are idle. This guide shows how to measure how much of a request is waiting, set [`workers`](../tools/skate-toml/server.md#workers) to match, and check that the database can take the connections.

## Measure the time spent waiting {#measure}

Run the server under a load like production's: use a load-testing tool against a staging copy, and set `workers` to a fixed number, such as the number of cores. While it runs, check two things:

- **Are the workers all busy?** [`skate serve status`](../tools/reloading.md) shows how many are busy, and how many requests wait for a worker: `workers 24 (24 busy), 37 requests waiting`. If some workers are idle, the load isn't high enough yet, so increase it.
- **How much of the CPU does the server use?** Run `top` or `ps -o %cpu -p <pid>`, with the process id that `status` gives. On 24 cores, 600% is a quarter of the cores.

If all the workers are busy but use only a quarter of the cores, each worker computes for a quarter of a request's time and waits for the rest.

The server writes a request's whole time in a log line when the request finishes (`GET /entries 200 4ms`), if [`log.requests`](../tools/skate-toml/log.md#requests) is on. That time starts when the request's head arrives, so it includes the time the body took to arrive and the time the request waited for a worker. For a useful figure, read the line of a request with no large body, while the server isn't busy.

## Set the workers {#set}

Divide the number of workers by the share of the cores they kept busy. If 24 workers keep a quarter of the cores busy, you need 24 ÷ ¼ = 96 workers.

This is the same as the cores × (a request's whole time ÷ its time computing). For a request of 4ms with 1ms of computing, on 24 cores, that is also 24 × 4 ÷ 1 = 96.

```toml
[profiles.production.server]
workers = 96
```

Run the load again. The cores should now be close to fully used, or some workers should be idle. If the cores were already close to fully used when every worker was busy, more workers won't help: add machines, or reduce the computing that each request does.

Each worker costs memory and open files, and [`workers`](../tools/skate-toml/server.md#workers) says how much. If the top-level constants would take more than [`limits.shared`](../tools/skate-toml/limits.md#shared) for that many workers, the server refuses to start and says why.

## Keep under the database's connection limit {#database-connections}

For each database, a server keeps up to as many idle connections as it may have workers (`workers`, or its `maximum`). A running request holds one of those connections. So a server holds about as many connections to a database as it has workers.

Every server that runs the app holds its own connections, so **the workers × the servers must stay under the database server's own limit**. For PostgreSQL, that is `max_connections`: 100 by default, with a few of them kept for superusers. Two servers of 96 workers need 192.

If you need more connections than the limit, put PgBouncer between the servers and the database, in transaction mode. It keeps a few dozen real connections, and lends one to each transaction, however many workers ask. Transaction mode changes what a connection keeps between statements: [`@skate.sql`](../std/sql.md#postgres) says what that means for a Skate program, and [`@skate.channel`](../std/channel.md#postgres) says why a channel's listener must connect to Postgres itself.
