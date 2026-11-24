# What Skate is

- **A language for websites and JSON APIs**, aimed at PHP's niche: easy to deploy and run. A request comes in, code runs, a response goes out.
- **Two modes of one language.** **Web mode** compiles to bytecode that runs on a VM written in Rust. **Compiled mode** (later) builds native binaries for general-purpose and systems programming, with a `main` entry point. Every language feature applies to both modes.
- **Lessons from PHP built in:** dependencies are passed explicitly, SQL is only written through safe templates, HTML is escaped automatically, there's no truthiness, and errors are explicit and typed.
- **Easy to read and generate:** one obvious way to write each thing, a formatter with no settings, and diagnostics that suggest a concrete fix.
- Files use the `.sk8` extension and projects are configured by `skate.toml`. Skate is statically and strictly typed.
