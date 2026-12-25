# skate keys

- **`skate keys encryption | signing`** prints a new key for `@skate.crypto`. `encryption` prints 32 random bytes in base64, for `EncryptionKey.parse`. `signing` prints an ML-DSA-87 pair as PEM, the private key and then the public one, for `SigningKey.parse` and `VerifyingKey.parse`.
- **The command prints a key and never writes it to a file.** Keep the key in the deployment's environment or secret store.
- **A key has no JSON form**, because it's text to copy into that store. `--format json` is refused (exit status 2) and not ignored, so a script that asks for JSON never gets a PEM.
