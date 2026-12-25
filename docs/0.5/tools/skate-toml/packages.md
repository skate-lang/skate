# [packages]

`[packages]` says how `skate package` accepts the packages listed in [`[dependencies]`](dependencies.md). Write it once, at the top of the file, never per profile.

```toml
[packages]
minimumReleaseAge = '7d'
```

**On this page:** [`minimumReleaseAge`](#minimumReleaseAge)

## minimumReleaseAge {#minimumReleaseAge}

`skate package add` and `skate package upgrade` refuse a version younger than this. It protects against releases that are hijacked and then withdrawn within days. `'0s'` accepts any age.

A git tag's author sets its date, so every command says that the age can't be trusted the way a registry's will be. To accept one version early, for testing, use `skate package add … --skip-release-age`. `skate.lock` records this for that version only.

- **Value:** Text: a length of time with its unit, in either form that `Duration` reads ([*A span as text*](../../std/timestamp.md#duration-text)): `'7d'`, `'36h'`, `'0s'`. Unlike the server's settings, it may be zero. It can't be negative.
- **Default:** `'7d'`
