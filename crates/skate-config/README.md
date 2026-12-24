# skate-config

This crate reads `skate.toml`. It holds a project's settings, their
defaults and checks, the annotated example that `skate explain config`
prints, and the reference pages under `docs/<minor>/tools/skate-toml/`.

## What it's for

Every Skate command that uses a project reads its settings here first.
`parse` reads the file into a `Config`: `[project]` (what the program is),
the package sections (`[package]`, `[dependencies]`, `[packages]`),
`[scripts.<name>]`, and one `Profile` per deployment (how it runs). The
`development` and `production` profiles always exist, and every setting in
them has a default. A profile that the project declares
(`[profiles.qa.server]`) must set every setting itself (E0705), so that its
author decides each value.

Mistakes are diagnostics with spans in the file (E0700 to E0707, E0717,
E0718, E0722 to E0724, E0768, E0777, and others; the module comment at the
top of `src/lib.rs` lists them), so they render like any other
diagnostic and `skate check --write` can apply their safe fixes.

It is **not** responsible for:

- `skate.lock`, the package cache, and path dependencies on disk:
  [`skate-lock`](../skate-lock/README.md);
- *using* the settings: the server, runner, and tests apply them
  (`skate-serve`, `skate-run`, `skate-test`), and `skate-std` enforces
  the grants;
- finding a project's `.sk8` files and loading packages:
  [`skate-semantics`](../skate-semantics/README.md)'s `Project`.

## Place in the system

It isn't a stage of the pipeline, but every stage after parsing can need
the project's settings.

- **In:** the text of a `skate.toml`, or a path to one.
- **Out:** `Read` (`config`, `files`, `file`, `diagnostics`), with every
  default filled in; `example()`; `reference::write_reference_pages()`.
- **Depends on:** `skate-diagnostics` (diagnostics and spans),
  `skate-duration` (reading `'30s'`), `skate-log` (`Level`, re-exported).
  `toml` for parsing with spans.
- **Called by** (each depends on it in `Cargo.toml`): `skate-semantics`
  (`Project::from_config`), `skate-program`, `skate-runtime`, `skate-std`
  (grants, limits, `Cidr`), `skate-lock`, `skate-check`, `skate-lsp`,
  `skate-doc`, `skate-explain`, `skate-conformance`, `skate-init`,
  `skate-package`, `skate-build`, `skate-run`, `skate-test`, and
  `skate-serve`. So every `skate-<command>` program links it.

### How `skate.toml` flows through the tools

1. A command finds the file: `skate serve`, `test`, and `build` take a
   path (default `skate.toml`); `skate check`, `skate run`, `skate doc`,
   and the language server go through `skate-semantics`'
   `Project::find_config`. That function uses `find_claiming_config` to
   find the project whose `source` folder holds a file, and `skate init`
   does the same before it writes. `skate package` takes the nearest
   `skate.toml` above the current folder.
2. `read(path)` (or `read_text` for the copy built into a `.sk8r`)
   parses and checks it, and adds `check_source_folder` (E0777). A
   command stops on any error. `Read::refusal()` returns the two errors
   that mean this Skate can't run the project at all (`REFUSALS`: E0717,
   the wrong version; E0718, no version named).
3. The command picks a profile with `Config::profile(name)`: `production`
   by default for `skate serve` and `skate run` (`DEFAULT_PROFILE`),
   `development` for `skate test`. For a declared script, `skate run`
   calls `Profile::for_script` to apply the script's extra grants.
4. The command applies the profile. It uses
   `Profile::usable_working_directory`, and passes:
   - the grants (`destinations`, `files`, `commands`, `trusted_origins`,
     `resource_origins`) to `skate-std`;
   - `parameters` to the program;
   - `server`, `limits`, `websockets`, and `event_streams` to the
     runtime;
   - `daemon` to `skate-daemon`.
5. `skate build` embeds the file's text in the `.sk8r`. `skate serve`
   reads that copy with `read_text`, so a built program runs under the
   settings it was built with.

## Important pieces

