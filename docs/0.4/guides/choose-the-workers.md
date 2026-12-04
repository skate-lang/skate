# Choose how many workers to run

A worker is one of the server's threads that run requests, one request at a time ([*The request lifecycle*](../tools/request-lifecycle.md)). By default there are as many as the machine has CPU cores, which is right while requests spend their time computing. A request that waits on a database on another machine keeps its worker waiting too, so with the default most of the cores can sit idle while every worker is busy and requests queue. This guide measures how much of a request is waiting and sets [`workers`](../tools/skate-toml/server.md#workers) to match, then checks that the database can take the connections.

## Measure the time spent waiting {#measure}

Run the server under load like production's: a load-testing tool against a staging copy, with `workers` a fixed number, say the cores. While it runs, check two things:

- **Are the workers all busy?** [`skate serve status`](../tools/reloading.md) shows them, and the requests waiting for one: `workers 24 (24 busy), 37 requests waiting`. If some are idle, the load isn't high enough to tell anything yet.
- **How much of the CPU is the server using?** `top` or `ps -o %cpu -p <pid>`, for the process id `status` gives: 600% on 24 cores is a quarter of them.

All the workers busy with a quarter of the cores means each worker computes for a quarter of a request's time and waits for the rest. A request's whole time is in the log line the server writes as it finishes (`GET /entries 200 4ms`, with [`log.requests`](../tools/skate-toml/log.md#requests) on), which counts from when its head arrived, so the time its body took to arrive and the time it waited for a worker are in it too: read it for a request with no large body, while the server isn't busy.

## Set the workers {#set}

Divide the workers by the share of the cores they kept busy: 24 workers keeping a quarter of the cores busy want 24 ÷ ¼ = 96. That's the cores × (a request's whole time ÷ its time computing): a request of 4ms with 1ms of computing, on 24 cores, is 24 × 4 ÷ 1 = 96 too.

```toml
[profiles.production.server]
workers = 96
```

Run the load again: the cores should now be close to fully used, or some workers idle. If the cores were already close to fully used with every worker busy, more workers won't help: the server needs more machines, or the requests less computing. Each worker costs memory and open files, and [`workers`](../tools/skate-toml/server.md#workers) says how much; a server whose top-level constants would take more than [`limits.shared`](../tools/skate-toml/limits.md#shared) for that many workers refuses to start, saying so.

## Keep under the database's connection limit {#database-connections}

A server keeps as many idle connections to each database as it may have workers (`workers`, or its `maximum`), and a running request holds one of them, so a server holds about as many connections to a database as it has workers. Every server running the app holds its own, so **the workers × the servers must stay under the database server's own limit**: PostgreSQL's `max_connections`, 100 by default, a few of them kept for superusers. Two servers of 96 workers need 192.

Past the limit, put PgBouncer between the servers and the database, in transaction mode: it lends each transaction one of a few dozen real connections, however many workers ask. Transaction mode changes what a connection keeps between statements; [`@skate.sql`](../std/sql.md#postgres) says what that means for a Skate program, and [`@skate.channel`](../std/channel.md#postgres) why a channel's listener has to reach Postgres itself.
