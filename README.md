# Skate

Skate is a strictly typed language, designed for general-purpose
programming and built first for the web. Today Skate programs run on a
bytecode VM: as web apps under the Skate server, as scripts, and as
tests. Native compilation comes later.

It is at an early stage: `skate init` starts a web app or a library,
`skate serve` runs web apps, from source or from a file `skate build`
compiled, with SQLite, HTML and SQL templates and JSON, `skate run`
runs scripts, and `skate test` runs their tests. `skate check` (which
also lints, fixes and formats), `skate explain`, a language server, and
extensions for Zed and VS Code help write it. [`examples/guestbook`](examples/guestbook)
is a larger app to learn from.

```sh
skate init guestbook
cd guestbook
skate serve --profile development    # http://127.0.0.1:8080
```

[`docs/0.5/index.md`](docs/0.5/index.md) is where the documentation
starts. The chapters of [`docs/0.5/language/`](docs/0.5/language/syntax.md) describe the language as it's
currently designed, and [`docs/0.5/about/planned-features.md`](docs/0.5/about/planned-features.md)
lists what's planned or being considered. `make site` serves them as the
documentation site, at http://127.0.0.1:8901, and `make homepage` serves
Skate's homepage (`homepage/`, pinned to the release
`homepage/release.toml` names) at
http://127.0.0.1:8900.
Coming from JavaScript or TypeScript,
[`docs/0.5/learn/skate-for-javascript.md`](docs/0.5/learn/skate-for-javascript.md) lists
where Skate is close but spelt differently.

## Layout

The code is a Cargo workspace. Library crates hold the implementation;
each command is a small separate program over them.

| Crate | Responsibility |
|---|---|
| `skate-diagnostics` | Diagnostic type shared by every stage and tool |
| `skate-config` | `skate.toml`: settings, defaults and checks (and the annotated example `skate explain config` prints) |
| `skate-syntax` | Lexer, parser and lossless syntax tree |
| `skate-semantics` | Name resolution and type checking |
| `skate-format` | The formatter, used by `skate check` and the language server |
| `skate-bytecode` | Instructions, compiled programs, the disassembler and the verifier |
| `skate-compile` | Compiles checked syntax trees to bytecode |
| `skate-html` | HTML templates: the strict parser and the escaping tables |
| `skate-vm` | Bytecode interpreter |
| `skate-std` | The standard library's native functions |
| `skate-program` | Loads a project and runs its functions |
| `skate-runtime` | Web runtime: HTTP serving and the worker pool |
| `skate-cli` | Flags, output and exit codes every program shares |
| `skate` | The `skate` command, which dispatches to the programs below |
| `skate-lint` | The lints: the lint stage of `skate check` |
| `skate-fix` | Applies mechanical fixes: the fix stage of `skate check --write` |
| `skate-build`, `skate-check`, `skate-explain`, `skate-init`, `skate-lsp`, `skate-test`, `skate-serve` | One program per command |

The standard library is in `packages/skate/`, one file per `@skate` package
(`packages/skate/http.sk8` is `@skate.http`), embedded in the toolchain.

`skate <command>` runs the program named `skate-<command>`, so new commands
can be added as separate programs.

## Building

```sh
cargo build
cargo test
```

## Installing

Each release on GitHub has packages for x86_64 and arm64: a `.deb` for
Debian 13 and Ubuntu 26.04, and an `.rpm` for RHEL 10 and its rebuilds,
such as AlmaLinux 10 and Rocky Linux 10. The release's notes give the
commands to install them.

To build from source instead, `make` builds in release mode, and `make install` installs `skate` and
every `skate-*` program side by side into `/usr/local/bin`:

```sh
make && sudo make install
```

Choose another location with `PREFIX`:

```sh
make install PREFIX=~/.local     # installs into ~/.local/bin
make uninstall PREFIX=~/.local   # removes them again
```

## Editors

Extensions for Zed and VS Code: [`docs/0.5/tools/editors.md`](docs/0.5/tools/editors.md)
explains how to install them and keep them up to date. `editors/` holds
the tree-sitter grammar and the extensions' sources, and a Prism grammar
for web pages that show Skate code ([`editors/prism`](editors/prism)).

## Checks before committing

There's no CI yet. Run `make hooks` once to enable the git hooks in
`.githooks/`: `cargo fmt --check` and `cargo clippy` run before every
commit, and `cargo test` before every push.

## Releasing

`main` always carries the next, unreleased version: the workspace's
`version` in `Cargo.toml` is `X.Y.0`, and `CHANGELOG.md` opens with
`## X.Y (unreleased)`, where each change that a project may need to act
on is written down as it lands. A release follows these steps in order.

### Before

1. **The changelog says everything.** Read `## X.Y (unreleased)` as
   someone upgrading: every change they may have to act on is there,
   with what to do.
2. **The homepage is ready for X.Y.** Its words and snippets describe
   X.Y; `homepage/release.toml` names `X.Y.0` with `tagged = false`;
   `homepage/assets/security.txt`'s `Expires` is a year ahead if it's
   less than six months away (a test fails a month before it passes);
   `make homepage-test` passes.
3. **The install page clones the release.** In
   `docs/X.Y/learn/install.md`, *Get the source* clones `main`, which
   carries X.Y until the release. Change it to clone the tag,
   `git clone --branch vX.Y.0 https://github.com/skate-lang/skate.git`,
   and its sentence to say it's the release the page describes, as
   `docs/0.4/` does. After `make release`, the next version's copy of the
   page goes back to `main`.
