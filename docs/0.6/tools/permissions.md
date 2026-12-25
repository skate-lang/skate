# What a program may reach: files, network, commands

## Files {#files}

- **Every path goes through `[files]`** ([`[files]`](skate-toml/files.md)). Each function needs an entry under `read` or `write`:

  | Function | The entry it needs |
  | --- | --- |
  | `FileReader.open`, `File.read` | the file, under `read` or `write` |
  | `FileWriter.open`, `File.write`, `File.remove` | the file, under `write` |
  | `File.move` | both paths, under `write` |
  | `File.copy` | its `from` under `read` or `write`, and its `to` under `write` |
  | `File.createFolder`, `File.createTemporaryFolder` | a folder entry under `write` that is the folder or holds it |
  | `File.list` | a folder entry under `read` or `write` that is the folder or holds it |
  | `File.inspect` | an entry under `read` or `write` |

  A file's entry never lets a program list its folder. If no entry allows a path, `File.inspect` refuses it before it looks at the disk.
- **A folder entry doesn't reach a name in it that starts with `.`**, such as `.env` or `.git/`. An entry has to name it (`'public/.well-known/'`), and `File.list` leaves such names out.
- **A path that isn't listed fails with a `FileError`** whose `problem` is `'notAllowed'` and whose reason is the line to add. If another profile lists the path, the reason names the profile. A `..` part is refused in the same way, and so is a symbolic link that leads out of the entry that allowed the path.
- **A relative path starts at the profile's `workingDirectory`.** Under `skate test`, it starts at the test's own folder ([`skate test`](test.md)). `skate check` checks a path written in the code (E0719).

## Network {#network}

```toml
[network]
destinations = ['https://api.stripe.com']
```

- **`skate.toml` lists every destination** (a scheme, a host, and a port) that the program may reach, in `[network] destinations`. A profile may add its own under `[profiles.<name>.network]`. **With no list, the program sends nothing.** An entry is `scheme://host[:port]`, or one of these:
  - `*.example.com` as the host allows its subdomains, but not `example.com` itself.
  - `https://*` allows any public HTTPS host, for webhooks to addresses that users give. It never allows a loopback, private, link-local, multicast, or reserved address, nor an IPv6 address that carries one. Skate looks the host up once and connects to the address that it checked, so a name can't answer differently in between.
- **A client for a destination that isn't listed is a `ConfigurationError`** that names the line to add. `skate check` reads a destination written in the code against every profile's list, and offers the line to add (E0716).

## Commands {#commands}

```toml
[commands]
run = ['git']

[profiles.production.commands]
maximum = 2
```

- **`skate.toml` lists every program the project may run**, in `[commands] run`. A profile adds its own under `[profiles.<name>.commands]`. A declared script adds its own under `[scripts.<name>.commands]`, for that script only. **With no list, nothing runs.**
- **An entry is one exact program**: a bare name (`'git'`) or an absolute path (`'/usr/bin/convert'`). It's never a pattern, a relative path, `~`, or `..` (E0703). Give `Command.configure(program)` exactly an entry: `'/usr/bin/git'` isn't `'git'`. Anything else is a `ConfigurationError` that names the line to add, and names the profile that lacks the entry when another profile lists it. `skate check` reads a program written in the code against every profile's list (E0769). `skate check --write` never adds a permission.
- **If you list a program, you allow whatever it does with any arguments.** A shell or an interpreter (`sh`, `env`, `python`) runs whatever it's told to. So do `git` with `-c core.sshCommand=…` or `--upload-pack`, `tar` with `--to-command`, and `ssh` with `-o ProxyCommand`. For this reason, `skate check` doesn't sort programs into safe and dangerous. List only a program that you'd trust with whatever this process can reach.

## A script's permissions {#scripts}

- **A declared script's permissions apply from its `main` on.** `[scripts.<name>.files]`, `.network`, and `.commands` add to the program's permissions when `skate run <name>` calls `main`, and not before.
- **A script's top level needs no permission, and doesn't get the script's own.** Every command that loads the project (`skate serve`, `skate test`, `skate check`, a reload) computes each declared script's top-level constants, with the program's permissions. So if only scripts import a file, its top level may not open a file or configure a database, `Command`, `HttpClient`, or `Redis`, directly or through the project's own functions. `skate check` refuses it, names the script and the calls, and says to move the declaration into `main` (E0783). If the program imports the file too, the file is the program's, and its top level runs with the program's permissions.
