# Packages: the lock file and the tree hash

This is the specification of `skate.lock` and of the hash it records for
each package. Both are formats other tools may read and write, and the hash
can't change without a second scheme, so they are fixed here. The commands
that write them, and the rules for what a package may do, are in
[Packages](packages.md).

## `skate.lock` {#skate-lock}

A JSON file beside `skate.toml`, written only by `skate package`, and
committed (by libraries too). It records exactly which code a project runs:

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

- `version` (top level) is the format's version: `2`. Version 1 was the
  same fields in TOML, written by Skate 0.2; this Skate reads only 2.
- One object in `packages` per package in the program, the project's
  direct dependencies and everything they pull in, sorted by name.
- `name` and `version` are the package's own `[package]` values, and
  `skate` its `[project] skate`: the oldest Skate it runs on. A package
  this Skate wouldn't run as a project is refused when the program
  loads.
- `git` and `commit` say where its files came from; a version tag `v1.4.0`
  is resolved to its commit when the lock is written.
- `hash` is the package's tree hash, below. `skate check`, `test`, `serve`
  and `build` verify every package against it and never fetch.
- `published` is when the version was published: for a git source, the
  time on the tag or commit, which its author controls.
- `"skipReleaseAge": true` appears when the version was added with
  `skate package add … --skip-release-age`, and applies to that version only.
- `capabilities` are what the package's code needs, as inferred.
- `dependencies` are the packages its own `skate.toml` lists.

The same lock is always written as the same bytes, so a change shows as
a small diff: the keys in the order above, each value on a line of its
own (a list's items too, and an empty list as `[]`), two spaces per
level of indent, and a line feed at the end. `skipReleaseAge` is left
out unless it's true.

### Path dependencies {#path-dependencies}

A library read in place through a path dependency
([Packages](packages.md#path-dependencies)) has an entry of two fields,
sorted by name among the others:

```json
{
  "name": "@local.shared",
  "path": "../shared"
}
```

- `path` is the library's folder relative to the folder holding the
  lock, with `/` between folders and `.` and `..` worked out: a library
  that `../shared` depends on as `../util` is `"../util"` here.
- There's no version, commit or hash, since the files change with every
  edit, and no capabilities: `skate check` works those out from the code
  each time. The packages the library lists from git have entries of
  their own, as any package's dependencies do.

## The tree hash {#tree-hash}

A package's files, hashed so that the same files give the same hash from
any source:

1. Take every regular file under the package's directory, skipping any
   directory or file whose name starts with `.` (so `.git` is never
   included). A symbolic link is refused.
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

One file, `index.sk8`, containing `export constant one = 1;` and a line
feed. Its line is the file's SHA-512, two spaces, `index.sk8`, and a line
feed; the tree hash is the SHA-512 of that line. The value is pinned in the
`skate-lock` crate's tests, beside a second vector of two files in
different directories whose sort order differs from their creation order.
