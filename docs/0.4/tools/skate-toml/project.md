# [project]

Where the project's code is, and how large it may be built. The same in every profile.

**On this page:** [`skate`](#skate) · [`source`](#source) · [`entrypoint`](#entrypoint) · [`buildSize`](#buildSize)

## skate {#skate}

The oldest Skate version that runs the project, `MAJOR.MINOR`. An older Skate refuses it, saying which version it needs. Before 1.0, each minor version may change the language, so a project runs only on the minor version it names. Required: `skate check --write` adds this Skate's version to a file without one.

It names no patch release, which adds nothing a project can depend on. A file without it is refused (E0718), and the fix, which `skate check --write` applies, adds the running version. **Every command stops on it before reading any code** (`check`, `serve`, `test`, `build`, `package`), since an older Skate would otherwise fail somewhere in the middle on code it can't read: a Skate older than the version named refuses the project, saying which version to install (E0717), with no override and no download.

A newer Skate runs a project written for an older one within the same major version, a promise that starts at 1.0. Before 1.0 the same error's fix moves the project to the running version (`skate check --write`, which says on a line of its own that it moved the project and to read that version's entry in `CHANGELOG.md`, then reports any code that has to change). The error, and `--write`'s line, also say what each version moved past changed that the move doesn't do by hand: **Skate 0.2 made `[files]` strict**, so a 0.1 project that opens files lists them ([`[files]`](files.md); E0719 gives the lines for a database file written in the code).

There's one per project, never per profile: the code is the same in every one. A package names its Skate the same way, and the lock records it; a package this Skate wouldn't run as a project is refused when the program loads. Checking a project's minimum against its dependencies' is **(later)**: before 1.0 they can only name the same minor version anyway. From 1.0, using standard-library API newer than the project's minimum will be an error **(later)**.

- **Value:** Text: a version, `MAJOR.MINOR`.
- **Where:** `[project]`.

```toml
[project]
skate = '0.4'
```

## source {#source}

The folder of the project's `.sk8` files, relative to this file. Imports are resolved from it.

- **Value:** Text: a path, with `/` between folders.
- **Default:** `'src'`
- **Where:** `[project]`.

```toml
[project]
source = 'src'
```

## entrypoint {#entrypoint}

The file `skate serve` starts from, relative to `source`. It exports `app`, the `Application` the server serves.

- **Value:** Text: a path, with `/` between folders.
- **Default:** `'index.sk8'`
- **Where:** `[project]`.

```toml
[project]
entrypoint = 'index.sk8'
```

## buildSize {#buildSize}

The largest program `skate build` writes, measured before the `.sk8r` is compressed; embedded files make up most of a large one. At most `'4GB'`. `skate serve` and `skate run` unpack a `.sk8r` up to the size it was built with.

A program larger than this isn't built, and the refusal gives the size it needs and the line to write. The size is recorded in the `.sk8r`'s header, which isn't compressed, so a server knows how much to unpack before it starts; running a `.sk8r` already trusts its code, so trusting the size it was built with adds no risk. **`skate check app.sk8r` unpacks only up to `'256MB'`** whatever the file says, since it's for looking at a file before you trust it: `--build-size` raises that for one run ([`skate check`](../check.md#built)).

**No setting goes past `'4GB'`** (E0703): a server holds the whole program in memory, unpacked, so files that large belong on the disk, opened through [`[files] read`](files.md#read). A `.sk8r` whose header claims more is refused by every command, as damaged.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256MB'`
- **Where:** `[project]`.

```toml
[project]
buildSize = '256MB'
```
