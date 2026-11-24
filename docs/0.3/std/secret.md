# @skate.secret

## Secrets {#secrets}

**`Secret<$Value>`** is built in, like `Result`: a password, an API key, a token or a private key, held so that it can't leak by accident. Nothing reads through it except **`secret.reveal()`**, so every place the value leaves is a word a reviewer can search for.

```sk8
import @skate.process [Environment];

type Login = { email: string, password: Secret<string> };
type Keys = { STRIPE_KEY: Secret<string> };

constant authorization = (): string => {
    constant keys = Environment.decode(Keys, Environment.read()) ?? panic('STRIPE_KEY is not set');
    return `Bearer {keys.STRIPE_KEY.reveal()}`;
};
```

- **Made by decoding into a field**, from JSON, a form, environment variables or a database row, which read what it holds and wrap it; or in code with **`Secret.create(value)`**, for a password in a test or text already in hand. A value that fails to decode into one isn't shown in the error: the issue names the field and the type, never the text.
- **Never written out.** `Json.encode` and every other encoder refuse a type with a `Secret` anywhere in it (E0416). A template hole refuses one too, in text, `html` and SQL text alike (E0606), and the fix is `{value.reveal()}` where the text is meant to hold it. It is refused rather than shown as `[redacted]`: a page reading `[redacted]` is a bug that passes every test.
- **Bound into a query as its value**: `sql`…WHERE token = {secret}`` sends what it holds as a parameter, never as text, and **`db.preview(query)` shows `[redacted]`** in its place.
- **Shown as `[redacted]`** wherever the runtime shows a value holding one: a record in the log, a development error page, a failed test's `assertEqual` (`apiKey ([redacted] ≠ [redacted])`).
- **Not compared with `==`** (E0357), whose time says how much of a guess matched: compare with `isEqualInConstantTime(bytes(a.reveal()), bytes(b.reveal()))` from `@skate.crypto`. Testing a `Secret | null` against `null` (`key == null`) is allowed: it says only whether there is one.
- **The crypto functions take one:** `hashPassword`, `verifyPassword`, `computeHmac`'s key, `EncryptionKey.parse`, `SigningKey.parse` and `Totp.parse`. Read from a form or the environment, the value is already a `Secret`; text in hand is wrapped with `Secret.create(text)`.
- **Never read from `skate.toml`** (E0358): it is committed with the code, so a type passed to `ProfileParameters.decode` can't have a `Secret` field. Secrets come from the environment.
- Wiping a secret's memory when it is dropped is **(later)**.
