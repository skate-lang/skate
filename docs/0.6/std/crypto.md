# @skate.crypto

```sk8
import @skate.crypto [
    Digest,
    HmacDigest,
    hash,
    computeHmac,
    isEqualInConstantTime,
    PasswordCheck,
    InvalidPasswordHash,
    hashPassword,
    verifyPassword,
    InvalidKey,
    EncryptionKey,
    InvalidCiphertext,
    Totp,
    SigningKey,
    VerifyingKey,
    InvalidSignature,
];
```

Needs no [permissions](../tools/permissions.md).

Cryptography: hashes, HMACs, passwords, encryption, one-time codes,
and signatures, with one function or type for each job that a web
app has.
`import @skate.crypto [hash, computeHmac, EncryptionKey];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`Digest`](#Digest) · [`EncryptionKey`](#EncryptionKey) · [`EncryptionKey.parse`](#EncryptionKey.parse) · [`HmacDigest`](#HmacDigest) · [`InvalidCiphertext`](#InvalidCiphertext) · [`InvalidKey`](#InvalidKey) · [`InvalidPasswordHash`](#InvalidPasswordHash) · [`InvalidSignature`](#InvalidSignature) · [`PasswordCheck`](#PasswordCheck) · [`SigningKey`](#SigningKey) · [`SigningKey.parse`](#SigningKey.parse) · [`Totp`](#Totp) · [`Totp.generate`](#Totp.generate) · [`Totp.parse`](#Totp.parse) · [`VerifyingKey`](#VerifyingKey) · [`VerifyingKey.parse`](#VerifyingKey.parse) · [`computeHmac`](#computeHmac) · [`createSetupLink`](#Totp.createSetupLink) · [`decrypt`](#EncryptionKey.decrypt) · [`encrypt`](#EncryptionKey.encrypt) · [`generateCode`](#Totp.generateCode) · [`hash`](#hash) · [`hashPassword`](#hashPassword) · [`isEqualInConstantTime`](#isEqualInConstantTime) · [`sign`](#SigningKey.sign) · [`toBase32`](#Totp.toBase32) · [`toPem`](#VerifyingKey.toPem) · [`verify` (Totp)](#Totp.verify) · [`verify` (VerifyingKey)](#VerifyingKey.verify) · [`verifyPassword`](#verifyPassword) · [`verifyingKey`](#SigningKey.verifyingKey)

Every algorithm is NIST-approved, and Skate's own choices follow
CNSA 2.0 (AES-256, SHA-512). This is **not a FIPS 140-3 validated
build**: the algorithms are approved, but the module that runs them
(`aws-lc-rs`) isn't certified here. Nothing in the design prevents a
validated build. If another system reads a result (a digest, an
HMAC), the call names its algorithm. If Skate reads it back (a
password hash, a ciphertext), the result carries its own, so a later
release can change it without breaking what's stored.

**`aws-lc-rs` is the only cryptography in Skate, with one
exception.** To log in to PostgreSQL with a password
(SCRAM-SHA-256), Skate hashes the password with the RustCrypto
implementations inside the Postgres protocol library, which has no
way to use another. That hashing proves the password to the server.
`aws-lc-rs` still encrypts the connection.

## Recipes {#recipes}

#### Cryptography {#cryptography}

```sk8
import @skate.http [Forbidden];

// At sign-up, and at sign-in: 'correct' | 'outdated' | 'incorrect'.
constant signUp = (password: Secret<string>): string => hashPassword(password);
constant signIn = (password: Secret<string>, stored: string | null): Result<PasswordCheck, Error> =>
    ok(try verifyPassword(password, stored));

// A webhook's signature, with the secret read from the environment.
constant checkWebhook = (secret: Secret<bytes>, body: bytes, signature: bytes): boolean =>
    isEqualInConstantTime(computeHmac(secret, body, 'sha256'), signature);

constant encryptSecret = (key: EncryptionKey, userId: integer, secret: string): bytes =>
    key.encrypt(bytes(secret), `users/{userId}/totp`);

