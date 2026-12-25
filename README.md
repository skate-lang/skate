# Skate

Skate is a strictly typed language, designed for general-purpose
programming and built first for the web. Today Skate programs run on a
bytecode VM: as web apps under the Skate server, as scripts, and as
tests. Native compilation comes later.

Skate is at an early stage. These parts work today:

- `skate init` starts a web app or a library.
- `skate serve` runs web apps, from source or from a file that
  `skate build` compiled. An app can use SQLite, HTML and SQL templates,
  and JSON.
- `skate run` runs scripts.
- `skate test` runs their tests.
- `skate check` (which also lints, fixes, and formats), `skate explain`,
  a language server, and extensions for Zed and VS Code help you write
  Skate.

[`examples/guestbook`](examples/guestbook) is a larger app to learn from.

```sh
skate init guestbook
cd guestbook
skate serve --profile development    # http://127.0.0.1:8080
```

The documentation starts at [`docs/0.6/index.md`](docs/0.6/index.md):

- The chapters of [`docs/0.6/language/`](docs/0.6/language/syntax.md)
  describe the language as it's currently designed.
- [`docs/0.6/about/planned-features.md`](docs/0.6/about/planned-features.md)
  lists what's planned or being considered.
- If you know JavaScript or TypeScript,
  [`docs/0.6/learn/skate-for-javascript.md`](docs/0.6/learn/skate-for-javascript.md)
  lists where Skate is close but spelt differently.

`make site` serves the documentation site at http://127.0.0.1:8901.
`make homepage` serves Skate's homepage at http://127.0.0.1:8900. The
homepage's source is in `homepage/`, and it's pinned to the release that
`homepage/release.toml` names.

## Layout

The code is a Cargo workspace. Library crates hold the implementation,
and each command is a small, separate program that uses them.

| Crate | Responsibility |
|---|---|
| `skate-diagnostics` | Diagnostic type shared by every stage and tool |
| `skate-config` | `skate.toml`: settings, defaults, and checks (and the annotated example `skate explain config` prints) |
| `skate-syntax` | Lexer, parser, and lossless syntax tree |
| `skate-semantics` | Name resolution and type checking |
| `skate-format` | The formatter, used by `skate check` and the language server |
| `skate-bytecode` | Instructions, compiled programs, the disassembler, and the verifier |
| `skate-compile` | Compiles checked syntax trees to bytecode |
| `skate-html` | HTML templates: the strict parser and the escaping tables |
| `skate-vm` | Bytecode interpreter |
| `skate-route` | Route patterns: parsing, matching, and filling |
| `skate-mf2` | Message files, in Unicode MessageFormat 2 |
| `skate-duration` | The text forms of a duration |
| `skate-compression` | gzip and zstd, for the standard library |
| `skate-resp` | RESP3, the protocol of Redis |
| `skate-std` | The standard library's native functions |
| `skate-program` | Loads a project and runs its functions |
| `skate-runtime` | Web runtime: HTTP serving and the worker pool |
| `skate-hub` | The connections that the server holds open |
| `skate-log` | The log, shared by the app and the runtime |
| `skate-daemon`, `skate-fork` | Running a process in the background |
| `skate-lock` | `skate.lock` and the package cache |
| `skate-cli` | The flags, output, and exit codes that every program shares |
| `skate` | The `skate` command, which dispatches to the programs below |
| `skate-lint` | The lints: the lint stage of `skate check` |
| `skate-fix` | Applies safe fixes: the fix stage of `skate check --write` |
| `skate-build`, `skate-check`, `skate-doc`, `skate-explain`, `skate-init`, `skate-keys`, `skate-lsp`, `skate-package`, `skate-run`, `skate-serve`, `skate-test` | One program per command |
| `skate-conformance` | Runs each case in `corpus/features` through every stage |

The standard library is in `packages/skate/`, with one file per `@skate`
package (`packages/skate/http.sk8` is `@skate.http`). The toolchain embeds
these files.

`skate <command>` runs the program named `skate-<command>`, so you can add
a new command as a separate program.

## Building

```sh
cargo build
cargo test
```

## Installing

Each release on GitHub has packages for x86_64 and arm64: a `.deb` for
Debian 13 and Ubuntu 26.04, and an `.rpm` for RHEL 10 and its rebuilds,
such as AlmaLinux 10 and Rocky Linux 10. The release's notes give the
commands that install them.

