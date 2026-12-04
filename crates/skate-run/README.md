# skate-run

The `skate run` program: runs a file's `main` once, as a script.

## What it's for

`skate run <script> [arguments…]` names the script one of three ways:

- by **path** (anything with a `/` or ending in `.sk8`, read from the
  shell's folder): run in the project whose `source` folder holds it, or
  on its own if no project claims it;
- by **name** under `[scripts]` in the nearest `skate.toml` (this folder
  or one above it);
- as **`app.sk8r <name>`**, a script built into a program by
  `skate build`.

The script is compiled, its command line is read against `main`'s
parameters (`<script> --help` describes them), its top-level constants
are computed, and only then is `main` called. Nothing runs until the
whole line has been read. A file can also run itself with the shebang
`#!/usr/bin/env skate-run`.

Exit status: 0 when `main` succeeds; 1 when it didn't compile, a
top-level value failed, `main` returned a failure, or the run panicked
or hit its memory limit; 2 when the command line was wrong and nothing
ran; the signal's status for SIGINT and SIGTERM (130, 143). A
`ScriptExit` from `@skate.errors` ends it with the status the script
chose (1 or 3 to 125) and only its words. A reader of standard output
that has gone ends it quietly, by SIGPIPE.

It is **not** responsible for compiling a script or reading its command
line: that's [`skate-program`](../skate-program/README.md)'s
`compile_script` and its `script` module (`read`, `decode`, `help`,
`complete`). Running the server is
[`skate-serve`](../skate-serve/README.md)'s, and the background
machinery is [`skate-daemon`](../skate-daemon/README.md)'s.

## Place in the system

- **In:** the script and its words; `--profile` (default `production`);
  `-d` with `--log` and `--pid-file`, or the script's
  `[scripts.<name>.daemon]`.
- **Out:** whatever the script writes. Standard output is the script's;
  everything `skate run` says (diagnostics, a failure's report, the log)
  goes to standard error, in either `--format`.
- **Depends on:**
  - `skate-cli`: common flags, `Output`, exit codes, rendering.
  - `skate-config`: `skate.toml`, the profile, `Profile::for_script`.
  - `skate-daemon`: `-d`.
  - `skate-diagnostics`: reporting.
  - `skate-log`: the run's log and its `Reference`.
  - `skate-program`: compiling, the command line, loading, running.
  - `skate-semantics`: `Project::find_config`,
    `Project::find_nearest_config`, `Project::from_settings`.
  - `skate-std`: the natives, and the grants and settings it reads.
  - `skate-vm`: `Limits`, `Trap`, `skate_vm::interrupt`.
  - `signal-hook` for the signal thread.
- **Called by:** the `skate` dispatcher, as `skate run …`, and a shebang
  line naming `skate-run`. No crate depends on it.

### How `skate.toml` flows through it

1. `from_source` finds the project: for a path, the one that claims the
   file (`Project::find_config`), which may be further up than the
   nearest `skate.toml`; for a name, the nearest `skate.toml`. A file no
   project claims goes to `standalone`: the built-in profiles, no grants,
   and a refusal to open a file that says how to give it a project
   (`unclaimed`). A `.sk8r` uses the `skate.toml` built into it.
2. `run` picks the profile and, for a declared script (by name, or by a
   path that is a declared script's file), widens it with
   `Profile::for_script`: the script's `[scripts.<name>.files]`,
   `network` and `commands` on top of the program's.
3. `execute` resolves the working directory, hands the grants and
   settings to `skate-std` (`set_destinations`, `set_files`,
   `Commands::resolve` + `set_commands`, `set_profile`,
   `allow_limits`, the timer, WebSocket, event stream and channel
   settings), and checks `[limits] shared` as one worker's copy.

## Important pieces

1. **`src/main.rs`**
   - `Args`: `trailing_var_arg` so everything after the script is the
     script's.
   - `run`: splits the script from its words, finds it (`from_source` or
     `built`), reads the command line (`script::read`), handles `--help`,
     picks the profile, and calls `execute`.
   - `from_source`, `standalone`, `unclaimed`, `built`: the three ways to
     name a script, and their refusals (`unknown_name`, `no_script`, a
     `.test.sk8` refused).
   - `background`: where `-d`'s files come from, the flags (`Named::Shell`,
     relative to the shell) or the table (`Named::Table`, relative to the
     working directory), never both for one file.
   - `execute`: applies the profile, decodes the arguments into `main`'s
     types on a loading VM, forks for `-d`, starts the signal thread,
     loads (`load_compiled_logging`), then calls `main` with
     `script::complete` and reports how it ended.
   - `stopped`, `json_failure`, `waited`, `elapsed`: reporting a trap, and
     the background's start and last line.
   - `watch_signals` and `end_by_signal`: the first SIGINT or SIGTERM
     interrupts the VM at its next step (as a time limit would) and stops
     the programs it started; the second kills them and ends the process
     as the signal would. SIGUSR1 reopens the log in the background.
2. **`src/chosen.rs`**: `Chosen`, a `ScriptExit` read out of a failure
   before the run ends, with `allowed` (the statuses a script may pick)
   and `refusal`.

## Change recipes

**Change how arguments become `main`'s parameters.** That's
`skate-program`'s `script` module, and `corpus/features/scripts` for the
checks on a script's file. Pin the command-line behaviour here in
`tests/cli.rs` (`the_command_line_fills_mains_parameters`,
`a_command_line_that_doesnt_fit_runs_nothing`), and update
`docs/<minor>/tools/run.md`.

**Add a `[scripts.<name>]` setting.** Add it to `skate-config`'s
`SCRIPT_SECTIONS` and `Script`, apply it in `Profile::for_script` (or in
`background`, for a daemon file), and cover it in `tests/cli.rs`
(`a_declared_script_has_its_name_its_grants_and_the_profiles_directory`
is the model). The reference page `docs/<minor>/tools/skate-toml/scripts.md`
is generated (`make docs`).

**Add an exit status or change one.** Statuses are documented in the
module comment of `src/main.rs`, `docs/<minor>/tools/run.md`, and for
`ScriptExit` in `Chosen::allowed`; change all three, and the cases in
`tests/cli.rs` that assert them.

**Apply a new process-wide setting.** Set it in `execute` beside the
others, as `skate-serve` and `skate-test` do in their own entry points:
the three must agree, or code shared between a request, a test and a
script behaves differently.

## Testing it

- `tests/cli.rs`: the binary end to end: naming, the command line, every
  exit status, standard output and error, grants, working directory,
  limits (`a_script_has_the_memory_limit_and_no_time_limit`), signals
  (`a_signal_stops_the_run_and_rolls_back`), SIGPIPE, `.sk8r` scripts,
  the shebang, projects that do and don't claim the file, and `-d`
  (`a_script_in_the_background_logs_its_output_and_how_it_ended`,
  `a_held_pid_file_refuses_a_second_launch`).
- `tests/commands.rs`: `@skate.command`'s `Command` under `skate run`,
  against small shell scripts: arguments, input, environment, output,
  status, and that a program ends with the run.
- `corpus/features/scripts`: the checks on a script's file, at every
  stage of the pipeline.
- `cargo nextest run -p skate-run`. Both targets are Unix-only in
  practice (`std::os::unix`). No unit tests, snapshots, fuzz targets or
  benches.

## Invariants and gotchas

- **No time limit.** A script runs under the profile's memory limit,
  starting at its `default`, and no time limit: a migration stopped
  half-way is worse than a slow one. `setLimits` may still raise memory
  to the profile's `maximum`.
- **Fork before any thread.** `-d` forks after compiling and decoding the
  arguments and before `watch_signals` starts its thread or the program
  loads; keep new threads after the fork.
- **Standard output is the script's.** Never write `skate run`'s own
  messages there, in either format.
- **Arguments are read before anything runs**, on a VM made only for
  decoding: a wrong command line exits 2 with no side effects.
- **Process-wide settings.** Grants and limits are set in `skate-std`
  statics for the whole process, as `skate-serve` does at startup.
- **A script is one worker.** `[limits] shared` is checked against a
  copy of the profile with `workers = 1`.
- A first signal stops the run *at its next step*; a native call that's
  running finishes first. The second signal doesn't wait.

## See also

- [`skate-program`](../skate-program/README.md),
  [`skate-daemon`](../skate-daemon/README.md),
  [`skate-config`](../skate-config/README.md),
  [`skate-serve`](../skate-serve/README.md),
  [`skate-test`](../skate-test/README.md),
  [`skate-build`](../skate-build/README.md).
- [The crates overview](../README.md).
- `docs/<minor>/tools/run.md`, `docs/<minor>/tools/grants.md#scripts`,
  `docs/<minor>/std/command.md`, and the generated
  `docs/<minor>/tools/skate-toml/scripts.md`.
