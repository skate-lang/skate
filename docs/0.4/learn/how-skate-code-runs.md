# How Skate code runs

Skate code runs in one of three ways: under the Skate server, as a script, or under the test runner. Each has a lifecycle: something starts, your code handles it, and when it's done, everything your code opened (a database connection, a file, a program it started) is closed, and the next one starts with nothing left over.

- **Under the Skate server**, each request has the same lifecycle. [`skate serve`](../tools/serve.md) loads the program once, computing its top-level constants and building the app's context, then calls the app's `onRequest` for each request that arrives, and sends the response it returns. A timer firing, a WebSocket message and a message on a channel each have the same lifecycle as a request. [*The request lifecycle*](../tools/request-lifecycle.md) covers the workers, the limits and what happens when a request fails.
- **A script**'s lifecycle runs from the start until its `main` returns. [`skate run`](../tools/run.md) loads the program, reads the command line into `main`'s parameters, and calls it; the process ends when `main` returns, with its exit status saying how it went.
- **Under the test runner**, each test has its own lifecycle. [`skate test`](../tools/test.md) runs each test with a fresh, empty folder as its working directory, and nothing a test sets up, such as an `intercept`, outlives it.

Every standard-library file works in all three, in an app, a script and a test: what differs is what each may reach, the files, network destinations and programs `skate.toml` grants it ([*What a program may reach*](../tools/grants.md)), and each file's page says which grants its functions need.

## What carries over {#what-carries-over}

**The top-level constants**, computed as the program loads, and under the server the app's context, which is built once and handed to each request. Both are frozen, so no request can change what the next one sees. Anything else that lasts is kept outside the program: in a database, a file, a session store or Redis.

Two things are made to outlast the request that made them, and say so by name: a timer (`Timers.set`, in [`@skate.process`](../std/process.md#timers-and-shared-values)), which fires later as a lifecycle of its own, and a `Shared` value. A script that ends drops the timers it set, and logs them, since nothing is left to fire them.

## What's closed when it's done {#cleanup}

When a request, a script or a test is done, whether it succeeded, failed or panicked:

- **A database connection goes back to its pool**, and a transaction still open is rolled back ([`@skate.sql`](../std/sql.md)).
- **A file left open is closed.** What its writer held back is written, and a `'replace'` put in place, unless it panicked ([`@skate.io`](../std/io.md)).
- **A lock is given back**, and so is a session's ([`@skate.lock`](../std/lock.md), [`@skate.session`](../std/session.md)).
- **A program it started is stopped**, along with anything that program left running: `SIGTERM`, then `SIGKILL` two seconds later ([`@skate.command`](../std/command.md)).

`defer` runs as a function returns, so it's for what a function opens and closes itself, earlier than this. A panic doesn't run `defer`; what's listed here is closed anyway.
