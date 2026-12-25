# [dependencies]

`[dependencies]` lists the packages that the project imports. Each entry has the package's name, where its code comes from, and the permissions that you allow it ([*Packages*](../packages.md)). Write the name in quotes, because it contains `@`. Write the table once, at the top of the file, never per profile.

For a package from git, give its repository, and one exact version or commit. **For a library beside the project, give its folder instead, with `path`** ([*Path dependencies*](../packages.md#path-dependencies)):

```toml
[dependencies]
'@acme.billing' = { git = 'https://example.com/acme/billing.git', version = '1.4.0', allow = ['network'] }
'@local.shared' = { path = '../shared', allow = ['files'] }
```

`skate package add` writes these lines. Skate refuses a mistake in one (E0713), and says what to write. The standard library's `@skate` files come with Skate, so never list them. An entry with neither `git` nor `path` will come from the registry **(later)**.

**A folder that holds a `skate.toml` of its own is another project.** The project above it leaves it out, even inside its own `source` folder ([*Which project a file belongs to*](../skate-toml.md#which-project)).

**On this page:** [`git`](#git) · [`path`](#path) · [`version`](#version) · [`commit`](#commit) · [`allow`](#allow)

## git {#git}

The package's repository. Add `version` or `commit` to say which of its code to fetch. A package named `@local.<name>` is never published, so it can't come from git.

- **Value:** Text: an `https://`, `ssh://`, or `git@host:path` address: `'https://example.com/acme/billing.git'`.

## path {#path}

The folder of a library beside the project. Skate reads the folder in place, as it is now ([*Path dependencies*](../packages.md#path-dependencies)). The path is relative to the folder that holds `skate.toml`, with `/` between folders, and may use `..`. Skate refuses an absolute path, or one that starts with `~` (E0713), so the project works the same on every computer. An entry with `path` has no `git`, `version`, or `commit`.

- **Value:** Text: a folder: `'../shared'`.

## version {#version}

With `git`: the version to fetch. `'1.4.0'` comes from the tag `v1.4.0`. Write one exact version, with no ranges and no operators. Each version is a minimum: if several packages ask for the same one, Skate chooses the newest version that any of them asks for ([*Packages*](../packages.md)). An entry has `version` or `commit`, not both.

- **Value:** Text: three numbers, `MAJOR.MINOR.PATCH`: `'1.4.0'`.

## commit {#commit}

With `git`: the commit to fetch, in place of a version. Write the whole commit id, because a branch or a short id could come to mean another commit.

- **Value:** Text: 40 hexadecimal digits, or 64 from a SHA-256 repository, as `git log` shows them.

## allow {#allow}

The permissions that you allow the package. They also limit every package that it depends on: none of those may need a permission that isn't in this list. `skate package add` shows each permission that the package needs, with the call and line that need it, and asks you.

- **Value:** A list of text, each `'environment'`, `'network'`, `'files'`, `'commands'`, `'log'`, or `'crypto'`.
- **Default:** `[]`, for a package that needs none of them.
