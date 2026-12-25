# @skate.command

```sk8
import @skate.command [Command, CommandOutput, RunError, StartError, ExitError, StopError];
```

Needs the program in [`[commands] run`](../tools/permissions.md#commands)
for [`Command.configure`](#Command.configure), and a `directory` given to it or to
[`Command.run`](#Command.run) in [`[files] read` or `write`](../tools/permissions.md#files).

Running other programs: `Command.configure('git')` names a program
that `skate.toml` lists in `[commands] run`, and
`git.run(arguments)` runs it.
`import @skate.command [Command, RunError, CommandOutput, ExitError];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`Command`](#Command) · [`Command.configure`](#Command.configure) · [`CommandOutput`](#CommandOutput) · [`ExitError`](#ExitError) · [`RunError`](#RunError) · [`StartError`](#StartError) · [`StopError`](#StopError) · [`run`](#Command.run)

```sk8
import @skate.timestamp [Duration];

constant git = Command.configure(
    'git',
    environment = Map({ GIT_TERMINAL_PROMPT: '0', GIT_CONFIG_NOSYSTEM: '1' }),
    timeout = Duration.fromMinutes(2),
) ?? panic('git');

constant listed = try git.run(['for-each-ref', '--format=%(refname:short)', 'refs/tags/'], directory = 'mirrors/app.git');
constant tags = (try string(listed.output)).split('\n');
```

**Once a program has started, it's outside every check that Skate
makes**: it reads any file its user can, and connects anywhere.
`skate.toml` decides *which* program runs, never what it does. So
this is the largest permission that a project can give, and the docs,
`skate check`'s message, and `skate check app.sk8r`'s report all say
so. Commands don't work on Windows.

## Recipes {#recipes}

#### Finding the program {#finding}

A bare name is found on `PATH` once, as the server or script starts,
and never looked up again. So a later change to `PATH`, or a file
added to a folder on it, changes nothing. A server logs what it
found (`commands: git is /usr/bin/git`). If a listed program isn't
there, the server or script doesn't start.

#### Arguments {#arguments}

- **Arguments are a list, and the program gets each one as
  written.** There's no shell: nothing is split, and `*`, `$`, `;`,
  and `~` are only characters, so a value can't inject anything. You
  can't run a command line given as one string. An argument that
  holds a NUL is a [`StartError`](#StartError).
- **The program decides what its arguments mean.** Most programs
  read a value that starts with `-` as an option, and git reads a
  URL such as `ext::…` as a program to run. Put `--` before values
  from outside, and check a URL's scheme before you pass it on.
- **`fixedArguments` start every run's arguments**, and `run`'s
  follow: `Command.configure('git', fixedArguments = ['fetch',
  '--no-tags', '--'])` runs `git fetch --no-tags -- origin` for
  `run(['origin'])`. With `--` last, whoever runs the command gives
  values, never options, and the app's own code can't forget the
  `--`. The program gets the whole list, so a NUL's `StartError`
  counts in it, the `debug` log shows it, and an `interceptCommand`
  handler is given it. A fixed argument that holds a NUL is a
  `ConfigurationError` at `configure`.

#### The environment and the folder {#environment}

- **The program inherits nothing.** It gets exactly the
  `environment` given to `configure`, with no `PATH`, `HOME`, or
  `LANG` unless you give them. So a secret reaches it only through
  that map, where `reveal()` marks the place. **A variable that
  starts with `LD_` or `DYLD_` is a `ConfigurationError`**, because
  it makes the program load a library before its own code, and
  whoever sets the variable chooses the library. If a program really
  needs one, list a wrapper script that sets it. Other variables can
  name a program too (`GIT_SSH_COMMAND`, `PAGER`), so an environment
  is as much a part of what you allow as the program.
- **`directory` is where the program starts**: a folder that
  `[files]` lists, for reading or writing, or one inside it. It's
  relative to the working directory, as every path is. Any other
  folder is a [`StartError`](#StartError) that names the line to add. **If you
  leave it out, the program starts in an empty folder of its own
  that it can't write to**, so it never uses "the current directory"
  by accident. `directory` decides where the program starts, not
  what it can open.
- **A `directory` given to `configure` fixes the folder.** A run
  that names no folder starts there, and a run that names one must
  name that folder or one inside it. Skate compares folders a part
  at a time, so `mirrors2` isn't inside `mirrors`. It compares them
  again after it follows links, so a link inside the folder can't
  lead out. A folder outside it is a `StartError` that names the
  command's folder. `configure` checks the folder against `[files]`
  (a `ConfigurationError` names the line to add), but not against
  the disk, because a server configures its commands as it starts,
  perhaps before the folder is made. Each run checks that the folder
  exists and that no link leads out of it.

#### Limits {#limits}

`timeout` (10 seconds by default) limits each run. A run also stops
at the deadline of the request, timer, or test that runs it; a
script has no time limit of its own. Standard output and error
together may be `maxOutputBytes` (8MB by default), and one byte more
stops the program. When `[profiles.<name>.commands] maximum`
programs (4 by default) are running, one more is a [`StartError`](#StartError) at
once. Skate doesn't limit the program's own memory **(later)**. For
a whole service, systemd's `MemoryMax=` does.

#### Stopping and logging {#stopping}

**No program outlives the request, script, or test that started
it.** `run` returns only once the program has ended. When its time
is up, Skate sends it `SIGTERM`, then `SIGKILL` two seconds later.
The program leads a process group of its own, and the signal goes to
the group, so what it started is stopped with it. When the program
ends, Skate also stops whatever it left running in its group.

A server or script that's ending stops every program that's still
running in the same way, with `SIGTERM` and then `SIGKILL` two
seconds later. That gives a program time to clean up (git removes
its lock files). A second Ctrl-C to `skate run` kills them at once.
You can't start a program and leave it running: a daemon is
`skate serve -d`'s job.

**Skate logs every run** with its program, status, and duration
(`git exit 0 412ms`), at `debug` for 0 and at `warning` otherwise.
It logs the arguments only at `debug`, because they can hold a
token.

#### Testing {#testing}

**Under `skate test`, no program is ever started.** `configure`
still checks the list, but Skate doesn't look for the listed
programs, so none needs to be installed.
**`interceptCommand(command, handler)`** from [`@skate.test`](test.md)
answers the command's runs with the test's own handler,
`(arguments, input, directory) => …`, for the rest of that test, as
`intercept` does for a client. The handler gets:

- the arguments that the program would get: the command's
  `fixedArguments`, and then the run's;
- the program's input;
- the folder that the program would start in, which is the command's
  own `directory` when the run names none.

The handler returns what `run` returns, so it can answer with an
[`ExitError`](#ExitError)
(`failure(ExitError({ program: 'git', status: 128, output: bytes(''), errorOutput: bytes('fatal: not a git repository') }))`)
as well as a [`CommandOutput`](#CommandOutput).

A run is checked first, as it would be anywhere. An argument that
holds a NUL, or a `directory` that `[files]` doesn't allow, is the
`StartError`, and the handler isn't called. A command that isn't
intercepted stops the test and says why. `interceptCommand` outside
a test stops the program, so only a test can stand in for a program.

#### Handing a command to a package {#packages}

**A package that names a program needs the `commands` permission**,
which a project allows as any other (`allow = ['commands']`). The
project's `[commands]` still says which programs. A package needs
nothing to run a `Command` that the app configured and passed to it,
so be careful which one you pass.

**A `Command` runs its program with any arguments, and for many
programs an argument can name another program to run.** git runs one
for `-c core.sshCommand=…`, for `--upload-pack=…`, and for an
`ext::` URL. So give a package a function that runs the one thing it
needs, or a `Command` whose `fixedArguments` end in `--` and whose
`directory` is fixed. If you pass a whole `Command`, that package
can run the program as it likes, under the app's permissions.

Here is git, configured so that whoever runs it gives only a remote
and a mirror:

```sk8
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
) ?? panic('git');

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

The scheme check comes first because git reads meaning into a
remote. If the check is wrong, `GIT_ALLOW_PROTOCOL` still refuses
`ext::`. **What this doesn't do:** it can't make a program safe if
the program itself reads meaning into a value (a URL's scheme, or a
file name that ImageMagick reads as a script), so check such values
before you pass them on. It also does nothing about what the program
does once it has started, which is still the largest permission that a
project can give.

## Types {#types}

### Command {#Command}

```sk8
type Command = native
```

A program that this project may run, with the settings that belong
to every run of it: `constant git = try Command.configure('git');`.

#### Command.configure {#Command.configure}

```sk8
constant Command.configure = (program: string, environment: Map<string, string> = Map(), fixedArguments: string[] = [], directory: string | null = null, timeout: Duration = Duration.fromSeconds(10), maxOutputBytes: integer = 8_388_608): Result<Command, ConfigurationError>
```

A command for `program`, which must be written exactly as an entry
of `[commands] run` is: a bare name, found on `PATH` once as the
server or script starts, or an absolute path. Otherwise, it's a
[`ConfigurationError`](errors.md#ConfigurationError) that names the line to add.

- `environment` is exactly what the program gets, with nothing of
  this process's own. Give it `HOME` or `LANG` if it needs them. A
  variable that starts with `LD_` or `DYLD_` is refused, because it
  makes the program load a library that whoever sets it chooses.
- `fixedArguments` start every run's arguments, and `run`'s follow.
  End them with `--`, and whoever runs the command gives only
  values.
- `directory` is a folder that `[files]` allows. Every run starts
  there, or in a folder inside it.
- `timeout` is how long each run may take. The deadline of the
  request, timer, or test that runs it can cut that short.
- `maxOutputBytes` is how much each run may write to its standard
  output and error together.

#### run {#Command.run}

```sk8
constant run = (self: Command, arguments: string[], input: bytes = bytes(''), directory: string | null = null): Result<CommandOutput, RunError>
```

Runs the program with `arguments`, writes `input` to its standard
input and closes it, and waits for the program to end. `directory`
is where it starts: a folder that `[files]` allows, relative to the
working directory as every path is. If the command has a `directory`
of its own, this one must be inside it, and a run that names none
starts in the command's.

Both outputs are collected as `bytes`. For text, use
`string(output)`. Reading and writing a program a piece at a time,
for output larger than memory, is **(later)**. A status of 0 is the
[`CommandOutput`](#CommandOutput). Any other is an [`ExitError`](#ExitError), which holds the status
and what the program wrote. A program that never ran is a
[`StartError`](#StartError), and one that was stopped is a [`StopError`](#StopError).

### CommandOutput {#CommandOutput}

```sk8
type CommandOutput = {
    output: bytes,
    errorOutput: bytes,
    duration: Duration,
}
```

What a run that ended with status 0 wrote, and how long it took. For
text, use `string(output)`.

## Errors {#errors}

### RunError {#RunError}

```sk8
type RunError = StartError | ExitError | StopError
```

What can go wrong with a `run`.

### StartError {#StartError}

```sk8
type StartError extends Error = {
    program: string,
    reason: string,
    getter message: string,
}
```

The program never ran: the program is gone, an argument holds a NUL,
the directory isn't allowed or isn't inside the command's own, or
`[profiles.<name>.commands] maximum` are running already.

### ExitError {#ExitError}

```sk8
type ExitError extends Error = {
    program: string,
    status: integer,
    output: bytes,
    errorOutput: bytes,
    getter message: string,
}
```

The program ran, and ended with a status other than 0. What it wrote
is kept. If a program's status is an answer (`git diff --quiet`,
`grep`), read it with a `match` on `status`.

### StopError {#StopError}

```sk8
type StopError extends Error = {
    program: string,
    reason: 'time' | 'output' | 'signal',
    getter message: string,
}
```

The program was stopped. It ran past its `timeout` or the deadline
of the request, timer, or test that ran it (`'time'`), it wrote more
than `maxOutputBytes` (`'output'`), or a signal sent from elsewhere
ended it (`'signal'`).

Source: `packages/skate/command.sk8`
