# Run behind nginx or a load balancer

```toml
# skate.toml: nginx on this machine, and load balancers on the private network
[profiles.production.http]
trustedProxies = ['127.0.0.1', '10.0.0.0/8']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```
