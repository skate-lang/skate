# {directory}

A web app written in Skate.

```sh
skate serve --profile development    # serves it on http://127.0.0.1:8080
skate test                           # runs the tests in src/index.test.sk8
skate check                          # checks the code; --write also formats it
```

## In production

`skate serve` runs the `production` profile, which answers only the
host names listed in `skate.toml`, and won't start with none. Add the
names the app is reached at:

```toml
[http]
hosts = ['example.com', 'www.example.com']
```

Behind a proxy such as nginx, also say which proxy to trust, the
header it names the client in, and how clients reach it, since
`request.url` and the app's links use that scheme rather than the
proxy's connection to the server:

```toml
[profiles.production.http]
trustedProxies = ['127.0.0.1']
forwardedHeader = 'x-forwarded-for'
scheme = 'https'
```

`skate explain config` describes these and every other setting.
