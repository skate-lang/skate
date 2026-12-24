# The skate commands

Every tool is a command of `skate`. Each one has a page of its own in [*Tools and the server*](../tools/skate.md), and `skate <command> --help` prints its options.

- **[`skate init`](../tools/init.md)** starts a project: a web app, or a library that other projects add.

  ```sh
  skate init guestbook
  skate init billing --kind library --name @acme.billing
  ```

- **[`skate check`](../tools/check.md)** reports what's wrong with a project's code: errors, warnings, and formatting. With `--write`, it also formats the files and applies the fixes that can't change what the code means.

  ```sh
  skate check
  skate check --write
  ```

- **[`skate test`](../tools/test.md)** runs a project's tests: every file whose name ends in `.test.sk8`.

  ```sh
  skate test
  ```

- **[`skate serve`](../tools/serve.md)** runs a web app under the Skate server. `stop`, `status`, and `reload` control a server that runs in the background.

  ```sh
  skate serve --profile development    # http://127.0.0.1:8080
  skate serve reload
  ```

- **[`skate run`](../tools/run.md)** runs a script: a file that exports `main`. The parameters of `main` are the script's command line.

  ```sh
  skate run src/scripts/prune.sk8 --days 30
  ```

- **[`skate build`](../tools/build.md)** compiles a project into one `.sk8r` file, for deploying. `skate serve` and `skate run` take this file in place of the source.

  ```sh
  skate build                 # writes guestbook.sk8r beside skate.toml
  skate serve guestbook.sk8r
  ```

- **[`skate package`](../tools/packages.md)** adds, removes, fetches, and upgrades the packages a project uses.

  ```sh
  skate package add @acme.billing <git url> 1.4.0
  skate package upgrade
  ```

- **[`skate explain`](../tools/check.md)** explains a diagnostic code, with examples and fixes. `skate explain config` prints every `skate.toml` setting.

  ```sh
  skate explain E0304
  ```

- **[`skate keys`](../tools/keys.md)** makes a new key for [`@skate.crypto`](../std/crypto.md): `encryption`, or a `signing` key pair.
- **[`skate doc`](../tools/doc.md)** prints a file's documentation as Markdown: `skate doc src/lib/users.sk8`.
- **`skate lsp`** is the language server that an editor runs ([*Editor support*](../tools/editors.md)).

A project's `skate.toml` configures it ([*skate.toml*](../tools/skate-toml.md)). It says what the project may read, write, and connect to. It also holds the project's profiles, such as `development` and `production`.

[*Your first app*](first-app/hello.md) uses `skate serve`, `skate check`, and `skate test` as it builds an app, step by step.
