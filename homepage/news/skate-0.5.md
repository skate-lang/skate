Skate 0.5 is available. This is a small release with two main goals:

- **Make upgrades easier.** A program that you built with one release of
  0.5 runs on every other release of 0.5.
- **Use clearer words.** The documentation and Skate's messages are now
  simpler to read, and some names in the code changed with them.

## Built programs {#built-programs}

`skate build` writes your project as one file, a `.sk8r`. In 0.4, that
file held compiled code and a part of the standard library. It now holds
your program's source, and Skate compiles it when it starts.

- **Fixes reach your program without a new build.** When you install a
  release such as 0.5.1, restart the server. Your program then uses the
  new standard library.
- **You can go back.** The same file also runs on an older release of
  0.5.
- **Files are smaller**, because they no longer hold the standard
  library.

This has two costs. A start takes longer: about 70 ms for a small
program, where it took 4 ms. The speed of requests does not change. Also,
anyone who has the file can read your source, so never write a password
or a key in it.

## Clearer words {#clearer-words}

- **The documentation** uses shorter sentences and one word for each
  idea. Each page explains a term where it first uses it.
- **Errors, warnings, and help** have simpler wording. The error codes
  did not change.
- **Some names changed** to words that other languages and frameworks
  use. For example, `addStep` is now `addMiddleware`.

## Upgrading from 0.4 {#upgrading}

First, [install 0.5](/install). Then run this command in each project:

```sh
skate check --write
```

The command moves the project to 0.5, and renames two settings in
`skate.toml`: `log.minimumLevel` and `server.shutdownTimeout`. Make these
changes yourself:

- **Rename `addStep` to `addMiddleware`.** If you use `router.routes`,
  also rename a route's `steps` to `middleware`.
- **Rename `decrypt`'s parameter**, if you pass it by name:
  `key.decrypt(sealed = …)` is now `key.decrypt(encrypted = …)`.
- **Build each `.sk8r` file again.** Run `skate build`. Skate 0.5 refuses
  a file from 0.4.

If a script or a test reads the text of Skate's messages, check it too.

## Everything that changed {#changelog}

[The changelog](https://github.com/skate-lang/skate/blob/v0.5.0/CHANGELOG.md)
lists every change and tells you what to do for each one.
