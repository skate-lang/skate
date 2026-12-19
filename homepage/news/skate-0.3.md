Skate 0.3 is out. It's the first release built around a web app's
whole life: a server that reloads while it serves, connections that
stay open, code that runs later, and scripts beside the app.

## What's new {#new}

- **WebSockets and event streams**, in `@skate.http`, with the server
  holding connections on its own threads, and **channels**
  (`@skate.channel`), to publish a message to every process on
  Postgres or Redis.
- **Code that runs later**: `Timers` and `Shared` in `@skate.process`,
  and an `onStart` that runs once before the first request.
- **Scripts**: `skate run` runs a `.sk8` file that exports `main`,
  with its command line read from `main`'s parameters.
- **Steps and route groups**, for what several routes share, such as
  signing in.
- **Translations**, in `@skate.i18n`, from MessageFormat 2 files, with
  every message checked in every language.
- **More of the standard library**: files in `@skate.io`, running
  another program (`@skate.command`), TOML (`@skate.toml`), Markdown
  (`@skate.markdown`), QR codes and IP addresses.
- **`skate init`** starts an app that checks, tests and serves as it
  is, and **a running server reloads** on `skate serve reload`.
- **Names in any script**, and of emoji.
- **The documentation is in chapters**, one folder per version.

## Upgrading from 0.2 {#upgrading}

[Install 0.3](/install), then run this in each project:

```sh
skate check --write
```

It moves the project to 0.3, makes the changes it can make for you,
and reports the code you have to change. The biggest are:

- **A web app exports `app`**, an `Application`, instead of `main`:
  `export constant app = Application.create(onRequest = respond);`.
- **The context comes last** in every function the server calls: a
  handler is `(request, response, context)`, and one that doesn't use
  the context leaves it off.
- **A field that may be left out needs a default** in a type you
  decode: `note: string | null = null`.

## Everything that changed {#changelog}

[The changelog](https://github.com/skate-lang/skate/blob/v0.3.0/CHANGELOG.md)
lists every change, and what each one needs from you.
