# Changelog

What each version of Skate changed that a project may need to act on.
Before 1.0, each minor version may change the language, so a project runs
only on the minor version its `skate.toml` names (`skate = '0.2'`).
`skate check --write` moves a project to the Skate you're running and
then reports the code that has to change; this file says what it can't
do for you.

## 0.2 (unreleased)

### Needs doing by hand

- **A program opens only the files `skate.toml` lists.** List each file
  under `[files] read = […]` or `write = […]` (write includes reading,
  creating and deleting); a profile adds its own under
  `[profiles.<name>.files]`. With no `[files]` section, a program opens no
  files at all. `skate check` names each database file written in the
  code and gives the lines to add (E0719); a path the program builds while
  it runs is refused when it's opened.
- **A declared profile sets `[limits] shared`.** It caps the memory
  shared across requests (the top-level constants each worker keeps, plus
  `bytes` such as embedded files, kept once), checked when the program
  loads; `skate serve` refuses to start over it (E0720). The default
  profiles use `'256MB'`.
- **A custom `SessionBackend` drops `extend`.** The interface is now
  `load`, `save`, `remove` and `removeExpired`; a read saves the whole
  session instead.
- **A package that reads `profileName()` needs the `environment`
  capability**, and so does one that makes a `SessionStore`, which reads
  it. Apps are unaffected.

### Moved for you by `skate check --write`

- `skate = '0.1'` becomes `skate = '0.2'`.
- `[http] destinations` moves to `[network] destinations` (E0701).

### Other changes

- A top-level constant is copied once per worker and kept between
  requests, instead of once per request, and embedded files are shared
  rather than copied. Reading a constant is never charged to a request's
  `[limits] memory`.
- The server uses `max(2, workers / 2)` I/O threads instead of two.
