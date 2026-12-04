# @skate.secret

Built in: never imported.

Needs no [grants](../tools/grants.md).

Sensitive values: [`Secret`](#Secret), for passwords, API keys, tokens and
private keys, held so that they can't leak by accident. It's built
in, like `Result`.

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`Secret`](#Secret) · [`Secret.create`](#Secret.create) · [`reveal`](#Secret.reveal)

Nothing reads through a `Secret` except [`Secret.reveal`](#Secret.reveal), so every
place the value leaves is a word a reviewer can search for.

## Recipes {#recipes}

#### Secrets {#secrets}

```sk8
import @skate.process [Environment];

type Login = { email: string, password: Secret<string> };
type Keys = { STRIPE_KEY: Secret<string> };

constant authorization = (): string => {
    constant keys = Environment.decode(Keys, Environment.read()) ?? panic('STRIPE_KEY is not set');
    return `Bearer {keys.STRIPE_KEY.reveal()}`;
};
```

- **Made by decoding into a field**, from JSON, a form, environment
  variables or a database row, which read what it holds and wrap it;
  or in code with [`Secret.create`](#Secret.create). A value that fails to decode into
  one isn't shown in the error: the issue names the field and the
  type, never the text.
- **Never written out.** `Json.encode` and every other encoder
  refuse a type with a `Secret` anywhere in it (E0416). A template
  interpolation refuses one too, in text, `html` and SQL text alike
  (E0606), and the fix is `{value.reveal()}` where the text is meant
  to hold it. It is refused rather than shown as `[redacted]`: a
  page reading `[redacted]` is a bug that passes every test.
- **Bound into a query as its value**:
  ``sql`…WHERE token = {secret}` `` sends what it holds as a
  parameter, never as text, and **`db.preview(query)` shows
  `[redacted]`** in its place.
- **Shown as `[redacted]`** wherever the runtime shows a value
  holding one: a record in the log, a development error page, a
  failed test's `assertEqual` (`apiKey ([redacted] ≠ [redacted])`).
- **Not compared with `==`** (E0357), whose time says how much of a
  guess matched: compare with
  `isEqualInConstantTime(bytes(a.reveal()), bytes(b.reveal()))` from
  `@skate.crypto`. Testing a `Secret | null` against `null`
  (`key == null`) is allowed: it says only whether there is one.
- **The crypto functions take one:** `hashPassword`,
  `verifyPassword`, `computeHmac`'s key, `EncryptionKey.parse`,
  `SigningKey.parse` and `Totp.parse`. Read from a form or the
  environment, the value is already a `Secret`; text in hand is
  wrapped with `Secret.create(text)`.
- **Never read from `skate.toml`** (E0358): it is committed with the
  code, so a type passed to `ProfileParameters.decode` can't have a
  `Secret` field. Secrets come from the environment.
- Wiping a secret's memory when it is dropped is **(later)**.

## Types {#types}

### Secret {#Secret}

```sk8
type Secret<$Value> = opaque($Value)
```

A password, an API key, a token or a private key, held so that it
can't leak by accident: it can be decoded into, bound into a query
and handed to the crypto functions, but not encoded, shown in a
template or compared with `==`. [`Secret.reveal`](#Secret.reveal) is the one way to
the value.

#### Secret.create {#Secret.create}

```sk8
constant Secret.create = (value: $Value): Secret<$Value>
```

A secret holding `value`: for text that isn't read from a body, a
form, the environment or a column, such as a password in a test or
text already in hand.

#### reveal {#Secret.reveal}

```sk8
constant reveal = (self: Secret<$Value>): $Value
```

The value the secret holds. Call it only where the value has to leave
the secret: to compare it with `isEqualInConstantTime`, or to pass it
to a function that doesn't take a `Secret`.

Source: `packages/skate/secret.sk8`
