Skate 0.3 is available. With this release, the server reloads an app
while it serves, connections can stay open, and code can run later. An
app can also have scripts beside it.

## What's new {#new}

- **WebSockets and event streams**, in `@skate.http`. The server holds
  the connections on its own threads.
- **Channels**, in `@skate.channel`, publish a message to every process
  through Postgres or Redis.
- **Code that runs later**: `Timers` and `Shared` in `@skate.process`,
  and an `onStart` that runs once before the first request.
- **Scripts**: `skate run` runs a `.sk8` file that exports `main`. The
  parameters of `main` say what the script reads from its command line.
- **Steps and route groups**, for code that several routes share, such as
  a sign-in check.
- **Translations**, in `@skate.i18n`, from MessageFormat 2 files. Skate
  checks every message in every language.
- **More of the standard library**: files in `@skate.io`, running
  another program (`@skate.command`), TOML (`@skate.toml`), Markdown
  (`@skate.markdown`), QR codes, and IP addresses.
- **`skate init`** creates an app that you can check, test, and serve
  without changes.
- **`skate serve reload`** reloads a running server.
- **Names** can use letters from any script, and emoji.
- **The documentation** is in chapters, with one folder per version.

## Upgrading from 0.2 {#upgrading}

[Install 0.3](/install), then run this in each project:

```sh
skate check --write
```

The command moves the project to 0.3 and makes some of the changes for
you. It also reports the code that you must change. These are the
largest changes:

- **A web app exports `app`**, an `Application`, instead of `main`:
  `export constant app = Application.create(onRequest = respond);`.
- **The context is the last parameter** of every function the server
  calls: a handler is `(request, response, context)`. If a handler
  doesn't use the context, leave the parameter out.
- **An optional field needs a default** in a type that you decode:
  `note: string | null = null`.

## Everything that changed {#changelog}

[The changelog](https://github.com/skate-lang/skate/blob/v0.3.0/CHANGELOG.md)
lists every change and tells you what to do for each one.
