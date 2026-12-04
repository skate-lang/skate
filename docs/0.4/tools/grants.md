# What a program may reach: files, network, commands

## Files {#files}

- **Every path goes through `[files]`** ([`[files]`](skate-toml/files.md)): `FileReader.open` and `File.read` need the file under `read` or `write`, `FileWriter.open`, `File.write` and `File.remove` under `write`, `File.move` both its paths under `write`, `File.copy` its `from` under either and its `to` under `write`, `File.createFolder` and `File.createTemporaryFolder` a folder entry under `write` that is the folder or holds it, `File.list` a folder entry, under either, that is the folder or holds it (a file's entry never lets its folder be listed), and `File.inspect` either (a path no entry allows is refused before the disk is looked at). A folder entry doesn't reach a name in it starting with `.`, such as `.env` or `.git/`, which an entry has to name (`'public/.well-known/'`), and `File.list` leaves such names out. A path that isn't listed fails with a `FileError` whose `problem` is `'notAllowed'` and whose reason is the line to add, naming the profile when another profile lists it; a `..` part, and a symbolic link leading out of the entry that allowed the path, are refused the same way. A relative path starts at the profile's `workingDirectory`, and under `skate test` at the test's own folder ([`skate test`](test.md)). A path written in the code is checked by `skate check` (E0719).

## Network {#network}

```toml
[network]
destinations = ['https://api.stripe.com']
```

- **`skate.toml` lists every destination** the program may reach, in `[network] destinations`, and a profile may add its own under `[profiles.<name>.network]`. An entry is `scheme://host[:port]`; `*.example.com` allows its subdomains (not `example.com` itself), and `https://*` any public HTTPS host, for webhooks to addresses users give: never a loopback, private, link-local, multicast or reserved address, nor an IPv6 address carrying one, and the host is looked up once and connected to at the address checked, so a name can't answer differently in between. **With no list, the program sends nothing.** A client for a destination that isn't listed is a `ConfigurationError` that names the line to add. `skate check` reads a destination written in the code against every profile's list and offers the line to add (E0716).

## Commands {#commands}

```toml
[commands]
run = ['git']

[profiles.production.commands]
maximum = 2
```

- **`skate.toml` lists every program the project may run**, in `[commands] run`; a profile adds its own under `[profiles.<name>.commands]`, and a declared script under `[scripts.<name>.commands]`, for that script only. **With no list, nothing runs.** An entry is one exact program: a bare name (`'git'`) or an absolute path (`'/usr/bin/convert'`), never a pattern, a relative path, `~` or `..` (E0703). `Command.configure(program)` must be given exactly an entry (`'/usr/bin/git'` isn't `'git'`); otherwise it's a `ConfigurationError` naming the line to add, and the profile that lacks it when another lists it. `skate check` reads a program written in the code against every profile's list (E0769). `skate check --write` never adds a grant. **Listing a program grants whatever it does with any arguments.** A shell or an interpreter (`sh`, `env`, `python`) runs whatever it's told to, and so does `git` with `-c core.sshCommand=…` or `--upload-pack`, `tar` with `--to-command` and `ssh` with `-o ProxyCommand`. So `skate check` doesn't sort programs into safe and dangerous: list only a program you'd trust with whatever this process can reach.

## A script's grants {#scripts}

- **A declared script's grants apply from its `main` on**: `[scripts.<name>.files]`, `.network` and `.commands` add to the program's when `skate run <name>` calls `main`, and not before. **A script's top level needs no grant**: every command that loads the project (`skate serve`, `skate test`, `skate check`, a reload) computes each declared script's top-level constants with the program's grants, so a file only scripts import may not, at its top level, open a file or configure a database, `Command`, `HttpClient` or `Redis`, directly or through the project's own functions. `skate check` refuses it, naming the script and the calls, with help to move the declaration into `main` (E0783). A file the program imports too is the program's, and its top level runs with the program's grants.
