# Run behind nginx or a load balancer

```toml
# skate.toml: nginx on this machine, and load balancers on the private network
[profiles.production.http]
trustedProxies = ['127.0.0.1', '10.0.0.0/8']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```

## Visitors' TLS {#tls}

The Skate server speaks plain HTTP, so the encryption visitors get, post-quantum key exchange included, is the proxy's. Caddy 2.10 and later, and nginx built with OpenSSL 3.5 or later, offer the hybrid X25519MLKEM768 by default; nginx loses it when `ssl_ecdh_curve` lists only classical groups. Check your own with OpenSSL 3.5: `openssl s_client -groups X25519MLKEM768 -connect example.com:443` connects only if the proxy accepts the hybrid. Connections Skate opens itself offer it first ([`HttpClient`](../std/http.md#http-client), [PostgreSQL](../std/sql.md#postgres), [Redis](../std/redis.md)).