1. **`src/schema.rs`: every setting.** Each is a `Setting { name, kind,
   default, development, doc, details }` in a `Section`. `SECTIONS` are
   the top-level tables, `PROFILE_SECTIONS` a profile's tables,
   `SCRIPT_SECTIONS` a script's. `Kind` says how a value is read
   (`Duration`, `Size`, `Workers`, `Files`, `Proxies`, and so on). The
   parser, the checks, the annotated example (`schema::example`), and the
   reference pages all read this, so they can't disagree.
2. **`src/lib.rs`: the types and the reader.**
   - The public types first: `Config`, `Script`, `Profile` and its
     parts (`ServerSettings`, `Workers`, `QueueSettings`,
     `LimitSettings`, `Limit<T>`, `WebSocketSettings`,
     `EventStreamSettings`, `DaemonSettings`, `LogRotation`,
     `FileGrants`, `Destination`, `Parameters`), `ProjectSettings`,
     `SkateVersion`.
   - `impl Profile`: `is_development`, `check_serving`,
     `working_directory`, `usable_working_directory`, `daemon_file`,
     `daemon_refusal`, `for_script`.
   - `parse` / `parse_as`, `read`, `read_text`, `find_claiming_config`,
     `check_source_folder`, `example`.
   - The private `Reader`: `top_level` → `profiles`, `read_scripts`,
     `settings` (per section, against the schema) → `value` (one value by
     its `Kind`, into a `Value`) → the cross-setting checks
     (`complete_profiles`, `distinct_daemon_files`, `rotation_needs`,
     `proxy_needs`, `blocked_clear_of_proxies`, `check_skate`) →
     `config()` and `profile(name)`, which build the public types from
     the values by path (`profiles.production.server.queue.wait`).
   - Version handling: `read_current_minor()` (from `CARGO_PKG_VERSION`,
     so a release changes only `Cargo.toml`), `SkateVersion::runs_on`,
     and `changes()`, the changes that a person must make by hand when a
     project moves to another version.
   - Helpers other crates use: `show_duration`, `show_size`,
     `parse_size`, `destination`, `host_entry`, `match_host`,
     `close_enough` (for "did you mean").
3. **`src/packages.rs`**: `[package]`, `[dependencies]`, and `[packages]`:
   `PackageSettings`, `Dependency`, `Source`, `Revision`, `Version`
   (with `compatible`), `PackagePolicy` (`minimumReleaseAge`),
   `CAPABILITIES`, `is_package_name`, `normalize_path`.
4. **`src/commands.rs`**: `[commands]`: `CommandGrants`, `CommandEntry`,
   `DEFAULT_MAXIMUM`.
5. **`src/proxies.rs`** and **`src/cidr.rs`**: `trustedProxies`,
   `forwardedHeader`, `scheme`, and `blockedCidrs`; `Cidr` is the one
   CIDR reader, used by `@skate.network` and the outbound client too.
6. **`src/reference.rs`**: `write_reference_pages()` writes one Markdown
   page per table; `list_hand_written_tables()` names the tables whose
   pages are written by hand (`package`, `dependencies`, `packages`).

## Change recipes

**Add a profile setting** (the common case):

1. Add a `Setting` to the right `Section` in `src/schema.rs`, with its
   production `default`, a `development` default if it differs, `doc`
   (plain text, lines of at most 72 characters), and `details`
   (Markdown, for the reference page). A new kind of value needs a
   `Kind` variant, its handling in `Reader::value`, and a `Value`
   variant.
2. Add the field to the public type (`ServerSettings`, `LimitSettings`,
   …) in `src/lib.rs`, and fill it in `Reader::profile`.
3. If it conflicts with another setting, add the check beside
   `rotation_needs` or `proxy_needs`, with a new diagnostic code and its
   page in `crates/skate-diagnostics/codes/`.
4. Add cases to `src/tests.rs`, each with a `// describes:` naming the
   reference entry (`"tools/skate-toml/server#workers"` style). The
   example's snapshot (`the_example_is_a_valid_file_of_defaults`) changes:
   run `make bless` and read the diff.