4. **The news post is written.** A post for the release in
   `homepage/news/` (`posts.toml` and `<id>.md`): what's new, what to
   change, a link to the changelog.
5. **A dry run is clean.** `make release DRY_RUN=1` does everything in a
   temporary worktree and reports. From a branch it refuses that it
   isn't on `main` and level with `origin/main`; nothing else should be
   refused, and its tests must pass.

### Release

6. **`make release`**, from a clean `main` level with `origin/main`. It
   commits "Release Skate X.Y.0" and tags it `vX.Y.0`, then commits
   "Start Skate X.(Y+1)" on top (what each step changes is in
   [`tools/release.sh`](tools/release.sh)'s opening comment). It pushes
   nothing.

### Check

7. **`make homepage-test`.** The homepage is now pinned to the new tag,
   so this builds `vX.Y.0`'s programs (`tools/toolchain.sh`, about a
   minute and a half the first time) and checks the homepage with them.
8. **Look at both sites.** `make site` shows `/latest/` as X.Y and
   `/next/` as X.(Y+1); `make homepage` shows the new version on
   Install and the news post first.

### Publish

9. **Push:** `git push origin main vX.Y.0`, the command the release
   printed.
10. **The editor packages** that carry the version, built from the tag:
   `editors/prism` (`prism-skate` on npm), `editors/vscode` (the
   marketplace) and `editors/zed`. None has been published yet: the
   first release that publishes them writes the commands here.
11. **The sites**, built from the tag: `skate build docs/skate.toml`
    writes `docs/docs.sk8r`, and `skate build homepage/skate.toml` with
    the tag's programs writes the homepage's. Where they're deployed is
    kept outside this repository. The homepage is served at
    `www.skate-lang.dev` (the bare domain redirects there), the docs at
    `docs.skate-lang.dev`, and Park at `packages.skate-lang.dev`; each
    site's `[profiles.production]` settings name its domains, its
    address, and the proxy on the same machine that visitors reach it
    through. The server runs the tag's programs from the release's
    Debian package.
12. **The packages and the GitHub release.** Push `main` to GitHub
    (`git push github`) and wait for its tests, then push the tag
    (`git push github vX.Y.0`). Then
    `gh workflow run package.yml --ref vX.Y.0` builds the `.deb` and the
    `.rpm` for x86_64 and arm64 and installs each on every system it's
    for. Once all of them have installed, it creates the tag's GitHub
    release, with the packages, their `SHA256SUMS`, the commands to
    install them, and the version's changelog section. It refuses a tag
    that already has a release: to fix a release, make a new version.

### After

13. **Announce it** where the project is followed, linking the news
    post.
14. **Close what the release finished** in the issue tracker.

### A patch release

A patch release, `X.Y.Z`, fixes bugs in a released version and changes
nothing a project has to act on. `make release` doesn't make one yet,
so these steps are by hand:

1. **The branch.** Released fixes go on the branch `X.Y`, made from
   `vX.Y.0` the first time (`git switch -c X.Y vX.Y.0`). Cherry-pick
   each fix from `main` onto it (`git cherry-pick -x`).
2. **The version.** Set the workspace `version` in `Cargo.toml` to
   `X.Y.Z`, and run `cargo update --workspace --offline` for
   `Cargo.lock`. Set `homepage/release.toml`'s `version` to `X.Y.Z`
   with `tagged = false`, as the tag doesn't exist yet, and the
   homepage's tests that name the version.
3. **The changelog.** Add `## X.Y.Z (YYYY-MM-DD)` above `## X.Y`, with
   a line for each fix.
4. **Commit and tag.** Commit "Release Skate X.Y.Z" on the branch, and
   tag it `vX.Y.Z`. Run `make test` on it.
5. **`main`.** Move the fixes' lines from `## X.(Y+1) (unreleased)` to
   the same `## X.Y.Z` entry, above `## X.Y`. Set
   `homepage/release.toml`'s `version` to `X.Y.Z`, with no `tagged`
   line, and the homepage's tests to match.
6. **Publish**, as steps 9, 11, and 12 above, with `vX.Y.Z`: push the
   branch, the tag, and `main` to `origin`, push `main` and then the
   tag to GitHub, and start the package run on the tag. GitHub runs
   the tag's own `package.yml`, so a change to it reaches a patch
   release only if it's cherry-picked onto the branch too. The
   branch's docs folder stays as it was released.

### What `make release` refuses

It refuses a changelog entry that says nothing, a tag that already
exists, a tree that isn't clean or up to date, and, after moving
`main`, any tracked file outside the released docs that still names
`X.Y` as the running version. A dry run reports each refusal and
carries on.

Little names the running version: tests ask
`skate_config::read_current_minor()`, a corpus case has a `skate.toml`
only when it's about the file's settings (or a command runs on it), and
code names a doc page by its id. So the move to the next version
touches the new docs folder and the real projects' `skate.toml` files,
and little else.

## License

Skate (the language, its toolchain, the standard library and the
documentation) is licensed under either of the [MIT license](LICENSE-MIT)
or the [Apache License, Version 2.0](LICENSE-APACHE), at your option.
The editor packages in `editors/` are MIT-licensed.

Unless you say otherwise, any contribution you submit for inclusion in
Skate is licensed as above, with no further terms or conditions.
