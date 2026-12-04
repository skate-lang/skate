# skate-keys

The `skate keys` program: makes a new key for `@skate.crypto`, so a
deployment needs no other tool.

## What it's for

`skate keys encryption` prints a key for `EncryptionKey.parse`: 32 random
bytes in base64. `skate keys signing` prints an ML-DSA-87 key pair for
`SigningKey.parse` and `VerifyingKey.parse`: the private key, then the
public one, as PEM, with a reminder on standard error (unless `--quiet`)
that the first block is the secret one. macOS's `openssl` (LibreSSL) can't
make an ML-DSA key at all, which is why Skate ships its own.

A key is printed, never written to a file: it belongs in the deployment's
environment or secret store, and where that is isn't this program's to
guess.

It is **not** responsible for generating or parsing keys: both functions,
`new_encryption_key` and `new_signing_key`, live in `skate-std`'s
`src/crypto.rs` (the one place that calls `aws-lc-rs`), next to the
natives that read the keys back. This crate is only the command line.

## Place in the system

- **In:** the kind, `encryption` or `signing`, and the shared flags.
- **Out:** the key on standard output; exit status from `skate-cli`'s
  `exit` codes.
- **Depends on:**
  - `skate-cli`: `CommonArgs` (`--quiet`, `--format`, `-h`/`--help`) and
    `exit`;
  - `skate-std`: `new_encryption_key`, `new_signing_key`.
- **Called by:** the `skate` dispatcher, which runs `skate-keys` for
  `skate keys` (git-style). No crate depends on it. `make install` installs
  it with every other `crates/*/src/main.rs` program.

## Important pieces

- `src/main.rs`: the whole program. `Args` and `Kind` are the clap
  definition; their doc comments are the `--help` text. `main` calls the
  `skate-std` function for the kind and prints the result.
- `tests/cli.rs`: runs the built binary (`CARGO_BIN_EXE_skate-keys`).

## Change recipes

**Add a kind of key:**

1. Write the generator in `skate-std`'s `src/crypto.rs` beside
   `new_encryption_key` and `new_signing_key`, exported from `skate-std`'s
   `src/lib.rs`, together with the native that parses it.
2. Add a `Kind` variant and its branch in `main`, with a doc comment (it
   becomes the help text), and extend the `Args` doc comment.
3. Add a test to `tests/cli.rs` for the output's shape; reading the key
   back belongs in a `corpus/features` case (`crypto`,
   `crypto_signatures` are the models).
4. Update `docs/0.4/tools/keys.md`, the `@skate.crypto` doc comments in
   `packages/skate/crypto.sk8` that mention `skate keys`, and
   `CHANGELOG.md`.

## Testing it

- `cargo nextest run -p skate-keys` (the `cli` target): an encryption key
  is 44 base64 characters and two runs differ; a signing key prints a
  private PEM then a public PEM and warns on standard error; a missing
  kind fails and names both kinds.
- That `@skate.crypto` reads what this prints is checked by
  `corpus/features/crypto` and `corpus/features/crypto_signatures`.

## Invariants and gotchas

- **Never write a key to disk** from here; the printed-only design is
  deliberate (see the crate doc comment).
- The reminder goes to standard error so `skate keys signing > key.pem`
  captures only the keys.
- `--format json` is accepted through `CommonArgs` but changes nothing:
  the output is always the keys as text.

## See also

- [`../skate-std/README.md`](../skate-std/README.md): where the keys are
  made and read.
- [`../skate-cli/README.md`](../skate-cli/README.md): the shared flags.
- [`../README.md`](../README.md): the crates map.
- [`docs/0.4/tools/keys.md`](../../docs/0.4/tools/keys.md) and
  [`docs/0.4/std/crypto.md`](../../docs/0.4/std/crypto.md).
