# skate serve

- **`skate serve [--profile <name>] [path/to/skate.toml]` runs a project's server.** **Write the project as a path.** Skate tells a path by its form, as [`skate run`](run.md) tells a script, never by what's on disk: it has a `/`, starts with `.`, or ends in `.toml`, `.sk8r`, or `.sk8` (`./guestbook`, `skate.toml`, `app.sk8r`). A bare word (`skate serve guestbook`) is refused, with the fix `skate serve ./guestbook`. A word can then later name one of several apps in a project, without changing what a command line means.
- **The source root** is `src/` next to `skate.toml` by default, and the entrypoint is `index.sk8` there.
- **Only the files that the entrypoint reaches are compiled**: the files it imports, and the files those import in turn, file by file, into packages too. **A file that nothing imports isn't part of the program**, so an error in it doesn't stop the server. `skate check` checks every file and reports the error (with N0200, which says that nothing imports the file). Nothing imports a test file, so a server never loads one.
- **At startup, the server** compiles those files, computes the top-level constants, and runs the application's `onStart`. If any of these fails, the server refuses to start and shows why. If a check refuses the program as it loads, the server shows it as `skate check` shows an error, with the lines it's about, both in a top-level constant and in `onStart`. Examples are a route table's `finish()` that finds two routes that conflict (E0692), and a library's own startup check ([`refuse`](../std/diagnostics.md#refuse)).
- **`skate serve -d` runs the server in the background.** It's an option: the foreground is the default, and is what a supervisor needs.

  **It needs two files named in the profile**, `[profiles.production.daemon] pidFile = '/run/guestbook/guestbook.pid'` and `logFile = '/var/log/guestbook/guestbook.log'`. Each is absolute, or relative to the profile's `workingDirectory`. They're optional in every profile, including one you declare, but `-d` without them is refused, with the lines to add (E0722).

  **`skate serve -d` does these steps in order:**
  1. It reads `skate.toml`, compiles the project, and binds the address, so it can report a busy address in the terminal.
  2. It forks. The server leaves the terminal and changes to the working directory.
  3. The server sends its standard output and error (the log, a panic, anything printed early) to `logFile`. It adds to the end of the file. If it makes the file, only the file's owner and group can read it.
  4. The server computes the top-level constants, runs the application's `onStart`, and starts serving.

  **The command returns only once the server is serving**, so a deploy script's next line can send it a request. If the server can't start (a compile error, a busy address, a top-level constant or an `onStart` that fails), the command reports it as the foreground does, fails, and leaves nothing running.

  **The server writes the pid file whenever the profile names one**, in the foreground too. It keeps the file locked (`flock`) for as long as it runs, and removes it when it stops. A second server with the same file refuses to start, and names the first one's process id. If nobody holds the file's lock, a server stopped without removing the file, so the new server replaces it.

  This works on Unix only. Elsewhere, `-d` and the commands of [Reloading and stopping](reloading.md) refuse to run.

  - **To restart after a crash, use a supervisor, not the daemon.** Under systemd, run the server in the foreground. systemd restarts it, sends SIGTERM to stop it and SIGHUP to reload it (`systemctl reload guestbook`), and keeps its log from standard error (`journalctl -u guestbook`):

    ```
    [Unit]
    Description=Guestbook
    After=network.target

    [Service]
    User=guestbook
    ExecStart=/usr/local/bin/skate serve /srv/guestbook/guestbook.sk8r
    ExecReload=/bin/kill -HUP $MAINPID
    Restart=on-failure
    # Longer than the profile's shutdownTimeout, so requests can finish.
    TimeoutStopSec=40

    [Install]
    WantedBy=multi-user.target
    ```

## Development {#development}

- **`skate serve` uses the `production` profile by default. To get development behaviour, use `--profile development`.** `--dev`, its old spelling, is refused with that fix. SIGHUP and `skate serve reload` reload the program and `skate.toml` under any profile (see [*Reloading*](reloading.md)).
- **In development mode, the server watches the project and rebuilds on every change.** This happens only under the built-in `development` profile. There's no setting and no flag for it, and production never watches. The server watches in the foreground and with `-d` alike, and says so as it starts (`watching 12 files for changes`). A `.sk8r`'s files don't change, so the server watches nothing, and says that instead.
- **The server watches:**
  - `skate.toml`;
  - the folders under the source root. A new file is part of the program as soon as something that the entrypoint reaches imports it, so a new import needs no restart. A save to a file that nothing imports rebuilds nothing;
  - the files that the program reaches in a library read through a path dependency ([*Path dependencies*](packages.md#path-dependencies));
  - every file that `embedFile` and `embedFiles` name, and every message file that `addMessages` reads, in the project or in such a library. A package from the cache never changes, so the server watches nothing that it embeds;
  - **every pattern that found those files**: an `embedFile` or `embedFiles` pattern (`assets/app.*.css`, or `docs/**/*.md`, whose `**` has every folder below watched, including a new one) and an `addMessages('i18n/site')` prefix (as `i18n/site.*.mf2`).

  The server watches a pattern for everything it matches, not only the file that the last build read. So it finds a frontend build's new hashed file, or a message file for a new language, with no restart. If a build fails, the server keeps the last build's patterns. So when a new hashed file arrives beside the old one, the error page shows the several-matches error (E0767) until you remove the old file, which starts a rebuild.

  After each build, the server works out again what to watch. It starts to watch a newly embedded file, and stops watching one that is no longer embedded.
- **The server rebuilds once the files have been quiet for 150 ms.** It compares what the files hold with what the last build read. If anything differs, it reloads exactly as for SIGHUP ([*Reloading*](reloading.md)): it compiles off the request path, running requests finish on the old version, WebSockets are closed with 1012, and a setting read only at start is refused. A burst of saves is one rebuild, and a save that changes nothing causes none. The server also notices an editor that saves by writing a temporary file and renaming it, or by deleting the file and writing it again.

  The system can lose its notifications of a change while the disk is busy (macOS drops them without a message during a large build). So each second the server also checks the size and modification time of every watched file, and compares the files when one has changed. If a notification is lost, the server sees the save about a second later.

  A rebuild logs one line, with what changed and how long it took:

    ```
    reloaded in 84ms after src/index.sk8 changed: version 2 (code 4e1f09a2c7b3) serves new requests
    ```

  **While the latest build fails, every request gets the error page**, whatever its path, until a later save fixes it. Both forms of the page have status 500:
  - A browser (an `Accept` that names `text/html`) gets a page that shows the diagnostics as `skate check` prints them.
  - Anything else gets JSON in `skate check --format json`'s shape, with `error`, `problem`, and `request` beside `diagnostics`.

  If the checker didn't find the failure (a top-level constant that stops), the page shows its trace instead. If `skate.toml` changes a setting read only at start, the page is titled *Restart the server*, and names each setting (`server.workers: 2 → 3`, and as `restart` in the JSON). Change the setting back, and the server serves again.

  The log reports the failure once (`rebuild failed after src/index.sk8 changed, so every request gets the error page until a save fixes it: the project has errors`, with the errors on the lines after it). The page doesn't refresh itself, so load it again after you save. If a project has errors as the server starts, the server still refuses to start.
