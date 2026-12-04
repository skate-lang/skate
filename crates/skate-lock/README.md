# skate-lock

`skate.lock`, the tree hash and the package cache: exactly which code a
project's dependencies are, and where that code is on this machine.

## What it's for

A project's `[dependencies]` in `skate.toml` say what it wants; the lock
says what it got. This crate reads and writes the lock, computes the
tree hash that pins a package's files, knows where the package cache is,
and turns a project's settings, lock and cache into the list of packages
ready to load (`installed`). It also reads *path dependencies*:
libraries read in place from a folder beside the project, which never go
through the cache.

**Nothing here fetches.** It is **not** responsible for:

- resolving versions, talking to git, checking capabilities or writing
  `skate.toml`: [`skate-package`](../skate-package/README.md) does that,
  and is the only crate that writes the lock;
- reading `[dependencies]` itself, or `Version` and its compatibility:
  [`skate-config`](../skate-config/README.md)'s `src/packages.rs`;
- loading a package's code: [`skate-semantics`](../skate-semantics/README.md)'s
  `Project` does, from what `installed` returns.

## Place in the system

- **In:** a project's folder and its parsed `skate_config::Config`; the
  lock's JSON; a package folder to hash.
- **Out:** `Lock`, `Vec<Installed>`, `Vec<PathLibrary>`, a `sha512:…`
  tree hash, the cache's paths.
- **Depends on:** `skate-config` (the settings, `Dependency`,
  `Revision`, `Version`, `CAPABILITIES`, `normalize_path`) and
  `skate-diagnostics` (path-dependency problems as diagnostics).
  `aws-lc-rs` for SHA-512, `serde_json` for the lock.
- **Called by:**
  - `skate-semantics` (`src/program.rs`): `Project::from_settings` calls
    `installed`, so every command that loads a project with
    dependencies (`skate check`, `build`, `run`, `serve`, `test`, the
    language server) reads the lock through here.
  - `skate-check` (`src/sources.rs`): `read_path_libraries`, to check a
    path library's files with the project.
  - `skate-package` (`src/lib.rs`, `src/resolve.rs`, `src/git.rs`): reads
    the old lock, writes the new one, finds the cache.
  - Tests in `skate-build`, `skate-serve`, `skate-check` and
    `skate-explain`, which write locks by hand.

## Important pieces

1. **`src/lib.rs`, the lock.** `FILE_NAME` (`skate.lock`) and `VERSION`
   (2: JSON; 1 was the same fields in TOML). `Lock` holds `packages:
   Vec<Locked>` (fetched from git) and `paths: Vec<LockedPath>` (read in
   place, recorded by folder alone). `Locked` carries the name, version,
   git URL, commit, tree hash, publish time, `skip_release_age`,
   capabilities, dependencies, `api` and `skate`.
   - `Lock::read(root)` / `Lock::parse(text)`: `Ok(None)` when there's
     no lock; a damaged one or another format version is an error naming
     the fix.
   - `Lock::render()` / `Lock::write(root)`: a fixed field order and one
     value per line, so the same lock is always the same bytes and a
     one-package change is a small diff (`render_package`,
     `render_path`).
2. **The tree hash.** `tree_hash(dir)`: every file under `dir` except
   dot-files, sorted by path bytes, each line `hex(sha512(contents))  path`,
   then the SHA-512 of those lines, as `sha512:<hex>`. A symbolic link
   is refused. The format and test vectors are specified in
   `docs/<minor>/tools/lock-file.md#tree-hash`.
3. **The cache.** `cache_dir()` is `$SKATE_HOME/packages`, or
   `~/.skate/packages`; `cached(name, commit)` is
   `<cache>/<scope.name>/<commit>`. (`skate-package` keeps its bare git
   mirrors beside it, in `<cache>/../git`.)
4. **`installed(root, config)`**: the packages ready to load. It checks
   that every dependency in `skate.toml`, and every dependency of a path
   library, matches the lock; that each locked package is in the cache
   and its tree hash matches; and that each package's `[project] skate`
   is one this Skate runs. Every failure names the command that fixes it
   (`skate package fetch`). Each result is an `Installed` with an
   `Origin`: `Locked` or `Path`.
5. **`src/paths.rs`, path dependencies.** `read_path_libraries` follows
   path dependencies transitively from a project's settings, checking
   each library's name and Skate version against what its dependent
   says, and returns `PathLibrary`s plus diagnostics placed on the
   dependent's line. `read_path_libraries_text` is the same for a
   command that reports one message.
6. `known_capabilities(names)`: whether each name is in
   `skate_config::CAPABILITIES`.

## Change recipes

**Add a field to a locked package.**

1. Add it to `Locked` in `src/lib.rs`; read it in `Lock::parse`
   (optional, so an older lock still reads) and write it in
   `render_package` in the order the lock file page lists.
2. Fill it in `skate-package`'s `sync` (`src/lib.rs`), where the
   `Locked` values are built.
3. Update `sample()` and the expected text in `src/tests.rs`
   (`a_lock_is_written_as_json`, `a_lock_round_trips`).
4. Describe it in `docs/<minor>/tools/lock-file.md#skate-lock`, and add a
   `CHANGELOG.md` line.

**Change the lock's format incompatibly.** Bump `VERSION`, keep `parse`
refusing other versions with a message, and say in the docs and the
changelog what reads the old one. `a_toml_lock_is_replaced_by_fetching_without_it`
in `skate-package/tests/cli.rs` is how the last change was covered.

**Change what `installed` checks.** Each check returns a `String` error
that ends in the command to run. Cover the failure in
`skate-check/tests/packages.rs` or `skate-build/tests/packages.rs`, which
build a lock and a cache by hand.

## Testing it

- Unit tests in `src/tests.rs`: the tree hash against its vectors
  (`the_tree_hash_matches_its_vectors`, the same vectors as the docs),
  writing, round-tripping, a small diff for a one-package change, a lock
  it can't read, and path dependencies.
  `cargo nextest run -p skate-lock`.
- End to end: `skate-package/tests/cli.rs` (real git repositories in
  temporary folders, a temporary `SKATE_HOME`), `skate-check/tests/packages.rs`
  and `tests/paths.rs`, `skate-build/tests/packages.rs`, and
  `skate-serve/tests/watch.rs` (a path library edited while served).
- No snapshots, fuzz targets or benches.

## Invariants and gotchas

- **Never fetch from here.** Every reader (the server included) must work
  offline from the lock and the cache; anything that needs the network
  belongs in `skate-package`.
- **`installed` hashes every package's files on every load.** That's how
  a cache edited after fetching is caught, and it's linear in the size of
  the dependencies, on every `skate check`, build, test, server start and
  reload.
- **The tree hash is a published format.** Its definition is in the docs
  with test vectors; changing `tree_hash` changes every lock in the
  world. Dot-files are skipped and links refused deliberately.
- **Byte order, `/` separators.** Paths are sorted by their bytes and
  joined with `/` on every platform, so the hash is the same everywhere.
- **The lock is JSON, written by a tool**, and `skate.toml` is TOML,
  written by people: keep it that way.
- **`SKATE_HOME`** moves the cache; the tests set it to a temporary
  folder, so never read `HOME` directly.
- A path library's own dependencies must be in its *dependent's* lock:
  a library read in place can change what it depends on at any edit.

## See also

- [`skate-package`](../skate-package/README.md),
  [`skate-config`](../skate-config/README.md),
  [`skate-semantics`](../skate-semantics/README.md),
  [`skate-check`](../skate-check/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/lock-file.md` (the format and the tree hash) and
  `docs/<minor>/tools/packages.md`.
