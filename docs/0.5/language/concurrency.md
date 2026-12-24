# Concurrency (later)

**No async functions.** I/O goes through handles. The runtime behind a handle decides whether waiting blocks a thread or yields to a scheduler, so the same libraries serve both modes. Concurrency comes from standard functions that return ordinary values, `parallel([…])` and `race([…])`. The group they start owns timeouts and cancellation.

**None of this exists**, and the names are provisional. A request runs on one VM, so nothing here can run Skate code simultaneously. What such functions could deliver is overlapped *waiting*, which is what `Promise.all` does, rather than parallelism. It is undecided what a program may pass in: handle operations the runtime can issue, or arbitrary functions, which would need a VM each. That choice decides whether `parallel` can be an honest name.
