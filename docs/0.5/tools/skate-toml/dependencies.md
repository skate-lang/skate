# [dependencies]

`[dependencies]` lists the packages the project imports, each by its name in quotes (the `@` needs them), with where its code comes from and the permissions it's allowed ([*Packages*](../packages.md)). It's written once, at the top of the file, never per profile. A package fetched from git gives its repository and one exact version or commit; **a library beside the project gives its folder instead, with `path`** ([*Path dependencies*](../packages.md#path-dependencies)):

```toml
[dependencies]
'@acme.billing' = { git = 'https://example.com/acme/billing.git', version = '1.4.0', allow = ['network'] }
'@local.shared' = { path = '../shared', allow = ['files'] }
```

`skate package add` writes these lines, and a mistake in one is refused (E0713), saying what to write. The standard library's `@skate` files come with Skate and are never listed. An entry with neither `git` nor `path` will come from the registry **(later)**. **A folder holding a `skate.toml` of its own is another project**, left out of the one above it even inside its `source` folder ([*Which project a file belongs to*](../skate-toml.md#which-project)).

**On this page:** [`git`](#git) · [`path`](#path) · [`version`](#version) · [`commit`](#commit) · [`allow`](#allow)

## git {#git}

The package's repository, with `version` or `commit` to say which of its code to fetch. A package named `@local.<name>` is never published, so it can't come from git.

- **Value:** Text: an `https://`, `ssh://` or `git@host:path` address: `'https://example.com/acme/billing.git'`.

## path {#path}

The folder of a library beside the project, read in place as it is now ([*Path dependencies*](../packages.md#path-dependencies)). It's relative to the folder holding `skate.toml`, with `/` between folders; `..` is allowed, and an absolute path or one starting with `~` is refused (E0713), so the project means the same wherever it's checked out. An entry with `path` has no `git`, `version` or `commit`.

- **Value:** Text: a folder: `'../shared'`.

## version {#version}

With `git`: the one exact version to fetch, from the tag `v1.4.0`. No ranges and no operators: every version is a minimum, and the newest any package asks for is chosen ([*Packages*](../packages.md)). An entry has `version` or `commit`, not both.

- **Value:** Text: three numbers, `MAJOR.MINOR.PATCH`: `'1.4.0'`.

## commit {#commit}

With `git`: the one commit to fetch, in place of a version. It's the whole commit id, since a branch or a short id could move.

- **Value:** Text: 40 hexadecimal digits, or 64 from a SHA-256 repository, as `git log` shows them.

## allow {#allow}

The permissions that you allow the package and everything it pulls in: a package reached through it must need no more than it was allowed. `skate package add` shows what the package needs, with the call and line that need each one, and asks.

- **Value:** A list of text, each `'environment'`, `'network'`, `'files'`, `'commands'`, `'log'` or `'crypto'`.
- **Default:** `[]`, for a package that needs none of them.
