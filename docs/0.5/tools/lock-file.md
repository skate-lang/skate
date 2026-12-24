# Packages: the lock file and the tree hash

This is the specification of `skate.lock`, and of the hash it records for
each package. Other tools may read and write both formats, and the hash
can't change without a second scheme, so this page fixes them. The
commands that write them, and the rules for what a package may do, are in
[Packages](packages.md).

## `skate.lock` {#skate-lock}

`skate.lock` is a JSON file beside `skate.toml`. Only `skate package`
writes it. Commit it, in a library too. It records exactly which code a
project runs:

```json
{
  "version": 2,
  "packages": [
    {
      "name": "@acme.billing",
      "version": "1.4.0",
      "skate": "0.5",
      "git": "https://example.com/acme/billing.git",
      "commit": "0123456789abcdef0123456789abcdef01234567",
      "hash": "sha512:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08…",
      "published": "2026-10-30T12:00:00Z",
      "capabilities": [
        "network"
      ],
      "dependencies": [
        "@acme.tax"
      ]
    }
  ]
}
```

- `version` (top level) is the format's version: `2`. Version 1, which
  Skate 0.2 wrote, had the same fields in TOML. This Skate reads only 2.
- `packages` has one object for each package in the program: the project's
  direct dependencies, and everything they depend on in turn. The objects
  are sorted by name.
- `name` and `version` are the package's own `[package]` values. `skate`
  is its `[project] skate`: the oldest Skate it runs on. If this Skate
  wouldn't run the package as a project, it refuses the package when the
  program loads.
- `git` and `commit` say where the package's files came from. When
  `skate package` writes the lock, it resolves a version tag `v1.4.0` to
  its commit.
- `hash` is the package's tree hash, below. `skate check`, `test`, `serve`
  and `build` verify every package against it and never fetch.
- `published` is when the version was published. For a git source, this is
  the time on the tag or commit, which its author controls.
- `"skipReleaseAge": true` appears when you added the version with
  `skate package add … --skip-release-age`. It applies to that version only.
- `capabilities` are what the package's code needs, as Skate infers them.
- `dependencies` are the packages its own `skate.toml` lists.

The same lock is always written as the same bytes, so a change shows as
a small diff. The keys are in the order above, and each value is on a line
of its own (a list's items too, and an empty list as `[]`). Each level of
indent is two spaces, and the file ends with a line feed. `skipReleaseAge`
is left out unless it's true.

### Path dependencies {#path-dependencies}

When a library is read in place through a path dependency
([Packages](packages.md#path-dependencies)), its entry has only two fields.
The entry is sorted by name among the others:

```json
{
  "name": "@local.shared",
  "path": "../shared"
}
```

- `path` is the library's folder, relative to the folder that holds the
  lock. It has `/` between folders, and `.` and `..` are worked out. For
  example, if `../shared` depends on a library as `../util`, the path here
  is `"../util"`.
- There's no version, commit, or hash, because the files change with every
  edit. There are no capabilities, because `skate check` works them out
  from the code each time. The packages that the library lists from git
  have entries of their own, as any package's dependencies do.

## The tree hash {#tree-hash}

The tree hash covers a package's files, and the same files give the same
hash from any source. To compute it:

1. Take every regular file under the package's directory. Skip any
   directory or file whose name starts with `.`, so `.git` is never
   included. Refuse a symbolic link.
2. Write each file's path relative to the package's directory with `/`
   between parts, as UTF-8. Sort the paths by their bytes.
3. For each file in that order, make one line: the lowercase hexadecimal
   SHA-512 of the file's contents, two spaces, the path, and a line feed.
4. The tree hash is `sha512:` followed by the lowercase hexadecimal SHA-512
   of all the lines joined.

### Test vectors {#test-vectors}

An empty directory: no lines, so the SHA-512 of nothing:

```
sha512:cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e
```

One file, `index.sk8`, that contains `export constant one = 1;` and a line
feed. Its line is the file's SHA-512, two spaces, `index.sk8`, and a line
feed. The tree hash is the SHA-512 of that line. The tests of the
`skate-lock` crate pin the value. They also pin a second vector: two files
in different directories, whose sort order differs from their creation
order.
