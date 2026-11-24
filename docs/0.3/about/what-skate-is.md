# What Skate is

- **A general-purpose language, built first for the web**, aimed at PHP's ease of deploying and running a site. Today Skate code runs on a bytecode VM written in Rust, in one of three ways: as a web app under the Skate server, as a script, or as tests.
- **Native compilation** **(later)** builds binaries from the same language, with no VM. Every language feature applies to both, and nothing in the language itself depends on the web: requests and responses come from the standard library.
- **Lessons from PHP built in:** dependencies are passed explicitly, SQL is only written through safe templates, HTML is escaped automatically, there's no truthiness, and errors are explicit and typed.
- **Easy to read and generate:** one obvious way to write each thing, a formatter with no settings, and diagnostics that suggest a concrete fix.
- Files use the `.sk8` extension and projects are configured by `skate.toml`. Skate is statically and strictly typed.
