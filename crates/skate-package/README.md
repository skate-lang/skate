# skate-package

The `skate package` program. It adds, removes, fetches, and upgrades a
project's dependencies, and writes `skate.lock`.

## What it's for

Every command (`add`, `remove`, `fetch`, `upgrade`) ends with a call to
`sync`, which does these steps:

1. it resolves the versions (minimal version selection), and fetches
   from git what isn't in the cache;
2. the checker **infers each package's capabilities from its code**, and
   they must equal what the package declares in its own `[package]
   capabilities`;
3. the project must allow each direct dependency the capabilities of its
   whole subtree (`allow = [...]`). If one isn't allowed, `sync` asks in
   a terminal, or takes `--allow`;
4. a version new to the lock must be older than `minimumReleaseAge`,
   unless `--skip-release-age` names it;
5. only then does it write `skate.toml` and `skate.lock`.

`skate package` never runs anything that a package contains. Git hooks
are off, files are written without a checkout, and there are no install
scripts.

It is **not** responsible for:

- the lock's format, the tree hash, the cache's location, or loading
  packages for other commands: [`skate-lock`](../skate-lock/README.md);
- reading `[package]`, `[dependencies]`, and `[packages]`:
  [`skate-config`](../skate-config/README.md);
- inferring capabilities: `skate-semantics`' `capabilities` module
  (`skate_semantics::capabilities::capabilities`).

## Place in the system

- **In:** the current folder (it finds the nearest `skate.toml` at or
  above it with `find_project`), the subcommand, git repositories by
  URL.
- **Out:** a rewritten `skate.toml` (only the `[dependencies]` lines),
  a new `skate.lock`, packages in the cache, and a report on standard
  error.
- **Depends on:**
  - `skate-cli`: common flags and exit codes.
  - `skate-config`: the settings, `Version`, `Revision`, `CAPABILITIES`.
  - `skate-diagnostics`: rendering a package's errors.
  - `skate-lock`: the lock, the cache, path dependencies, `tree_hash`.
  - `skate-semantics`: analysing each package's files to infer its
    capabilities.
  - `jiff` for the release age; the system's `git` program, run as a
    subprocess.
- **Called by:** the `skate` dispatcher, as `skate package …`. No crate
  depends on it.

## Important pieces

1. **`src/main.rs`**: the `clap` command line (`Add`, `Remove`, `Fetch`,
   `Upgrade`), which calls the library's functions with an `Options`.
   Errors go to standard error as `error: …`, exit 1.
2. **`src/lib.rs`**:
   - `add`, `remove`, `fetch`, `upgrade`: each edits the `skate.toml`
     text with `manifest` and calls `sync`. `Adding::Git { git, at }` or
     `Adding::Path(path)` says what `add` adds.
   - `sync`: the five steps above, in order. Important capability
     changes since the old lock are reported in a separate block.
   - `infer`: builds a `skate_semantics::Program` from every package's
     and path dependency's source (test files left out), runs
     `skate_semantics::analyze`, refuses a package with errors, and
     calls `capabilities::capabilities`.
   - `confirm`: the terminal prompt for a missing grant, only when
     `interactive()` (standard input is a terminal).
3. **`src/resolve.rs`**: `resolve` reads path dependencies, then picks each
   git package's version by minimal version selection (`choose`): every
   requirement is an exact version that counts as a minimum, and each
   package gets the newest version that any requirement names. Two
   incompatible versions (another major, or below 1.0 another minor) are
   an error, and never two copies. If the lock already has a commit for
   a version, `resolve` keeps it, so `fetch` gets the same code.
4. **`src/git.rs`**: `Mirror` (a bare clone per URL under the cache's
   sibling `git/` folder), `Mirror::versions` (only `vMAJOR.MINOR.PATCH`
   tags), `commit_time`, and `export` (`read-tree` plus `checkout-index`
   into a `.partial` folder, then renamed into the cache). The `git`
   helper switches hooks off, never prompts for a password, and clears
   `GIT_DIR` and its relatives so that when a git hook runs Skate, the
   helper can't use the wrong repository.
5. **`src/manifest.rs`**: `entry`, `set`, and `remove` edit
   `[dependencies]` as text, so the rest of `skate.toml` (comments,
   order, layout) stays as the author wrote it.

## Change recipes

**Add a check to every command.** Add it to `sync` in `src/lib.rs` before
the writes at its end, returning an `Err` whose message says what to do.
Cover it in `tests/cli.rs` with a `World` and a published repository
(`World::publish`), and document it in `docs/<minor>/tools/packages.md`.

**Add a capability.** See [`skate-config`](../skate-config/README.md):
it's `CAPABILITIES` plus the inference in `skate-semantics`. Here, add a
case like `a_package_running_a_program_needs_commands` to
`tests/cli.rs`.

**Add a subcommand or flag.** Add it to `Command` in `src/main.rs`, a
public function in `src/lib.rs` that ends in `sync` if it changes
anything, a CLI test, the `docs/<minor>/tools/packages.md` section, and a
`CHANGELOG.md` line.

**Record something new in the lock.** See the recipe in
[`skate-lock`](../skate-lock/README.md); the `Locked` values are built
near the end of `sync`.

## Testing it

- `tests/cli.rs`: the real binary against real git repositories in
  temporary folders (`file://` URLs, never the network), with the cache in
  a temporary `SKATE_HOME`. It covers adding and locking, inferred and
  granted capabilities, release age, two majors refused, upgrade,
  replacing an old TOML lock, path dependencies, and an inherited
  `GIT_DIR` left alone. It needs `git` installed.
- Unit tests in `src/lib.rs` and `src/manifest.rs`.
- `cargo nextest run -p skate-package`.
- No snapshots, fuzz targets, or benches.

## Invariants and gotchas

- **Write last.** `sync` writes nothing until every check has passed, so
  a refused command leaves `skate.toml` and `skate.lock` as they were.
- **Never run a package's code**, and never let git run it. Keep hooks
  off (`core.hooksPath=/dev/null`). Keep using `read-tree` and
  `checkout-index`, and never a checkout with a working tree that git
  manages.
- **Clear git's environment.** The `git` helper removes `GIT_DIR`,
  `GIT_WORK_TREE`, `GIT_INDEX_FILE`, and the rest, because a pre-push
  hook in a git worktree runs the tests with `GIT_DIR` set
  (`skate_package_leaves_an_inherited_git_dir_alone`). The test helpers
  clear it for their own `git` calls too.
- **The publish time is the author's.** The person who makes a tag (or a
  commit) sets its date, so this age is less reliable than one from a
  registry. Every command says so, and so do the docs.
- `find_project` takes the nearest `skate.toml`, whatever its `source`
  holds. Unlike the other commands, `skate package` finds a project by
  folder, not by a file that belongs to it.
- `infer` analyses every file of every package and path dependency on each
  command, not only the ones that changed.

## See also

- [`skate-lock`](../skate-lock/README.md),
  [`skate-config`](../skate-config/README.md),
  [`skate-semantics`](../skate-semantics/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/packages.md` and `docs/<minor>/tools/lock-file.md`;
  `docs/<minor>/guides/share-code-between-apps.md`.
