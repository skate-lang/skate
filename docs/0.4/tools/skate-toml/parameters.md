# [parameters]

The app's own values for this profile, which it reads with `ProfileParameters.decode(Parameters, ProfileParameters.read())` from `@skate.process`. Each profile lists its own, and `skate check` reads every profile's against the type. This file is committed, so a secret goes in an environment variable instead.

Each profile has its own, `[profiles.<name>.parameters]`, with names the app chooses: nothing in this table is a setting of Skate's.

```toml
[profiles.production.parameters]
payments = 'live'
```
