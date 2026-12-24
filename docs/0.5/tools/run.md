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

- **A script is a file that exports `main`.** Its top level holds only declarations, as in every file but a test's. Importing a script runs nothing, so a test can import it and call `main` with values. A script needs no new extension: it's a `.sk8` file.
- **`skate run` does these steps in order:**
  1. It compiles the file and what the file imports.
  2. It reads the command line against `main`'s parameters.
  3. It computes the top-level constants.
  4. It calls `main`.

  **Everything is compiled and every argument read before anything runs.**
- **`skate run <script> --help`** prints the usage, built from the signature and `main`'s `///` comment. It runs nothing, not even the top-level constants. **If a command line doesn't fit `main`** (a missing argument, an unknown option, a word that isn't its parameter's type), it's refused with exit status 2. The error says what's wrong, and gives the usage line and "Nothing was run."
- **`skate run <script> [arguments…]` names the script by its form, never by what's on disk.** If the word contains `/` or ends in `.sk8`, it's a path, relative to the shell's directory. Otherwise, it's a name from `[scripts]` in the nearest `skate.toml`. Skate looks for that file from the shell's directory upward, whatever its `source` holds ([*Which project a file belongs to*](skate-toml.md#which-project)). A test file is `skate test`'s, and is refused.
- **The script's project is the one whose `source` holds its file**, which may be further up than the nearest `skate.toml`.
- **A file that no project claims runs on its own.** Either there's no `skate.toml` above it, or it's outside every project's `source`. It's then a program of one file under the built-in profiles. It has no permissions, so it can open no file and connect nowhere, and it can import none of a project's files.

  If it tries to open a file or reach a destination, the error says this and gives the way to allow it. Move the script into a project's source folder: the error names the source folder of the nearest `skate.toml` above the script, if there is one. Then list the file in that project's `[files]`, or the destination in its `[network] destinations`.
