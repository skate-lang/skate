# skate run

```sk8
#!/usr/bin/env skate-run
import @skate.io [print];

/// Counts down from `start`, `step` at a time.
///
/// With `quiet`, prints only the last number.
export constant main = (start: integer, step: integer = 1, quiet: boolean = false): void => {
    mutable left = start;
    while (left > 0) {
        if (quiet == false) {
            print(`{left}`);
        }
        left -= step;
    }
    print('done');
};
```

- **A script is a file that exports `main`**, and its top level holds declarations only, as every file but a test's does: importing a script runs nothing, so a test imports it and calls `main` with values. `skate run` compiles the file and what it imports, reads the command line against `main`'s parameters, computes the top-level constants, then calls `main`. **Everything is compiled and every argument read before anything runs.** No new extension: `.sk8`.
- **`skate run <script> --help`** prints the usage, built from the signature and `main`'s `///` comment, and runs nothing, not even the top-level constants. **A command line that doesn't fit `main`** (a missing argument, an unknown option, a word that isn't its parameter's type) is refused with what's wrong, the usage line and "Nothing was run.", exit status 2.
- **`skate run <script> [arguments…]` names the script by its form, never by what's on disk:** a path when it contains `/` or ends in `.sk8`, relative to the shell's directory, and otherwise a name from `[scripts]` in the nearest `skate.toml`, looked up from the shell's directory upward whatever its `source` holds ([*Which project a file belongs to*](skate-toml.md#which-project)). **The project is the one whose `source` holds the script's file**, which may be further up than the nearest `skate.toml`; a file no project claims, with no `skate.toml` above it or outside every project's `source`, runs on its own, a program of one file under the built-in profiles, with no grants (it can open no file and connect nowhere) and none of a project's files to import. A test file is `skate test`'s, and is refused.
- **`[scripts.<name>] entrypoint = 'scripts/prune.sk8'`** declares a script (relative to `[project] source`; a name holds no `.` or `/`). Declaring one is optional, and gives it three things: a short name, `skate run prune …`; **grants of its own**, `[scripts.<name>.files] read`/`write` and `[scripts.<name>.network] destinations`, added to the program's for that script only; and **a place in the build**: the entrypoint and every declared script are the roots of a `.sk8r` ([`skate build`](build.md)). **A script that isn't declared still runs from a checkout**, by its path, with the program's grants, and isn't built. `skate check` reports a declared script whose file isn't there (E0737) or exports no `main` (E0738). Where scripts live is a convention: anywhere under the source root, `src/scripts/` by habit.
- **Against a build, by name only: `skate run app.sk8r prune`**, under the `skate.toml` built into it and its profiles, with relative paths from the folder holding the `.sk8r` unless the profile's `workingDirectory` says otherwise. **`skate check app.sk8r`** lists the scripts it holds, each with its usage line (`scripts` in the JSON).
- **`main` returns `void`, or `Result<void, Error>`** when it can fail; ending without a `return` is success. A script's `main` that returns anything else is refused (E0739), for a file declared under `[scripts]`, one starting with `#!`, or the one given to `skate run`. There's no `exit()`: a script ends by returning from `main`.
- **Exit status: 0** when `main` succeeds; **1** when the script didn't compile, a top-level value failed, `main` returned a failure, or the script panicked or met its memory limit; **2** when the command line was wrong and nothing ran; and **by the signal** for SIGINT and SIGTERM (130 and 143 to a shell). With `--format json`, a failure is written as a JSON document on standard error, with `"stage": "check" | "load" | "run"`, so a deploy script can tell whether anything ran.
- **A script logs in the server's format, with one reference each time it runs**, made as it starts and written on every entry, the runtime's included, at the profile's `log.minimum_level`. **The failure report is an `error` entry**, always in full under every profile (its reader is the operator, not a visitor): the failure, the path it passed through (`failed at …`, `passed on at …`) and a help line, each on a line carrying the entry's prefix; a panic's entry adds its stack. **Standard output is flushed before the report**, so what the script printed comes first. `log` writes to standard error, as in the server: results go to standard output and everything else to standard error, so `skate run export > rows.csv` writes only the rows.
- **The working directory is the profile's `workingDirectory`**, as for `skate serve` and `skate test`: a migration opens the database the server opens, wherever it's started from. The shell's directory resolves only the script's path on the command line, so a relative path given as an argument is read from the working directory.
- **`--profile <name>`, `production` by default**; the profile's parameters, the environment, `[files]` and `[network]` apply as for `skate serve`, nothing relaxed. **There's no time limit** (a migration stopped half-way is worse than a slow one: use `timeout 10m skate run …`, or Ctrl-C); the profile's `limits.memory` applies to the script, and its message names the setting, and `limits.shared` to the top-level values. Limits of a script's own are **(later)**.
- **SIGINT or SIGTERM stops the script at its next step**, as a time limit stops a request: its connections are released, a transaction left open is rolled back, standard output is flushed, one `interrupted` line is logged, and the process ends by that signal. A second signal ends it at once. **`defer` doesn't run on such a stop**, as on a panic: the rollback is what keeps the data safe.
- **A timer set or a channel subscribed to by a script is dropped when the script ends**, and logged: a script ends when `main` returns, and nothing waits for them (`1 timer that hadn't fired was dropped (reminder:17)`). If it ends, it's a script; if it waits, it's `skate serve` on an `Application`.
- **The app's handles come by import**, `import index [app];` then `app.context.db`, which computes the entrypoint's top-level constants (handles connect only when used) and never calls `onStart` or `onRequest`. The streams come from [`@skate.io`](../std/io.md).
- **`skate run -d <script> [arguments…]` runs a script in the background**, with `skate serve -d`'s machinery: it leaves the terminal, and **returns once the script is ready**, compiled, its arguments read and its top-level values computed, with `main` about to be called, saying `started backfill in the background: process 48213, logging to /var/log/guestbook/backfill.log`. Anything that fails before then (a bad argument, a top-level value that stops) is reported in the terminal, and nothing is left running. **Where its files go:** a declared script may name them in its table, `[scripts.backfill.daemon] logFile = 'backfill.log'` and `pidFile = 'backfill.pid'`, relative to the profile's `workingDirectory`; otherwise **`--log <file>`** (required with `-d`) and **`--pid-file <file>`** (optional) name them, from the shell's directory. **One source for each file:** a flag for a file the table names is refused, naming the table's line, and `--log` or `--pid-file` without `-d` is refused too. A `pidFile` is held locked while the script runs, so a second launch is refused, naming the first's process id (a launch per set of arguments names its own files with the flags), and removed when it ends. Standard output and error both go to the log, which starts with a line saying the script started and **ends with how it ended**: `src/scripts/backfill.sk8 ended: ok after 14m 02s`, or the failure's entry. SIGUSR1 opens the log file again, after it was rotated away. **There's no `stop`, `status`, `reload` or rotation for a script**: stop one with `kill` (SIGTERM stops it at its next step, as above), and leave scheduling and restarts to systemd or cron. **If it ends, it's `skate run`; if it waits, it's `skate serve`**: a worker that waits for work for ever is an `Application` with no `onRequest`. A systemd unit for a nightly job, with a timer of the same name to start it:

  ```
  [Unit]
  Description=Guestbook backfill

  [Service]
  Type=oneshot
  User=guestbook
  WorkingDirectory=/srv/guestbook
  ExecStart=/usr/local/bin/skate run /srv/guestbook/guestbook.sk8r backfill --batch 500
  ```