constant checkCode = (totp: Totp, code: string, lastStep: integer | null): Result<integer, Forbidden> =>
    ok(totp.verify(code, after = lastStep) ?? fail Forbidden({ reason: 'wrong or used code' }));
```

- **Random bytes:** `bytes.generateRandom(length)`, from the secure
  generator, the only one there is.
  `bytes.generateRandom(32).toBase64(urlSafe = true)` is a token.
- **Digests and HMACs name their algorithm at every call**, with no
  default: [`hash`](#hash) and [`computeHmac`](#computeHmac) take and return `bytes`. If you
  write `md5` or `sha1(…)`, the error points to these. Check a MAC
  with [`isEqualInConstantTime`](#isEqualInConstantTime), never `==`.
- **Keys and passwords are taken as a `Secret`** (see
  [*Secrets*](secret.md#secrets)): [`hashPassword`](#hashPassword), [`verifyPassword`](#verifyPassword),
  `computeHmac`'s key, [`EncryptionKey.parse`](#EncryptionKey.parse), [`SigningKey.parse`](#SigningKey.parse),
  and [`Totp.parse`](#Totp.parse). Wrap text that you already have with
  `Secret.create(text)`.
- **Passwords:** [`hashPassword`](#hashPassword) gives a string to store, and
  [`verifyPassword`](#verifyPassword) answers `'correct'`, `'incorrect'`, or
  `'outdated'`.
- **Encryption:** an [`EncryptionKey`](#EncryptionKey) encrypts bytes with
  [`EncryptionKey.encrypt`](#EncryptionKey.encrypt) under a context. You must give the same
  context to [`EncryptionKey.decrypt`](#EncryptionKey.decrypt).
- **One-time codes (TOTP)** for authenticator apps: [`Totp`](#Totp). Its
  [`Totp.createSetupLink`](#Totp.createSetupLink) is the link that an authenticator app
  scans, and `@skate.qr` draws that link as a QR code (see
  [*QR codes*](qr.md#qr-codes)).
- **Errors never repeat what was read.** A bad key, a bad TOTP
  secret, and `InvalidHex`, `InvalidBase64`, and `InvalidBase32` say
  where and why, not what, because what's decoded is often a secret.
- **Signatures:** a [`SigningKey`](#SigningKey) signs and a [`VerifyingKey`](#VerifyingKey) checks,
  with ML-DSA-87. They're for a service that checks what another
  signed, with only the public key. `skate keys signing` makes a
  pair, and `skate keys encryption` makes an `EncryptionKey`.
- **Not provided:** checking RSA, ECDSA, or Ed25519 signatures
  (bearer tokens from an identity provider, passkeys, and webhooks
  signed that way), MD5, and reading bcrypt or Argon2 hashes. No
  outside service checks ML-DSA signatures yet. Pairing one with a
  classical signature (as Germany's BSI and the EU recommend) is
  **(later)**.

## Types {#types}

### Digest {#Digest}

```sk8
type Digest = 'sha256' | 'sha512'
```

The digests that `hash` takes. Choose `'sha512'`. `'sha256'` is
there because other systems ask for it (Subresource Integrity, PKCE,
and content addresses).

### HmacDigest {#HmacDigest}

```sk8
type HmacDigest = 'sha1' | 'sha256' | 'sha512'
```

The digests that [`computeHmac`](#computeHmac) takes: [`hash`](#hash)'s, and `'sha1'`, which
only HMAC may use. HMAC-SHA-1 is still sound and still approved, and
it's what authenticator apps compute (see `Totp`). SHA-1 alone is
not.

### PasswordCheck {#PasswordCheck}

```sk8
type PasswordCheck = 'correct' | 'outdated' | 'incorrect'
```

What `verifyPassword` found. `'outdated'` is a correct password
whose stored hash was made with settings other than this release's.
Store a new one with `hashPassword` while you have the password.

### EncryptionKey {#EncryptionKey}

```sk8
type EncryptionKey = native
```

A key for [`EncryptionKey.encrypt`](#EncryptionKey.encrypt) and [`EncryptionKey.decrypt`](#EncryptionKey.decrypt). It
can't be printed, logged, encoded, or compared, and there is no way
to read it back out.

#### EncryptionKey.parse {#EncryptionKey.parse}

```sk8
constant EncryptionKey.parse = (text: Secret<string>): Result<EncryptionKey, InvalidKey>
```

A key from its text form: 32 random bytes in base64, as
`skate keys encryption` or `openssl rand -base64 32` writes. Keep it
in the environment, not in the code.

#### encrypt {#EncryptionKey.encrypt}

```sk8
constant encrypt = (self: EncryptionKey, data: bytes, context: string): bytes
```

`data`, encrypted so that `decrypt` finds any change (AES-256-GCM).
`context` says what the data is and where it belongs
(`` `users/{id}/totp` ``). It isn't secret and isn't stored. You
must give `decrypt` the same one, so it can't decrypt bytes that
were moved anywhere else.

Each context gets a key of its own, derived from this one, and each
key is good for about four billion messages. A context that never
changes, such as `'session'`, reaches that in about 50 days at a
thousand a second, so put an id in it. Each call gives different
bytes.

#### decrypt {#EncryptionKey.decrypt}

```sk8
constant decrypt = (self: EncryptionKey, encrypted: bytes, context: string): Result<bytes, InvalidCiphertext>
```

The data that `encrypt` was given, if nothing in the bytes was changed.

### Totp {#Totp}

```sk8
type Totp = opaque(bytes)
```

A secret for time-based one-time passwords (TOTP, RFC 6238), which a
user's authenticator app and the server share. A code has six
digits, and there's a new one every 30 seconds, made with
HMAC-SHA-1: the form that every authenticator app reads. The secret
can't reach a template, a log line, or JSON by accident.
[`Totp.toBase32`](#Totp.toBase32) is the way out, to store it (encrypted) and to show
it, and [`Totp.parse`](#Totp.parse) reads it back.

#### Totp.generate {#Totp.generate}

```sk8
constant Totp.generate = (): Totp
```

A new secret: 20 random bytes.

#### Totp.parse {#Totp.parse}

```sk8
constant Totp.parse = (text: Secret<string>): Result<Totp, InvalidKey>
```

A secret from its stored text, base32 as [`Totp.toBase32`](#Totp.toBase32) writes it.

#### toBase32 {#Totp.toBase32}

```sk8
constant toBase32 = (self: Totp): Secret<string>
```

The secret as base32, to store, and to show so that a user can type
it in. It's as sensitive as the secret, so it's a `Secret<string>`.
Where you have to show it, as on the setup page, use `.reveal()`.

#### createSetupLink {#Totp.createSetupLink}

```sk8
constant createSetupLink = (self: Totp, issuer: string, account: string): string
```

The link an authenticator app reads, usually from a QR code the page
draws: `otpauth://totp/Guestbook:ann%40example.com?secret=…&issuer=Guestbook`.

