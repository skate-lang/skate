# How Skate code runs

Skate code runs in one of three ways: under the Skate server, as a script, or under the test runner. Each way has a lifecycle. Something starts, and your code handles it. When it's done, everything your code opened (a database connection, a file, a program it started) is closed. The next one starts with nothing left over.

- **Under the Skate server**, each request has the same lifecycle. [`skate serve`](../tools/serve.md) loads the program once: it computes the top-level constants and builds the app's context. It then calls the app's `onRequest` for each request that arrives, and sends the response that `onRequest` returns. A timer that fires, a WebSocket message, and a message on a channel each have the same lifecycle as a request. [*The request lifecycle*](../tools/request-lifecycle.md) covers the workers, the limits, and what happens when a request fails.
- **A script**'s lifecycle runs from the start until its `main` returns. [`skate run`](../tools/run.md) loads the program, reads the command line into `main`'s parameters, and calls `main`. The process ends when `main` returns, and its exit status says how the script went.
- **Under the test runner**, each test has its own lifecycle. [`skate test`](../tools/test.md) runs each test with a fresh, empty folder as its working directory. Nothing a test sets up, such as an `intercept`, stays after the test ends.

Every standard-library file works in an app, a script, and a test. The difference is what each of the three may reach: the files, network destinations, and programs that `skate.toml` allows it ([*What a program may reach*](../tools/permissions.md)). Each file's page says which permissions its functions need.

## What carries over {#what-carries-over}

**The top-level constants** carry over: Skate computes them as the program loads. Under the server, the app's context carries over too: it's built once and given to each request. Both are frozen, so no request can change what the next one sees. Keep anything else that must last outside the program: in a database, a file, a session store, or Redis.

Two things are made to outlast the request that made them, and your code asks for each by name: a timer (`Timers.set`, in [`@skate.process`](../std/process.md#timers-and-shared-values)) and a `Shared` value. A timer fires later, with a lifecycle of its own. When a script ends, it drops the timers it set and logs them, because nothing is left to fire them.

## What's closed when it's done {#cleanup}

When a request, a script, or a test is done, whether it succeeded, failed, or panicked:

- **A database connection goes back to its pool**, and a transaction still open is rolled back ([`@skate.sql`](../std/sql.md)).
- **A file left open is closed.** Unless the code panicked, what the file's writer has buffered is written, and a `'replace'` is put in place ([`@skate.io`](../std/io.md)).
- **A lock is given back**, and so is a session's lock ([`@skate.lock`](../std/lock.md), [`@skate.session`](../std/session.md)).
- **A program it started is stopped**, along with anything that program left running. Skate sends `SIGTERM`, then `SIGKILL` two seconds later ([`@skate.command`](../std/command.md)).

`defer` runs as a function returns, which is earlier than this. Use it for what a function opens and closes itself. A panic doesn't run `defer`, but what's listed here is closed anyway.
