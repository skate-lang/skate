# [project]

Where the project's code is, and how large it may be built. The same in every profile.

**On this page:** [`skate`](#skate) · [`source`](#source) · [`entrypoint`](#entrypoint) · [`buildSize`](#buildSize)

## skate {#skate}

The oldest Skate version that runs the project, `MAJOR.MINOR`. An older Skate refuses it, and says which version it needs. Before 1.0, each minor version may change the language, so a project runs only on the minor version it names. Required: `skate check --write` adds this Skate's version to a file without one.

It names no patch release, because a project can't depend on anything that a patch release adds. A file without it is refused (E0718). The fix, which `skate check --write` applies, adds the running version.

**Every command stops on it before reading any code** (`check`, `serve`, `test`, `build`, `package`). Without this check, an older Skate would fail somewhere in the middle, on code it can't read. A Skate older than the version named refuses the project, and says which version to install (E0717). There's no override and no download.

A newer Skate runs a project written for an older one within the same major version. This promise starts at 1.0. Before 1.0, the same error's fix moves the project to the running version. `skate check --write` applies it, and then reports any code that has to change. On a line of its own, it says that it moved the project, and tells you to read that version's entry in `CHANGELOG.md`. The error, and `--write`'s line, also say what changed in each version moved past that the move doesn't do for you: **Skate 0.2 made `[files]` strict**, so a 0.1 project that opens files must list them ([`[files]`](files.md); E0719 gives the lines for a database file written in the code).

There's one `skate` setting per project, never per profile, because the code is the same in every profile. A package names its Skate in the same way, and the lock records it. If this Skate wouldn't run a package as a project, it refuses the package when the program loads. Checking a project's minimum against its dependencies' is **(later)**: before 1.0, they can only name the same minor version anyway. From 1.0, using standard-library API newer than the project's minimum will be an error **(later)**.

- **Value:** Text: a version, `MAJOR.MINOR`.
- **Where:** `[project]`.

```toml
[project]
skate = '0.6'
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

The largest program that `skate build` writes, measured before the `.sk8r` is compressed. Embedded files make up most of a large one. At most `'4GB'`. `skate serve` and `skate run` unpack a `.sk8r` up to the size it was built with.

A program larger than this isn't built, and the error gives the size it needs and the line to write. The `.sk8r`'s header records the size, and isn't compressed, so a server knows how much to unpack before it starts. When you run a `.sk8r`, you already trust its code, so trusting the size it was built with adds no risk. [`skate check app.sk8r`](../check.md#built) reads the size in the same way.

**No setting goes past `'4GB'`** (E0703). A server holds the whole program in memory, unpacked, so keep files that large on the disk, and open them through [`[files] read`](files.md#read). If a `.sk8r`'s header claims more, every command refuses the file as damaged.

- **Value:** Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`.
- **Default:** `'256MB'`
- **Where:** `[project]`.

```toml
[project]
buildSize = '256MB'
```
