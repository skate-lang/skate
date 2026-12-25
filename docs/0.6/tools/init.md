# skate init

**`skate init <directory>`** starts a web app, and **`skate init <directory> --kind library --name @acme.billing`** starts a library. The directory is required: use `.` for the current one. If the directory isn't there, the command creates it, with any missing parents.

A web app has no name, because the directory is its name. A library's name has a scope, so Skate can't work it out from the directory. `--name` is therefore required with `--kind library`, and refused without it.

- **A web app** gets these files, and no database (a comment on `Context` says where one goes):
  - `skate.toml` names the running Skate under `[project] skate`. Its comments point at `skate explain config`, and say that the program opens no file and connects nowhere until `[files]` and `[network]` say so. It declares no profile, so both built-in ones apply.
  - `src/index.sk8` follows the entrypoint flow ([`@skate.http`](../std/http.md)). It has an explicit `Context`, and an `app` that serves `respond`, which passes a failure to `response.answer`. Its `Routes` table has a whole page at `GET /` (`Page.create().addStylesheet('/site.css')`, finished with a title and a body, its interpolation escaped) and a JSON greeting at `GET /greetings/:name`. It embeds the stylesheet `assets/site.css` with `embedFile`, and serves it with `addFile`.
  - `src/index.test.sk8` holds five tests that call the app's `onRequest` with a context of their own.
  - `assets/site.css` is a small classless stylesheet (a system font, a narrow column, light and dark).
  - `README.md` gives the commands to run the app and the settings that production needs: the host names under `[http] hosts`, and behind a proxy the profile's `trustedProxies`, `forwardedHeader`, and `scheme`.
  - `.gitignore` keeps out what `skate build` writes.
- **A library** gets the same `skate.toml` with a `[package]` table (the name you gave, `version = '0.1.0'`, `exports = ['index']`), one exported function with its test, a `README.md`, and a `.gitignore`. `skate serve` and `skate build` say that a library has nothing to serve, and don't ask for an `app`.
- **What it writes works as it is:** `skate check` finds nothing in it, and `skate test` passes. A web app builds, and serves its page, its JSON, and its stylesheet.
- **It asks nothing, runs no other program (not `git`), and never replaces a file.** If a `README.md` or `.gitignore` is already there, as in a cloned repository, the command leaves it as it is and reports it, with any `.gitignore` lines to add. Other files in the directory don't matter. There's no `--force`. If a write fails, the command removes what it created.

  Before it writes anything, the command refuses:
  - a directory that is already a project (E0730);
  - a directory that holds a file it would write (E0731);
  - a path that is a file (E0733);
  - a directory that is another project's source folder itself (E0777). The error suggests a folder inside it or beside it;
  - a `--name` that isn't a package name (E0734). The error suggests a name made from what you typed.
- **Inside another project's source folder, it starts another project.** A folder that holds a `skate.toml` of its own is left out of the project around it ([*Which project a file belongs to*](skate-toml.md#which-project)). So in a repository whose root `skate.toml` has `source = 'tools'`, you can run `skate init tools/docs/links`. The command says so in a note that names the other project's folder. For a library, it also gives the line that uses the library there, under that project's `[dependencies]`, as a [path dependency](packages.md#path-dependencies): `'@acme.links' = { path = 'tools/docs/links' }`.
- **`--format json`** prints the shared document with a `project` object beside the diagnostics. The object has the `directory`, its `kind` (`web` or `library`, with a library's `name`), the `skate` version, the `files` it wrote, and the ones it `left`.
