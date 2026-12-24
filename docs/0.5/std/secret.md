# @skate.secret

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

Sensitive values: [`Secret`](#Secret), for passwords, API keys, tokens, and
private keys. A `Secret` holds a value so that it can't leak by
accident. It's built in, like `Result`.

**On this page:** [Recipes](#recipes) · [Types](#types)

**All names:** [`Secret`](#Secret) · [`Secret.create`](#Secret.create) · [`reveal`](#Secret.reveal)

Only [`Secret.reveal`](#Secret.reveal) gives the value inside a `Secret`, so a reviewer
can find every place where the value leaves by searching for that
word.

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

- **Decoding into a field makes a `Secret`.** The value can come from
  JSON, a form, environment variables, or a database row, and decoding
  reads it and wraps it. In code, use [`Secret.create`](#Secret.create). If a value
  can't be decoded into a `Secret`, the error doesn't show the value:
  the issue names the field and the type, never the text.
- **A `Secret` is never written out.** `Json.encode` and every other
  encoder refuse a type with a `Secret` anywhere in it (E0416). An
  interpolation in a text, `html`, or SQL text template refuses one
  too (E0606). Where the text is meant to hold the value, write
  `{value.reveal()}`. The template refuses it and doesn't show
  `[redacted]`, because a page that says `[redacted]` is a bug that
  passes every test.
- **In a query, a `Secret` is bound as its value.**
  ``sql`…WHERE token = {secret}` `` sends the value as a parameter,
  never as text. **`db.preview(query)` shows `[redacted]`** in its
  place.
- **The runtime shows `[redacted]`** wherever it shows a value that
  holds a `Secret`: a record in the log, a development error page, or
  a failed test's `assertEqual` (`apiKey ([redacted] ≠ [redacted])`).
- **You can't compare secrets with `==`** (E0357), because the time it
  takes says how much of a guess matched. Compare them with
  `isEqualInConstantTime(bytes(a.reveal()), bytes(b.reveal()))` from
  `@skate.crypto`. You can test a `Secret | null` against `null`
  (`key == null`), because that says only whether there is one.
- **The crypto functions take a `Secret`:** `hashPassword`,
  `verifyPassword`, `computeHmac`'s key, `EncryptionKey.parse`,
  `SigningKey.parse`, and `Totp.parse`. A value read from a form or
  the environment is already a `Secret`. If you have the value as
  text, wrap it with `Secret.create(text)`.
- **A `Secret` is never read from `skate.toml`** (E0358). That file is
  committed with the code, so a type passed to
  `ProfileParameters.decode` can't have a `Secret` field. Secrets come
  from the environment.
- Wiping a secret's memory when it's dropped is **(later)**.

## Types {#types}

### Secret {#Secret}

```sk8
type Secret<$Value> = opaque($Value)
```

A password, an API key, a token, or a private key, held so that it
can't leak by accident. You can decode into a `Secret`, bind it into a
query, and give it to the crypto functions. You can't encode it, show
it in a template, or compare it with `==`. Only [`Secret.reveal`](#Secret.reveal) gives
the value.

#### Secret.create {#Secret.create}

```sk8
constant Secret.create = (value: $Value): Secret<$Value>
```

A secret that holds `value`. Use it for text that isn't read from a
body, a form, the environment, or a column, such as a password in a
test or text that you already have.

#### reveal {#Secret.reveal}

```sk8
constant reveal = (self: Secret<$Value>): $Value
```

The value that the secret holds. Call it only where the value has to
leave the secret: to compare it with `isEqualInConstantTime`, or to
pass it to a function that doesn't take a `Secret`.

Source: `packages/skate/secret.sk8`