You can also build from source. `make` builds in release mode, and
`make install` installs `skate` and every `skate-*` program side by side
into `/usr/local/bin`:

```sh
make && sudo make install
```

To choose another location, set `PREFIX`:

```sh
make install PREFIX=~/.local     # installs into ~/.local/bin
make uninstall PREFIX=~/.local   # removes them again
```

## Editors

Skate has extensions for Zed and VS Code.
[`docs/0.6/tools/editors.md`](docs/0.6/tools/editors.md) explains how to
install them and keep them up to date. `editors/` holds the tree-sitter
grammar, the extensions' sources, and a Prism grammar for web pages that
show Skate code ([`editors/prism`](editors/prism)).

## Checks before committing

Run `make hooks` once to enable the git hooks in `.githooks/`:
`cargo fmt --check` and `cargo clippy` run before every commit, and the
whole test suite before every push. The suite needs cargo-nextest
(`cargo install --locked cargo-nextest`), and `make test` runs it at any
time. On GitHub, a workflow runs the suite on Linux after each push to
`main`.

## Releasing

`main` always carries the next, unreleased version. The workspace's
`version` in `Cargo.toml` is `X.Y.0`, and the first entry in
`CHANGELOG.md` is `## X.Y (unreleased)`. When you commit a change that a
project may need to act on, add it to that entry. For a release, follow
these steps in order.

### Before

1. **The changelog says everything.** Read `## X.Y (unreleased)` as a
   person who upgrades. Check that it has every change they may have to
   act on, and says what to do.
2. **The homepage is ready for X.Y.** Check that:
   - its words and snippets describe X.Y;
   - `homepage/release.toml` names `X.Y.0` with `tagged = false`;
   - the `Expires` date in `homepage/assets/security.txt` is at least six
     months away (if it isn't, set it a year ahead: a test fails a month
     before the date passes);
   - `make homepage-test` passes.
3. **The install page clones the release.** In
   `docs/X.Y/learn/install.md`, *Get the source* clones `main`, which
   carries X.Y until the release. Change it to clone the tag,
   `git clone --branch vX.Y.0 https://github.com/skate-lang/skate.git`.
   Change its sentence to say that this is the release the page
   describes, as `docs/0.4/` does. After `make release`, change the next
   version's copy of the page back to `main`.
4. **The news post is written.** Write a post for the release in
   `homepage/news/` (`posts.toml` and `<id>.md`). It says what's new and
   what to change, and links to the changelog.
5. **A dry run is clean.** `make release DRY_RUN=1` does everything in a
   temporary worktree and reports the result. If you run it from a
   branch, it reports that you aren't on `main` and level with
   `origin/main`. It should refuse nothing else, and its tests must
   pass. It builds everything again, which takes about 25 GB in
   `TMPDIR`. On Linux, `/tmp` may be in memory and too small, so write
   `TMPDIR=/var/tmp make release DRY_RUN=1`. Don't use a folder inside a
   Skate project: some tests need a file that is in no project.

### Release

6. **Run `make release`**, from a clean `main` level with `origin/main`.
   It commits "Release Skate X.Y.0" and tags the commit `vX.Y.0`. Then it
   commits "Start Skate X.(Y+1)" on top. The opening comment of
   [`tools/release.sh`](tools/release.sh) says what each step changes.
   `make release` pushes nothing.

### Check

7. **Run `make homepage-test`.** The homepage is now pinned to the new
   tag, so this builds `vX.Y.0`'s programs and checks the homepage with
   them. The build (`tools/toolchain.sh`) takes about a minute and a half
   the first time.
8. **Look at both sites.** `make site` shows `/latest/` as X.Y and
   `/next/` as X.(Y+1). `make homepage` shows the new version on
   Install, and the news post first.

### Publish

9. **Push** with `git push origin main vX.Y.0`, the command that the
   release printed.
10. **Publish the editor packages** that carry the version, built from
    the tag: `editors/prism` (`prism-skate` on npm), `editors/vscode`
    (the marketplace), and `editors/zed`. None has been published yet.
    When you publish them for the first time, write the commands here.
