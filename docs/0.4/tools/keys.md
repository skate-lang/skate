# skate keys

- **`skate keys encryption | signing`** prints a new key for `@skate.crypto`: 32 random bytes in base64 for `EncryptionKey.parse`, or an ML-DSA-87 pair as PEM (the private key, then the public one) for `SigningKey.parse` and `VerifyingKey.parse`. A key is printed, never written to a file: it belongs in the deployment's environment or secret store.
