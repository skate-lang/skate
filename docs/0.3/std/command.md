# @skate.command

## Running programs {#running-programs}

```sk8
import @skate.command [Command];
import @skate.timestamp [Duration];

constant git = Command.configure(
    'git',
    environment = Map({ GIT_TERMINAL_PROMPT: '0', GIT_CONFIG_NOSYSTEM: '1' }),
    timeout = Duration.fromMinutes(2),
) ?? panic('git');

constant listed = try git.run(['for-each-ref', '--format=%(refname:short)', 'refs/tags/'], directory = 'mirrors/app.git');
constant tags = (try string(listed.output)).split('\n');
```

- **A program, once started, is outside every check Skate makes**: it reads any file its user can and connects anywhere. `skate.toml` governs *which* program runs, never what it does, so this is the largest grant a project can make, and the docs, `skate check`'s message and `skate check app.sk8r`'s report all say so.
- **A bare name is found on `PATH` once, as the server or script starts**, and never looked up again, so a later change to `PATH` or a file dropped in a folder on it changes nothing. A server logs what it found (`commands: git is /usr/bin/git`), and a listed program that isn't there refuses the start.
- **Arguments are a list, each handed to the program as written.** There's no shell: nothing is split, and `*`, `$`, `;` and `~` are only characters, so there is nothing to inject into. There's no way to run a command line given as one string. An argument holding a NUL is a `StartError`. **What a program makes of its arguments is its own business:** a value starting with `-` is an option to most programs, and git reads a URL such as `ext::…` as a program to run. Put `--` before values from outside, and check a URL's scheme before handing it over.
- **`fixedArguments` start every run's arguments**, and `run`'s follow: `Command.configure('git', fixedArguments = ['fetch', '--no-tags', '--'])` runs `git fetch --no-tags -- origin` for `run(['origin'])`. With `--` last, whoever runs the command gives values, never options, and the app's own code can't forget the `--`. The whole list is what the program gets, so it's what a NUL's `StartError` counts in, what the `debug` log shows and what an `interceptCommand` handler is given. A fixed argument holding a NUL is a `ConfigurationError` at `configure`.
- **Nothing is inherited.** The program gets exactly the `environment` given to `configure`, with no `PATH`, `HOME` or `LANG` unless it's given them, so a secret reaches it only through that map, where `reveal()` marks the spot. **A variable starting with `LD_` or `DYLD_` is a `ConfigurationError`**: it makes the program load a library of the setter's choosing before its own code. A program that really needs one can be listed as a wrapper script that sets it. Other variables can name a program too (`GIT_SSH_COMMAND`, `PAGER`), so an environment is as much a part of the grant as the program.
- **`directory` is where it starts**: a folder `[files]` lists, for reading or writing, or one inside it, relative to the working directory as every path is; any other is a `StartError` naming the line to add. **Left out, the program starts in an empty folder of its own that it can't write to**, so "the current directory" is never an accident. It governs where the program starts, not what it can open.
- **A `directory` given to `configure` fixes the folder**: a run that names none starts there, and one that names its own must name that folder or one inside it. Folders are compared a part at a time, so `mirrors2` isn't inside `mirrors`, and again once links are followed, so a link inside it can't lead out. One outside is a `StartError` naming the command's folder. `configure` checks the folder against `[files]`, a `ConfigurationError` naming the line to add, but not against the disk: a server configures its commands as it starts, perhaps before the folder is made. Each run checks that it exists and that no link leads out of it.
- **Limits.** `timeout` (10 seconds by default) bounds each run, never past the run's own deadline; a script has no time limit of its own. Standard output and error together may be `maxOutputBytes` (8MB by default); one byte more stops it. One more than `[profiles.<name>.commands] maximum` (4 by default) running at once is a `StartError` at once. The program's own memory isn't limited **(later)**: for a whole service, systemd's `MemoryMax=` does it.
- **`input` is written to its standard input, which is then closed, and both outputs are collected as `bytes`**, `string(output)` for text. Reading and writing a program a piece at a time, for output larger than memory, is **(later)**.
- **`command.run(arguments, input, directory)` gives a `Result<CommandOutput, RunError>`.** A status of 0 is the `CommandOutput` (`output`, `errorOutput`, `duration`). Any other status is an **`ExitError`** holding it and both outputs, so a program whose status is an answer (`git diff --quiet`, `grep`) is read with a `match` on `status`. One that never ran is a **`StartError`**; one that was stopped, by its time, by writing too much or by a signal from elsewhere, is a **`StopError`** whose `reason` is `'time'`, `'output'` or `'signal'`.
- **No program outlives the run that started it.** `run` returns only once the program has ended. At its time it's sent `SIGTERM`, then `SIGKILL` two seconds later; it leads a process group of its own, and the signal goes to the group, so what it started is stopped with it. When it ends, whatever it left running in its group is stopped too, and a server or script that's ending stops every program still running the same way, `SIGTERM` and then `SIGKILL` two seconds later, so a program can tidy up (git removes its lock files); a second Ctrl-C to `skate run` kills them at once. There is no way to start a program and leave it running: a daemon is `skate serve -d`'s job.
- **Every run is logged** with its program, status and duration (`git exit 0 412ms`), at `debug` for 0 and at `warning` otherwise; its arguments only at `debug`, since they can hold a token.
- **Under `skate test` no program is ever started.** `configure` still checks the list, but no listed program is looked for, so none needs to be installed. **`interceptCommand(command, handler)`** from `@skate.test` answers the command's runs with a handler of the test's own, `(arguments, input, directory) => …`, for the rest of that test, as `intercept` does for a client. It's given the arguments the program would get, the command's `fixedArguments` and then the run's, and the folder it would start in, the command's own `directory` when the run names none. The handler returns what `run` returns, so it can answer with an `ExitError` (`failure(ExitError({ program: 'git', status: 128, output: bytes(''), errorOutput: bytes('fatal: not a git repository') }))`) as well as a `CommandOutput`. A run is checked first as it would be anywhere: an argument holding a NUL, or a `directory` `[files]` doesn't grant, is the `StartError`, and the handler isn't called. A command that isn't intercepted stops the test saying why, and `interceptCommand` outside a test stops the program, so only a test can stand in for a program.
- **A package that names a program needs the `commands` capability**, and a project grants it as any other (`allow = ['commands']`); the project's `[commands]` still says which programs. Running a `Command` the app configured and handed in needs nothing, which is why what's handed in matters (below).
- Not on Windows.