11. **Deploy the sites**, built from the tag.
    `skate build docs/skate.toml` writes `docs/docs.sk8r`, and
    `skate build homepage/skate.toml` with the tag's programs writes the
    homepage's. Where they're deployed is kept outside this repository.
    The homepage is served at `www.skate-lang.dev` (the bare domain
    redirects there), the docs at `docs.skate-lang.dev`, and Park at
    `packages.skate-lang.dev`. Each site's `[profiles.production]`
    settings name its domains, its address, and its proxy. Visitors reach
    the site through that proxy, which is on the same machine. The server
    runs the tag's programs from the release's Debian package.
12. **Publish the packages and the GitHub release.** Push `main` to
    GitHub (`git push github`) and wait for its tests, then push the tag
    (`git push github vX.Y.0`). Then run
    `gh workflow run package.yml --ref vX.Y.0`. It builds the `.deb` and
    the `.rpm` for x86_64 and arm64, and installs each on every system
    it's for. When all of them have installed, it creates the tag's
    GitHub release, with the packages, their `SHA256SUMS`, the commands
    to install them, and the version's changelog section. It refuses a
    tag that already has a release: to fix a release, make a new version.

### After

13. **Announce the release** where people follow the project, with a link
    to the news post.
14. **Close the issues that the release finished** in the issue tracker.

### A patch release

A patch release, `X.Y.Z`, fixes bugs in a released version and changes
nothing a project has to act on. `make release` can't make one yet, so
do these steps by hand:

1. **The branch.** Released fixes go on the branch `X.Y`. The first
   time, make it from `vX.Y.0` (`git switch -c X.Y vX.Y.0`). Cherry-pick
   each fix from `main` onto it (`git cherry-pick -x`).
2. **The version.** Set the workspace `version` in `Cargo.toml` to
   `X.Y.Z`, and run `cargo update --workspace --offline` for
   `Cargo.lock`. Set `homepage/release.toml`'s `version` to `X.Y.Z`
   with `tagged = false`, because the tag doesn't exist yet. Change the
   homepage's tests that name the version.
3. **The changelog.** Add `## X.Y.Z (YYYY-MM-DD)` above `## X.Y`, with
   a line for each fix.
4. **Built files, from 0.5 on.** A `.sk8r` runs on every patch of its
   minor version. Build the docs site and `examples/guestbook` with each
   earlier release of `X.Y` (`tools/toolchain.sh vX.Y.0` prints the
   folder of its programs), and run `skate check` on each file with this
   version. Then do the reverse: a server may go back. A patch refuses
   code that an earlier one accepted only to close a security hole, and
   its changelog entry says so.
5. **Commit and tag.** Commit "Release Skate X.Y.Z" on the branch, and
   tag it `vX.Y.Z`. Run `make test` on it.
6. **`main`.** Move the fixes' lines from `## X.(Y+1) (unreleased)` to
   the same `## X.Y.Z` entry, above `## X.Y`. Set
   `homepage/release.toml`'s `version` to `X.Y.Z`, with no `tagged`
   line, and the homepage's tests to match.
7. **Publish**, as in steps 9, 11, and 12 above, with `vX.Y.Z`. Push the
   branch, the tag, and `main` to `origin`. Push `main` and then the tag
   to GitHub, and start the package run on the tag. GitHub runs the tag's
   own `package.yml`, so a patch release gets a change to that file only
   if you cherry-pick the change onto the branch too. The branch's docs
   folder stays as it was released.

### What `make release` refuses

`make release` refuses:

- a changelog entry that says nothing;
- a tag that already exists;
- a tree that isn't clean or up to date;
- after it moves `main`, any tracked file outside the released docs that
  still names `X.Y` as the running version.

A dry run reports each refusal and continues.

Few files name the running version. Tests ask
`skate_config::read_current_minor()`. A corpus case has a `skate.toml`
only when it's about the file's settings, or when a command runs on it.
Code names a doc page by its id. So the move to the next version changes
the new docs folder and the real projects' `skate.toml` files, and little
else.

## License

Skate (the language, its toolchain, the standard library, and the
documentation) is licensed under either of the [MIT license](LICENSE-MIT)
or the [Apache License, Version 2.0](LICENSE-APACHE), at your option.
The editor packages in `editors/` are MIT-licensed.

Unless you say otherwise, any contribution you submit for inclusion in
Skate is licensed as above, with no further terms or conditions.