5. Regenerate the reference pages with `make docs` (it runs
   `skate-conformance`'s `config_pages` test with `UPDATE_GENERATED=1`),
   and review `docs/<minor>/tools/skate-toml/`.
6. Use it in the command that needs it. For the server, decide whether a
   reload may change it (`reload::fixed` or `reload::live_changes` in
   `skate-serve`; see [its README](../skate-serve/README.md)).
7. Add a `CHANGELOG.md` line.

**Add a top-level table.** Add a `Section` to `SECTIONS`, a field to
`Config`, and read it in `Reader::top_level`. If the schema describes
the table, its page is generated. Otherwise, add the table to
`list_hand_written_tables` with its keys, and write the page by hand.

**Add a package capability.** Add it to `CAPABILITIES` in
`src/packages.rs`, make `skate-semantics`'s `capabilities.rs` infer it
from the standard-library calls that need it, and cover it in
`skate-package/tests/cli.rs` (as `a_package_running_a_program_needs_commands`
does). Document it in `docs/<minor>/tools/packages.md`.

**Record a change a project must make by hand at a new version.** Add a
`Change` to `CHANGES` in `src/lib.rs`.

## Testing it

- Unit tests: `src/tests.rs` (most of them: defaults, every refusal,
  versions, fixes applied as `skate check --write` applies them),
  `src/package_tests.rs`, `src/commands_tests.rs`, `src/cidr.rs`.
  Snapshots in `src/snapshots/`: `mistakes` (the rendered diagnostics)
  and `the_example_is_a_valid_file_of_defaults`.
- `cargo nextest run -p skate-config`.
- Elsewhere: `skate-conformance`'s `tests/config_pages.rs` checks the
  committed reference pages against `write_reference_pages()`;
  `skate-explain`'s `tests/error_index.rs` checks `skate explain config`
  prints `example()`; each command's CLI tests cover how it applies a
  setting.
- No fuzz targets or benches. (`fuzz_targets/toml_build.rs` is the
  standard library's `Toml.decode`, not this crate.)

## Invariants and gotchas

- **One schema.** Describe a setting only in `src/schema.rs`. The
  example, the reference pages, and the reader come from it, and the
  conformance test fails if the committed pages differ.
- **Declared profiles get no defaults.** Only `development` and
  `production` do. A declared profile must write every setting that
  `schema::must_declare` says it needs (not lists, `[daemon]`, or
  `[commands]`). So a new required setting makes every declared profile
  in the repository incomplete (E0705) until you add the setting there.
  After you add one, search `examples/`, `corpus/`, and `docs/` for
  `[profiles.`.
- **`Reader::profile` uses `unreachable!`** for a value of the wrong
  kind. If the schema's `Kind` and the reader's `Value` don't agree, a
  valid file causes a panic.
- **Workers default to the machine's cores** (`available_parallelism`),
  so a `Profile` read on one machine differs from one read on another. A
  test must read the default back (as `skate-serve`'s `reload.rs` tests
  do), not write a number.
- **Paths:** `workingDirectory` is relative to the folder that holds
  `skate.toml` (or the `.sk8r`). The `[daemon]` files are relative to
  the working directory. Resolve them with `Profile::working_directory`
  and `Profile::daemon_file`, never by joining strings.
- **The version comes from `Cargo.toml`.** Code and tests name the
  current minor through `read_current_minor()`. If `tools/release.sh`
  finds a written version that it can't update, it stops.

## See also

- [`skate-lock`](../skate-lock/README.md),
  [`skate-package`](../skate-package/README.md),
  [`skate-serve`](../skate-serve/README.md),
  [`skate-run`](../skate-run/README.md),
  [`skate-test`](../skate-test/README.md),
  [`skate-semantics`](../skate-semantics/README.md),
  [`skate-diagnostics`](../skate-diagnostics/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/skate-toml.md` and the generated pages in
  `docs/<minor>/tools/skate-toml/`; `docs/<minor>/tools/profiles.md`,
  `docs/<minor>/tools/permissions.md`, `docs/<minor>/tools/packages.md`.
