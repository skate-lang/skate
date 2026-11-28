# [packages]

`[packages]` says how `skate package` accepts the packages listed in [`[dependencies]`](dependencies.md). It's written once, at the top of the file, never per profile.

```toml
[packages]
minimumReleaseAge = '7d'
```

**On this page:** [`minimumReleaseAge`](#minimumReleaseAge)

## minimumReleaseAge {#minimumReleaseAge}

A version younger than this is refused by `skate package add` and `skate package upgrade`, against releases hijacked and pulled within days, and `'0s'` accepts any age. A git tag's date is set by its author, so every command says the age can't be trusted the way a registry's will. `skate package add … --skip-release-age` accepts one version early, for testing; the lock records it for that version only.

- **Value:** Text: a length of time with its unit, in the two forms a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'7d'`, `'36h'`, `'0s'`. Unlike the server's settings, it may be nothing, but not less.
- **Default:** `'7d'`
