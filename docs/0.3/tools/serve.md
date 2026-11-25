# skate serve

- **`skate serve [--profile <name>] [path/to/skate.toml]`.** The source root defaults to `src/` next to `skate.toml`, and the entrypoint to `index.sk8` there. **Only the files the entrypoint reaches are compiled**: its imports, and theirs, followed file by file into packages too. They're compiled at startup, the top-level values are computed, and the application's `onStart` runs; the server refuses to start if any of them fails, showing why. **A file nothing imports isn't part of the program**, so an error in it doesn't stop the server; `skate check` checks every file, and reports it (with N0200 saying nothing imports it). Test files are never imported, so a server never loads them.
- **`skate serve -d` runs the server in the background**, as an option: the foreground stays the default, and is what a supervisor wants. It needs two files named in the profile, `[profiles.production.daemon] pidFile = '/run/guestbook/guestbook.pid'` and `logFile = '/var/log/guestbook/guestbook.log'`, each absolute or relative to the profile's `workingDirectory`. They're optional in every profile, a declared one too; `-d` without them is refused with the lines to add (E0722). `skate serve -d` reads `skate.toml`, compiles the project and binds the address (so a busy one is reported in the terminal), then forks: the server leaves the terminal, changes to the working directory, and sends its standard output and error (the log, a panic, anything printed early) to `logFile`, adding to the end of a file it makes readable by its owner and group only; then it computes the top-level values, runs the application's `onStart` and starts serving. **The command returns only once the server is serving**, so a deploy script's next line can send it a request; a server that can't start (a compile error, a busy address, a top-level value or an `onStart` that fails) is reported as the foreground reports it, the command fails, and nothing is left running. **The pid file is written whenever the profile names one**, in the foreground too, and locked (`flock`) for as long as the server runs: a second server with the same file refuses, naming the first's process id; a file nobody holds was left by a server that stopped without removing it, and is replaced; the server removes it when it stops. Unix only: elsewhere, `-d` and the commands of [Reloading and stopping](reloading.md) refuse.

  - **Restarting after a crash is a supervisor's job, not the daemon's.** Under systemd, run the server in the foreground: systemd restarts it, sends SIGTERM to stop it and SIGHUP to reload it (`systemctl reload guestbook`), and keeps its log from standard error (`journalctl -u guestbook`):

    ```
    [Unit]
    Description=Guestbook
    After=network.target

    [Service]
    User=guestbook
    ExecStart=/usr/local/bin/skate serve /srv/guestbook/guestbook.sk8r
    ExecReload=/bin/kill -HUP $MAINPID
    Restart=on-failure
    # Longer than the profile's shutdown_timeout, so requests can finish.
    TimeoutStopSec=40

    [Install]
    WantedBy=multi-user.target
    ```

## Development {#development}

- **Production by default; `--profile development` opts in** to development behaviour (`--dev`, its old spelling, is refused with that fix). SIGHUP and `skate serve reload` reload the program and `skate.toml` under any profile (see [*Reloading*](reloading.md)).
- **Development mode: the server watches the project and rebuilds on every change.** Under the built-in `development` profile, and only there (no setting, no flag; production never watches), `skate serve` watches `skate.toml`, the folders under the source root (a new file is part of the program as soon as something the entrypoint reaches imports it, so a new import needs no restart, and a save to a file nothing imports rebuilds nothing), every file `embedFile` names and every message catalog `addMessages` reads, **every folder `embedFolder` names, with the folders below it** (a file added, edited or removed anywhere under it rebuilds, and so does a new name starting with `.`, which the build refuses), and **every pattern they were found by**: an `embedFile` pattern (`assets/app.*.css`) and an `addMessages('i18n/site')` prefix (as `i18n/site.*.mf2`) are watched for what they match, not only the file the last build read, so a frontend build's new hashed file, or a catalog added for a new language, is picked up with no restart. A build that fails keeps the last one's patterns, so when a new hashed file arrives beside the old, the error page shows the several-matches error (E0767) until the old one is removed, which rebuilds. All of it is watched in the foreground and with `-d` alike, and says so as it starts (`watching 12 files for changes`). A `.sk8r` has no source to watch, and the server says that instead. Once the files have been quiet for 150 ms the server compares what they hold with what the last build read, and if anything differs reloads exactly as SIGHUP does ([*Reloading*](reloading.md)): compiled off the request path, running requests finish on the old version, WebSockets closed with 1012, a setting read only at start refused. A burst of saves is one rebuild, a save that changes nothing none, and an editor that saves by writing a temporary file and renaming it, or by deleting the file and writing it again, is seen all the same. The set is worked out again after each build, so a newly embedded file is watched and one no longer embedded isn't. A rebuild logs one line, what changed and how long it took:

    ```
    reloaded in 84ms after src/index.sk8 changed: version 2 (code 4e1f09a2c7b3) serves new requests
    ```

  **While the latest build fails, every request gets the error page**, whatever its path, until a later save fixes it: for a browser (an `Accept` naming `text/html`) a page showing the diagnostics as `skate check` prints them, for anything else JSON in `skate check --format json`'s shape with `error`, `problem` and `request` beside `diagnostics`, both with status 500. A failure the checker didn't find (a top-level value that stops) shows its trace instead. A `skate.toml` change to a setting read only at start gets a page titled *Restart the server* naming each setting (`server.workers: 2 → 3`, and as `restart` in the JSON); changing it back serves again. The log says it once (`rebuild failed after src/index.sk8 changed, so every request gets the error page until a save fixes it: the project has errors`, the errors on the lines after it). The page doesn't refresh itself: load it again after saving. A project with errors as the server starts still refuses to start.
