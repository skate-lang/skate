# Sign a JWT

- **A JWT** (HS256) is `computeHmac` over two `Json.fromData(…)` parts in base64url, checked with `isEqualInConstantTime`: a few dozen lines of Skate, in the conformance corpus as `jwt`.