- **`#!` as a file's first two bytes starts a comment to the end of the line**, read by the system and not by Skate, so an executable file runs as `./prune.sk8 …`. Nothing may come before it, not even a byte-order mark; a `//!` file comment follows it, and `#` anywhere else is still refused (E0013). **A file starting with `#!` exports `main`** (E0024 otherwise). The line is `#!/usr/bin/env skate-run`: `skate-run` is the program `skate run` runs, installed beside `skate`. A shebang run uses `production`; another profile is written joined, `#!/usr/local/bin/skate-run --profile=development`.

## Options {#options}

- **`main`'s parameters are the command line.** A parameter without a default is **positional**, in order; one with a default is an **option**, `--name value` or `--name=value`, and left out takes its default (computed when the script runs, from the parameters before it, as a call computes it). A `boolean` is a flag (`--quiet`; `--quiet=false` too); an array repeats (`--tag a --tag b`); a last `string[]` with no default takes the words left over; `--` ends the options. **An option is spelt as the parameter is**, `--dryRun`: `--dry-run` is refused, naming `--dryRun`. No short options, bundling or abbreviations. Options before the script are `skate run`'s, everything after it the script's.
- **A parameter's type is one a form field takes**, read by the same decoder: `string`, the integer types, `float`, `decimal`, `boolean`, a union of literals (`'list' | 'remove'`, which makes subcommands), `Timestamp`, any of them `| null`, or a list of one of them. Anything else is refused (E0736), when a script's file is checked (one declared under `[scripts]` or starting with `#!`) and by `skate run` for the file it's given, and so are a `Secret` (arguments show in `ps` and the shell's history: read it from the environment instead) and a parameter named `help`.
