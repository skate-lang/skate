# {directory}

A web app written in Skate.

```sh
skate serve --profile development    # serves it on http://127.0.0.1:8080
skate test                           # runs the tests in src/index.test.sk8
skate check                          # checks the code; --write also formats it
```

## In production

`skate serve` runs the `production` profile. It answers only requests
for the host names listed in `skate.toml`, and it doesn't start if none
is listed. Add the names that clients use to reach the app:

```toml
[http]
hosts = ['example.com', 'www.example.com']
```

If the app is behind a proxy such as nginx, also set:

- the proxy to trust;
- the header in which the proxy names the client;
- the scheme that clients use to reach the proxy. `request.url` and the
  app's links use this scheme, not the scheme of the proxy's connection
  to the server.

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```

`skate explain config` describes these and every other setting.