#### generateCode {#Totp.generateCode}

```sk8
constant generateCode = (self: Totp, at: Timestamp = Timestamp.now()): string
```

The code at an instant, for tests, and for showing what to expect.
To check a code, use `verify`.

#### verify {#Totp.verify}

```sk8
constant verify = (self: Totp, code: string, after: integer | null, drift: integer = 1, at: Timestamp = Timestamp.now()): integer | null
```

The time step that `code` belongs to, or `null` if the code is
wrong. `after` is the step that this user's last accepted code
matched, or `null` for none. That step and earlier ones are refused,
so a code works once. Store the step that this returns, and pass it
next time. `drift` is how many steps either side of now are tried
(from 0 to 10). The app must limit how often an account may try.

```sk8
constant checkCode = (totp: Totp, code: string, lastStep: integer | null): integer | null =>
    totp.verify(code, after = lastStep);
```

### SigningKey {#SigningKey}

```sk8
type SigningKey = native
```

A private key that signs, with ML-DSA-87 (FIPS 204, the post-quantum
signature that CNSA 2.0 asks for). Like an `EncryptionKey`, it can't
be read back out. Make a pair with `skate keys signing`.

#### SigningKey.parse {#SigningKey.parse}

```sk8
constant SigningKey.parse = (pem: Secret<string>): Result<SigningKey, InvalidKey>
```

