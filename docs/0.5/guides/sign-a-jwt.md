# Sign a JWT

To sign a **JWT** (HS256), use `computeHmac` over two `Json.fromData(…)` parts in base64url. To check one, use `isEqualInConstantTime`. This takes a few dozen lines of Skate, which are in the conformance corpus as `jwt`.