**A `Command` runs its program with any arguments, and for many programs an argument can name another program to run.** git runs one for `-c core.sshCommand=…`, for `--upload-pack=…` and for an `ext::` URL. So hand a package a function that runs the one thing it needs, or a `Command` whose `fixedArguments` end in `--` and whose `directory` is fixed. A `Command` passed to a package whole is that package running the program as it likes, under the app's grant.

Here is git, configured so that whoever runs it gives only a remote and a mirror:

```sk8
import @skate.command [Command, CommandOutput, RunError];

// No prompt, no configuration but the repository's own, HTTPS only,
// and every option fixed here.
constant git = Command.configure(
    'git',
    environment = Map({
        GIT_TERMINAL_PROMPT: '0',
        GIT_CONFIG_NOSYSTEM: '1',
        GIT_CONFIG_GLOBAL: '/dev/null',
        GIT_ALLOW_PROTOCOL: 'https',
    }),
    fixedArguments = ['fetch', '--no-tags', '--prune', '--'],
    directory = 'mirrors',
) ??
    panic('git');

type NotHttps extends Error = {
    remote: string,
    getter message: string = (self) => `{self.remote} isn't an https:// URL`,
};

// Runs `git fetch --no-tags --prune -- <remote>` in `mirrors/<name>`,
// and nothing else: hand a package this, not `git`.
export constant fetchMirror = (
    name: string,
    remote: string,
): Result<CommandOutput, RunError | NotHttps> => {
    fail NotHttps({ remote }) if (remote.startsWith('https://') == false);
    return ok(try git.run([remote], directory = `mirrors/{name}`));
};
```

```toml
[commands]
run = ['git']

[files]
write = ['mirrors/']
```

The scheme check comes first because git reads meaning into a remote, and `GIT_ALLOW_PROTOCOL` refuses `ext::` again should the check be wrong. **What this doesn't do:** it can't make safe a program that reads meaning into a value itself (a URL's scheme, a file name ImageMagick reads as a script), so check such values before they're handed over; and it does nothing about what the program does once it has started, which is still the largest grant a project can make.