A signing key from PEM text, a PKCS #8 private key.

#### verifyingKey {#SigningKey.verifyingKey}

```sk8
property verifyingKey = (self: SigningKey): VerifyingKey
```

The public half of a signing key.

#### sign {#SigningKey.sign}

```sk8
constant sign = (self: SigningKey, data: bytes): bytes
```

A signature over `data`: 4,627 bytes. Two signatures of the same data
differ.

### VerifyingKey {#VerifyingKey}

```sk8
type VerifyingKey = native
```

A public key that checks signatures. Safe to publish.

#### VerifyingKey.parse {#VerifyingKey.parse}

```sk8
constant VerifyingKey.parse = (pem: string): Result<VerifyingKey, InvalidKey>
```

A verifying key from PEM text, an SPKI public key.

#### toPem {#VerifyingKey.toPem}

```sk8
constant toPem = (self: VerifyingKey): string
```

The public key as PEM, to give to whoever checks the signatures.

#### verify {#VerifyingKey.verify}

```sk8
constant verify = (self: VerifyingKey, data: bytes, signature: bytes): Result<void, InvalidSignature>
```

Succeeds when `signature` is this key's signature over `data`.

## Functions and constants {#functions-and-constants}

### hash {#hash}

```sk8
constant hash = (data: bytes, algorithm: Digest): bytes
```

The digest of `data`: 32 bytes for `'sha256'`, 64 for `'sha512'`.
Use it for fingerprints and checksums, never for passwords. For
those, use `hashPassword`.

### computeHmac {#computeHmac}

```sk8
constant computeHmac = (key: Secret<bytes>, data: bytes, algorithm: HmacDigest): bytes
```

The HMAC of `data` under `key`. It proves that whoever made it holds
the key, as a webhook's signature does. Check one with
[`isEqualInConstantTime`](#isEqualInConstantTime), never `==`. The key is a `Secret<bytes>`.

### isEqualInConstantTime {#isEqualInConstantTime}

```sk8
constant isEqualInConstantTime = (left: bytes, right: bytes): boolean
```

Whether two byte sequences are equal. The time this takes depends
only on their lengths, so a wrong guess doesn't reveal how close it
was.

### hashPassword {#hashPassword}

```sk8
constant hashPassword = (password: Secret<string>): string
```

A password hash to store, with its salt and settings inside it:
`'$pbkdf2-sha512$i=220000,l=32$…$…'` (PBKDF2 with HMAC-SHA-512, as
OWASP advises, 220,000 iterations, in the PHC format). It's
deliberately slow, about 50 ms. A password can be any length. A
deployment that must run in FIPS approved mode requires 14
characters or more in its own form rules.

### verifyPassword {#verifyPassword}

```sk8
constant verifyPassword = (password: Secret<string>, stored: string | null): Result<PasswordCheck, InvalidPasswordHash>
```

Checks a password against a stored hash. `stored` may be `null` for
"no such user". The work is done anyway, so the time taken doesn't
say whether the account exists.

## Errors {#errors}

### InvalidPasswordHash {#InvalidPasswordHash}

```sk8
type InvalidPasswordHash extends Error = {
    reason: string,
    getter message: string,
}
```

A stored password hash that isn't one this release reads.

### InvalidKey {#InvalidKey}

```sk8
type InvalidKey extends Error = {
    reason: string,
    getter message: string,
}
```

Text that isn't a key or a secret of the kind you asked for. The
error never holds the text.

### InvalidCiphertext {#InvalidCiphertext}

```sk8
type InvalidCiphertext extends Error = {
    getter message: string,
}
```

Encrypted bytes that couldn't be decrypted. The key is wrong, the
context is wrong, or the bytes were changed or cut short. These can't
be told apart.

### InvalidSignature {#InvalidSignature}

```sk8
type InvalidSignature extends Error = {
    reason: string,
    getter message: string,
}
```

A signature that doesn't fit the data and the key.

Source: `packages/skate/crypto.sk8`
