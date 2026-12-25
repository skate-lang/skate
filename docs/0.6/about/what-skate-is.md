# What Skate is

- **A general-purpose language, built first for the web.** It aims to make a site as easy to deploy and run as PHP does. Today Skate code runs on a bytecode VM written in Rust, in one of three ways: as a web app under the Skate server, as a script, or as tests.
- **Native compilation** **(later)** builds binaries from the same language, with no VM. Every language feature applies to both. Nothing in the language itself depends on the web: requests and responses come from the standard library.
- **Lessons from PHP built in:**
  - You pass dependencies explicitly.
  - You write SQL only through safe templates.
  - Skate escapes HTML automatically.
  - There's no truthiness.
  - Errors are explicit and typed.
- **Easy to read and generate:** one obvious way to write each thing, a formatter with no settings, and diagnostics that suggest a concrete fix.
- **Post-quantum first.** [`@skate.crypto`](../std/crypto.md) signs with ML-DSA-87 (FIPS 204), and uses 256-bit keys and SHA-512, which a quantum computer doesn't break. Every TLS connection that Skate opens (HTTP, PostgreSQL, Redis) offers the hybrid key exchange X25519MLKEM768 first, so traffic recorded today can't be decrypted later. If a server doesn't support it, the connection uses classical X25519.

  This doesn't cover:
  - visitors' connections, which [the proxy in front](../guides/behind-a-proxy.md#tls) encrypts;
  - certificates, which are still classical across the web;
  - FIPS 140-3 validation. The algorithms are approved, and `aws-lc-rs` is the only cryptography, but this build of it isn't validated.
- Skate files use the `.sk8` extension, and `skate.toml` configures a project. Skate is statically and strictly typed.
