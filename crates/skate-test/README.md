# skate-test

The `skate test` program. It runs a project's tests.

## What it's for

`skate test [project]` runs every `*.test.sk8` file under the project's
source root, top to bottom. Each `test(…)` call is a test, which fails if
it panics (a failed assertion is a panic). The program prints a report
for each file (`✓` and `✗`, with what a failing test logged and the
folder that it left), or JSON with `--format json`. It exits 1 when any
test fails or a file stops outside any test.

It is **not** responsible for running the tests themselves: loading a
program with its test files and running each `test(…)` is
[`skate-program`](../skate-program/README.md)'s `testing` module
(`run_tests`, `FileReport`), and `@skate.test` (the test client, clocks,
`interceptChannels`, and so on) is in
[`skate-std`](../skate-std/README.md). This crate is the command that
uses them. It chooses the project, the profile, the grants, and the
limits, and writes the report.

## Place in the system

- **In:** a project's `skate.toml` or its folder (default `skate.toml`,
  written as a path), and `--profile` (default `development`).
- **Out:** the human report on standard output, or the JSON report; exit
  0 or 1, 2 for a wrong command line.
- **Depends on:**
  - `skate-cli`: common flags, `Output`, `Format`, exit codes, reporting
    diagnostics.
  - `skate-config`: reading `skate.toml` and picking the profile.
  - `skate-log`: escaping what a test logged.
  - `skate-program`: `load_in` with `Tests::Include`, `testing::run_tests`,
    `json::trap`.
  - `skate-semantics`: `Project::from_config`.
  - `skate-std`: the natives and the process-wide grants and settings.
  - `skate-vm`: `Limits`.
- **Called by:** the `skate` dispatcher, as `skate test …`. No crate
  depends on it. `skate-init`'s `tests/every_starter.rs` runs the binary
  on every starter.

### How `skate.toml` flows through it

`main` reads `skate.toml`, and stops on any diagnostic. It picks the
profile: **`development`, unless `--profile` names another**, so a test
can't use live services because someone left `--profile` out. Then it
applies the profile as `skate serve` does at startup:

- `set_destinations`, `set_trusted_origins`, and `set_resource_origins`;
- `set_files`, relative to the profile's working directory, as under
  `skate serve`, so a test opens the database that the profile names;
- `set_commands` with `Commands::unresolved`, which looks up no program,
  because none will start;
- `set_profile` and the timer maximum;
- `allow_limits`, so `setLimits` can't ask for more than the profile's
  maximum;
- the WebSocket, event stream, and channel settings.

The profile's `parameters` go to the program.

## Important pieces

Everything is in `src/main.rs` (about 300 lines):

1. `Args`: the project and `--profile`.
2. `LIMITS`: what each test may use: 30 seconds, 1GB, 10,000 frames, and
   `checked: true`. The `const _: () = assert!(LIMITS.checked, …)` line
   makes it a compile error to turn checked calls off.
3. `main`: refuses a bare word and a `.sk8r` (which holds no tests),
   reads the settings, applies the profile, loads the project with its
   tests (`skate_program::load_in`), sets the `Shared` budget to one
   worker's (`shared::set_budget(0, …)`; test runs belong to version 0,
   which is never served), runs `run_tests`, and prints the report.
4. `human_report`, `json_report`: the two report formats. A failing
   test's report shows what the test logged, and the folder that it
   left, so that you can look at its files. A passing test's report has
   neither.

## Change recipes

**Change the report.** Edit `human_report` or `json_report`. Each corpus
project has a snapshot of the human report. Run `make bless`, and read every
changed
`tests/snapshots/cli__reports_passing_failing_and_stopped_files@*.snap`.
`json_lists_every_test_with_its_failure` checks the JSON against an
expectation written by hand. Document it in `docs/<minor>/tools/test.md`.

**Add a test-runner behaviour** (a new kind of test, a hook around each
one): that's `skate-program`'s `src/testing.rs` and `@skate.test` in
`skate-std`. Add a project under `corpus/test/<name>/` with a
`skate.toml`: the snapshot glob finds it. If its tests are meant to fail,
add its name to `expected` in
`reports_passing_failing_and_stopped_files`. If a test in `tests/cli.rs`
checks a documented behaviour, give it a `// describes:` that names the
page.

**Apply a new process-wide setting.** Set it in `main` beside the others,
matching `skate-serve` (`serve` and `Grants::apply`) and `skate-run`
(`execute`).

**Change the limits.** Change `LIMITS` here, and the docs, which state them
in `docs/<minor>/tools/request-lifecycle.md` and
`docs/<minor>/tools/test.md`.

## Testing it

- `tests/cli.rs`: the binary on `corpus/test/*/skate.toml` (one snapshot
  each, via `insta::glob!`), and first checks each exit code against one
  written by hand (`expected`: 1 for the projects meant to fail). So if a
  Skate test breaks, the failure names it, and isn't only a changed
  snapshot. It also runs every project in `examples/` (`the_examples_pass`;
  a few that need a server are listed in `ON_A_SERVER`), the repository's
  own tools (`the_repository_s_tools_pass`) and the docs site
  (`the_docs_site_passes`). If one of those fails, the suite fails.
- `tests/postgres.rs`: `corpus/test/database_portable` on a real
  Postgres over TCP and a Unix socket, which must give the same report
  as SQLite. It starts a throwaway server (`SKATE_TEST_POSTGRES_BIN`
  names the folder holding `initdb` and `postgres`, otherwise `pg_config
  --bindir`, then `PATH`) or uses `SKATE_TEST_POSTGRES_URL`. It counts
  allocations with `peak_alloc` for a run's peak memory.
- `tests/redis.rs`: `corpus/redis/client` on a real Redis, pools, TLS
  (with a throwaway CA from `rcgen`), limits, sessions across processes,
  and a scripted listener that sends replies that a correct server never
  sends. `SKATE_TEST_REDIS_BIN` or `SKATE_TEST_REDIS_URL`.
- Without a server, the Postgres and Redis tests are skipped and **say
  so**; `SKATE_TEST_POSTGRES=required` / `SKATE_TEST_REDIS=required`
  make that a failure. The scripted-listener tests always run.
- `cargo nextest run -p skate-test --test cli`. No unit tests, fuzz
  targets, or benches.

## Invariants and gotchas

- **Every call a test makes is checked** (`LIMITS.checked`), which is
  enforced at compile time. `skate-vm`'s `checked_calls` tests the
  checks themselves.
- **Never `production` by default.** The default profile is
  `development`, so a test run without `--profile` can't use live
  services.
- **No program ever starts** under `skate test`: commands are `unresolved`,
  and a test's own handler answers a `Command`
  (`a_test_never_starts_a_program`,
  `a_test_answers_a_command_with_its_handler`).
- **Same grants as the server.** A test may open only what the profile
  grants, and tests get no extra grants. A new grant must be applied
  here too.
- **Process-wide settings**: all of the above are `skate-std` statics,
  set once for the process before anything runs.
- The snapshots are named after corpus folders: if you rename a folder
  under `corpus/test/`, its old snapshot stays with no project.

## See also

- [`skate-program`](../skate-program/README.md),
  [`skate-std`](../skate-std/README.md),
  [`skate-config`](../skate-config/README.md),
  [`skate-run`](../skate-run/README.md),
  [`skate-serve`](../skate-serve/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/test.md`, `docs/<minor>/std/test.md`,
  `docs/<minor>/guides/test-a-whole-app.md`,
  `docs/<minor>/learn/first-app/tests.md`.
