# Profiles and profile parameters

- **A profile is a named group of settings for one way to run a program.** Skate has two: `production`, for the public, and `development`, for working on the program. In `skate.toml`, you change their settings, or declare a profile of your own, such as `qa` ([*Profiles* in `skate.toml`](skate-toml.md#profiles)).

- **Choose a profile with `--profile <name>`.** If you don't, each command uses its default:
  - `skate serve` and `skate run` use `production`, so a forgotten flag never shows the public a development error page.
  - `skate test` uses `development`, so tests never use production's parameters because someone left the flag out.

  `skate check` takes no profile: it checks the settings of every one.

- **`development` differs from `production` in these ways:**
  - An error shows a detailed page, with the source code and the stack trace. No other profile does this, whatever it sets.
  - The server reloads the program when you save a file ([`skate serve`](serve.md#development)).
  - The log keeps entries of every level.
  - The log has an entry for every request.
  - The server answers to `localhost` and `127.0.0.1`. In every other profile, you must list the host names that it answers to ([`hosts`](skate-toml/http.md#hosts)).

- **A profile's `parameters` table holds the app's own values**, such as which payment service to use. Each profile lists its own:

  ```toml
  [profiles.development.parameters]
  payments = 'test'

  [profiles.production.parameters]
  payments = 'live'
  ```

  The app reads the parameters of the profile that it runs under, as a type that it declares ([`ProfileParameters`](../std/process.md#ProfileParameters)). `skate check` checks every profile's parameters against that type. `skate.toml` is committed, so put a secret in an environment variable instead.