- **`[scripts.<name>] entrypoint = 'scripts/prune.sk8'` declares a script.** The path is relative to `[project] source`, and a name holds no `.` or `/`. Declaring a script is optional, and gives it three things:
  - **A short name**: `skate run prune …`.
  - **Permissions of its own**: `[scripts.<name>.files] read`/`write` and `[scripts.<name>.network] destinations` add to the program's permissions, for that script only, from `main` on. Its top level needs none, because every command that loads the project computes it with the program's permissions ([*A script's permissions*](permissions.md#scripts)).
  - **A place in the build**: the entrypoint and every declared script are the roots of a `.sk8r` ([`skate build`](build.md)).

  **A script that isn't declared still runs from a checkout**, by its path, with the program's permissions, but `skate build` leaves it out. `skate check` reports a declared script whose file isn't there (E0737) or exports no `main` (E0738). A script can be anywhere under the source root. By convention, it's in `src/scripts/`.
- **To run a script from a build, use its name: `skate run app.sk8r prune`.** A path doesn't work there. The script runs under the `skate.toml` built into the `.sk8r` and its profiles. Relative paths start at the folder that holds the `.sk8r`, unless the profile's `workingDirectory` says otherwise. **`skate check app.sk8r`** lists the scripts that the build holds, each with its usage line (`scripts` in the JSON).
- **`main` returns `void`, or `Result<void, Error>`** when it can fail. If it ends without a `return`, that's success. If a script's `main` returns anything else, it's refused (E0739). This applies to a file declared under `[scripts]`, a file that starts with `#!`, and the file given to `skate run`. There's no `exit()`: a script ends when it returns from `main`. To end with a status that you choose, fail with a `ScriptExit` (below).
- **The exit status** says how the script ended:
  - **0**: `main` succeeded.
  - **1**: the script didn't compile, a top-level constant failed, `main` returned a failure, or the script panicked or met its memory limit. If a top-level check refused the program ([`refuse`](../std/diagnostics.md#refuse)), the error shows the lines it's about.
  - **2**: the command line was wrong, and nothing ran.
  - **By the signal**, for SIGINT and SIGTERM (130 and 143 to a shell).

  With `--format json`, a failure is written as a JSON document on standard error, with `"stage": "check" | "load" | "run"`, so a deploy script can tell whether anything ran.
- **A script chooses its own exit status by failing with a [`ScriptExit`](../std/errors.md#ScriptExit)** from `@skate.errors`: `fail ScriptExit({ status: 1, reason: '3 names are retired' });`. It can do this in `main`, or in anything that `main` calls, if the failure is passed on with `try`.

  `skate run` then exits with `status`, and writes `reason` to standard error as it is, followed by a newline (an empty `reason` writes nothing). It writes nothing else, under either format: no `error` entry, no path that the failure passed through, and no help line. The script chose to end this way, and has already given its message.

  `status` must be 1, or 3 to 125. 0 is success, 2 is a wrong command line, and 126 and up are the shell's and the signals'. A `ScriptExit` with another status is a failure like any other, reported in full with status 1, and its help line says why. Under `skate test` and in the server, a `ScriptExit` is an error like any other.
- **A script logs in the server's format, with one reference each time it runs.** Skate makes the reference as the script starts, and writes it on every entry, including the runtime's. The profile's `log.minimum_level` applies. `log` writes to standard error, as in the server. Results go to standard output and everything else to standard error, so `skate run export > rows.csv` writes only the rows.
- **The failure report is an `error` entry**, always in full under every profile, because its reader is the operator and not a visitor. It has the failure, the path it passed through (`failed at …`, `passed on at …`), and a help line. Each is on a line with the entry's prefix. A panic's entry adds its stack. **Standard output is flushed before the report**, so what the script printed comes first.
- **The working directory is the profile's `workingDirectory`**, as for `skate serve` and `skate test`. A migration therefore opens the database that the server opens, wherever you start it from. The shell's directory is used only to find the script's path on the command line. If you give a relative path as an argument, it starts at the working directory.
- **`--profile <name>` chooses the profile, `production` by default.** The profile's parameters, the environment, `[files]`, and `[network]` apply as for `skate serve`, with nothing relaxed.
- **A script has no time limit**, because a migration stopped half-way is worse than a slow one. To set one, use `timeout 10m skate run …`; to stop the script yourself, use Ctrl-C.
- **The profile's memory limits apply.** `limits.memory` applies to the script, from its `default`, and its message names the setting. `limits.shared` applies to the top-level constants. A script can change its own limits with [`setLimits`](../std/process.md#setLimits), up to the profile's `maximum`, as a request can. If it asks for a `time`, it gets a time limit that it otherwise doesn't have. Limits of a script's own in `skate.toml` are **(later)**.
- **SIGINT or SIGTERM stops the script at its next step**, as a time limit stops a request. Skate releases the script's connections, rolls back a transaction left open, flushes standard output, and logs one `interrupted` line. The process then ends by that signal. A second signal ends it at once. **`defer` doesn't run on such a stop**, as on a panic: the rollback is what keeps the data safe.
- **When a script ends, Skate drops any timer it set and any channel it subscribed to**, and logs this (`1 timer that hadn't fired was dropped (reminder:17)`). A script ends when `main` returns, and nothing waits for them. If a program ends, make it a script. If it waits, use `skate serve` on an `Application`.
- **To use the app's handles, import the app**: `import index [app];` then `app.context.db`. This computes the entrypoint's top-level constants (handles connect only when used), and never calls `onStart` or `onRequest`. The streams come from [`@skate.io`](../std/io.md).
- **`skate run -d <script> [arguments…]` runs a script in the background**, in the same way as `skate serve -d`. The script leaves the terminal, and **the command returns once the script is ready**: compiled, its arguments read, and its top-level constants computed, with `main` about to be called. The command then says `started backfill in the background: process 48213, logging to /var/log/guestbook/backfill.log`. If anything fails before then (a bad argument, a top-level constant that stops), the command reports it in the terminal, and leaves nothing running.

  **Name the script's files in one of two ways:**
  - A declared script may name them in its table, `[scripts.backfill.daemon] logFile = 'backfill.log'` and `pidFile = 'backfill.pid'`, relative to the profile's `workingDirectory`.
  - Otherwise, use **`--log <file>`** (required with `-d`) and **`--pid-file <file>`** (optional), relative to the shell's directory.

  **Each file has one source.** If the table names a file, a flag for that file is refused, and the error names the table's line. `--log` or `--pid-file` without `-d` is refused too.

  **The `pidFile`** is locked while the script runs, and removed when it ends. A second launch is therefore refused, and the error names the first one's process id. To launch the script once per set of arguments, give each launch its own files with the flags.

  **The log** gets both standard output and standard error. It starts with a line that says the script started, and **ends with how it ended**: `src/scripts/backfill.sk8 ended: ok after 14m 02s`, or the failure's entry. After log rotation moves the file away, SIGUSR1 opens the log file again.

  **There's no `stop`, `status`, `reload`, or rotation for a script.** To stop one, use `kill` (SIGTERM stops it at its next step, as above). Leave scheduling and restarts to systemd or cron. **If it ends, it's `skate run`; if it waits, it's `skate serve`**: a worker that waits for work for ever is an `Application` with no `onRequest`.

  This is a systemd unit for a nightly job. A timer of the same name starts it:

  ```
  [Unit]
  Description=Guestbook backfill

  [Service]
  Type=oneshot
  User=guestbook
  WorkingDirectory=/srv/guestbook
  ExecStart=/usr/local/bin/skate run /srv/guestbook/guestbook.sk8r backfill --batch 500
  ```

- **`#!` as a file's first two bytes starts a comment to the end of the line.** The system reads it, and Skate doesn't, so you can run an executable file as `./prune.sk8 …`. Nothing may come before it, not even a byte-order mark. A `//!` file comment follows it. `#` anywhere else is still refused (E0013).

  **A file that starts with `#!` must export `main`** (E0024 otherwise). The line is `#!/usr/bin/env skate-run`: `skate-run` is the program that `skate run` runs, installed beside `skate`. A script run this way uses `production`. To use another profile, write it joined: `#!/usr/local/bin/skate-run --profile=development`.

## Options {#options}

- **`main`'s parameters are the command line:**
  - A parameter without a default is **positional**, in order.
  - A parameter with a default is an **option**, `--name value` or `--name=value`. If you leave it out, it takes its default. Skate computes the default when the script runs, from the parameters before it, as a call does.
  - A `boolean` is a flag (`--quiet`; `--quiet=false` too).
  - An array repeats (`--tag a --tag b`).
  - A last `string[]` with no default takes the remaining arguments.
  - `--` ends the options.
- **An option is spelt as the parameter is**, `--dryRun`. `--dry-run` is refused, and the error names `--dryRun`. There are no short options, bundling, or abbreviations. Options before the script are `skate run`'s, and everything after it is the script's.
- **A parameter's type is one that a form field takes**, read by the same decoder: `string`, the integer types, `float`, `decimal`, `boolean`, a union of literals (`'list' | 'remove'`, which makes subcommands), `Timestamp`, any of them `| null`, or a list of one of them.
- **Any other type is refused** (E0736). So is a `Secret`, because arguments show in `ps` and in the shell's history: read it from the environment instead. A parameter named `help` is refused too. `skate check` finds these when it checks a script's file (one declared under `[scripts]` or one that starts with `#!`), and `skate run` finds them in the file it's given.
