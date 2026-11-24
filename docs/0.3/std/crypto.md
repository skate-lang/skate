# @skate.crypto

## Cryptography {#cryptography}

<!-- fragment: lines from different places in an app, shown together -->
```sk8
import @skate.crypto [hash, computeHmac, isEqualInConstantTime, hashPassword, verifyPassword, EncryptionKey, Totp];

// `form.password` is a `Secret<string>`, read from the form.
constant stored = hashPassword(form.password);                      // at sign-up
constant check = try verifyPassword(form.password, user?.passwordHash);   // at sign-in: 'correct' | 'outdated' | 'incorrect'

// `keys.WEBHOOK_SECRET` is a `Secret<bytes>`, read from the environment.
constant expected = computeHmac(keys.WEBHOOK_SECRET, request.body, 'sha256');   // a webhook's signature
constant genuine = isEqualInConstantTime(expected, signature);

constant sealed = fieldKey.encrypt(bytes(secret), `users/{user.id}/totp`);
constant step = totp.verify(form.code, after = user.lastTotpStep) ?? fail Forbidden({ reason: 'wrong or used code' });
```

`@skate.crypto` has one function or type for each job a web app has, every algorithm NIST-approved and Skate's own choices following CNSA 2.0 (AES-256, SHA-512). It is **not a FIPS 140-3 validated build**: the algorithms are approved; the module running them (`aws-lc-rs`) isn't certified here, and nothing in the design keeps one from being. **`aws-lc-rs` is the only cryptography in Skate, with one exception**: logging in to PostgreSQL with a password (SCRAM-SHA-256) hashes it with the RustCrypto implementations inside the Postgres protocol library, which has no way to use another. That hashing proves the password to the server; the connection's encryption is still `aws-lc-rs`'s.

- **Random bytes:** `bytes.generateRandom(length)`, from the secure generator, the only one there is: `bytes.generateRandom(32).toBase64(urlSafe = true)` is a token.
- **Digests and HMACs name their algorithm at every call**, with no default: `hash(data, 'sha256' | 'sha512')`, `computeHmac(key, data, 'sha1' | 'sha256' | 'sha512')`, `bytes` in and out, the key a `Secret<bytes>`. `'sha512'` is the one to choose; `'sha256'` is there because other systems ask for it, and `'sha1'` only for `computeHmac`, which authenticator apps use. `md5` or `sha1(…)` gets a pointer to these. A MAC is checked with `isEqualInConstantTime`, never `==`.
- **Keys and passwords are taken as a `Secret`** (see [*Secrets*](secret.md#secrets)): `hashPassword`, `verifyPassword`, `computeHmac`'s key, `EncryptionKey.parse`, `SigningKey.parse` and `Totp.parse`. Text in hand is wrapped with `Secret.create(text)`.
- **Passwords:** `hashPassword(password)` gives a string to store (PBKDF2-HMAC-SHA-512, 220,000 iterations, in the PHC format, salt and settings inside); `verifyPassword(password, stored)` answers `'correct'`, `'incorrect'`, or `'outdated'` (correct, but made with older settings: store a new hash). `stored` may be `null` for an account that doesn't exist, and the time taken is the same.
- **Encryption:** `EncryptionKey.parse(text)` reads 32 bytes of base64 (`skate keys encryption`, or `openssl rand -base64 32`), usually from the environment; a key can't be printed, logged or encoded. `key.encrypt(data, context)` seals with AES-256-GCM under a key derived for `context`, which isn't secret, isn't stored and must be given again to `decrypt`: sealed bytes moved to another row don't open. A context that never changes allows about four billion messages per key, so put an id in it.
- **One-time codes (TOTP)** for authenticator apps: `Totp.generate()`, `toBase32()` (a `Secret<string>`, as sensitive as the secret) to store (encrypted) and `Totp.parse` to read back, `createSetupLink(issuer, account)` for the link an authenticator app scans, which `@skate.qr` draws as a QR code (see [*QR codes*](qr.md#qr-codes)), and `verify(code, after)`, which returns the time step matched, or `null`. Passing the last step accepted as `after` makes each code work once; limiting attempts is the app's job.
- **Errors never repeat what was read**: a bad key, a bad TOTP secret, and `InvalidHex`, `InvalidBase64` and `InvalidBase32` say where and why, not what, since what's decoded is often a secret.
- **Signatures:** `SigningKey.parse(pem)` and `VerifyingKey.parse(pem)` read ML-DSA-87 keys (FIPS 204, post-quantum), `key.sign(data)` gives 4,627 bytes, and `verifyingKey.verify(data, signature)` fails with `InvalidSignature`; `signingKey.verifyingKey` is the public half, and `toPem()` writes it for whoever checks. For a service that checks what another signed, with only the public key. `skate keys signing` makes a pair, and `skate keys encryption` an `EncryptionKey`.
- **Not provided:** checking RSA, ECDSA or Ed25519 signatures (tokens from identity providers, passkeys, webhooks signed that way), MD5, and reading bcrypt or Argon2 hashes. No outside service checks ML-DSA signatures yet, and a pairing with a classical signature (as Germany's BSI and the EU recommend) is **(later)**.
