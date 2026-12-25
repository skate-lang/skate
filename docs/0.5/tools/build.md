# skate build

**`skate build [path/to/project | app.sk8r] [--emit <what>] [-o <path>] [--only <name>]`** checks the project and writes it as one file, a **`.sk8r`**, which **`skate serve app.sk8r`** runs with no other file of the project. Write the project as a path, as [`skate serve`](serve.md) takes it: `./guestbook`. A bare `guestbook` is refused, and the error gives that fix.

- **A `.sk8r` holds the program's source.** It also holds the files that the program embeds, its message files, and its `skate.toml`. It doesn't hold the standard library or bytecode. When a server or a script starts, Skate compiles the source in memory, with its own standard library. It writes nothing to the disk.

  **Anyone who has the file can read the source**, comments included. Never write a password or a key in the source: read it from an environment variable.
- **A `.sk8r` runs on the minor version of Skate that built it, whatever the patch.** A file built by 0.5.1 runs on 0.5.0 and on 0.5.2. So when you install a patch release, restart the server, and the fixes in it reach the program. You don't build again. Another minor version refuses the file, and names the version that built it, because each minor version may change the language.

  Before you upgrade a server, run `skate check app.sk8r` with the new version. If it can't compile the file, the error names the version that can (E0786).
- **A `.sk8r` holds only the files that the entrypoint and the declared scripts reach** ([`skate run`](run.md)): the files they import, and the files those import in turn. The build follows imports into packages file by file, so it includes a package's file only when something reaches it, and leaves out a package that nothing imports. It doesn't compile or ship a file that nothing imports, such as a test file. An error in such a file doesn't stop the build, but `skate check` reports it.
- **A `.sk8r` has the project's `skate.toml` built into it, and runs under that file's profiles only.** `skate build` checks the file, and a setting with an error stops the build. When a command reads the `.sk8r`, it verifies the `skate.toml` against its hash. So a built program is the code and its reviewed settings, and a deployment adds environment variables and `--profile`.

  Skate doesn't read a `skate.toml` beside the `.sk8r`. If that file differs from the one built in, the server names it in a warning when it starts, so a new build copied over an old folder never runs under the old settings. To change a setting, build again. Naming another file at startup (`--config`) is **(later)**, if it proves needed. The server's first line names the settings it runs under and its working directory.
- **`--emit` chooses what to write:**
  - `bundle`, the default: the `.sk8r`;
  - `listing`, the bytecode as text, in a `.sk8listing`;
  - `intermediate`, the typed form that the checker gives the compiler, in a `.sk8intermediate`;
  - `native` **(later)**.
- **Every form is written to a file**, `<project>.<extension>`, beside `skate.toml` and named after the folder that holds it. To name another file, use `-o`. `-o -` writes to standard output, but `skate build` never writes a `.sk8r` to a terminal.
- **The text forms show what the program can reach**: its own functions, the standard library's functions that they call, and every function that those call in turn. They keep every function that a requirement or hook call could pick, and `Error`'s `message`, which the runtime calls. `--only index.respond` limits a text form to one function, which you name by file and name as the listing does. It shows any function, reached or not.
- **The text forms are made from a project or from a `.sk8r`**, and are the same from both, because a `.sk8r` holds the source. Reading a listing back in is **(later)**.
- **A `.sk8r` is always compressed with zstd**; there's no setting.

  The header isn't compressed. It holds the version of Skate that wrote the file. So Skate refuses a file from another minor version before it unpacks anything.
- **A program larger than [`[project] buildSize`](skate-toml/project.md#buildSize) unpacked isn't built.** The limit is 256 MB unless the setting raises it, up to 4 GB. The error gives the size that the program needs and the line to write.

  The header records the setting, and `skate serve` and `skate run` unpack up to it. They refuse a file as damaged if it would unpack past that size, whatever size its frame claims, or if its header records more than 4 GB. [`skate check app.sk8r`](check.md#built) does the same.
- **`skate check app.sk8r` checks a built program and reports what it may do.** Whenever Skate loads a `.sk8r`, it checks that the file is whole, and compiles its source. The command makes the same checks and says what the file is. It then reports:
  - the Skate that built it, and what it runs;
  - the source files it holds (`Source`, `sources` in the JSON);
  - the files that every profile may read and write, and where it may connect;
  - its packages and their permissions;
  - its embedded files, by path, including each file that an `embedFiles` pattern matched;
  - each profile, the default first, with its address, working directory, limits, `[daemon]` files, log rotation, log, and the entries it adds;
  - the `skate.toml` built into it.

  With `--format json`, all of this is in a `program` object beside the diagnostics. What the code itself can do, the databases it names, and the environment variables it reads are **(later)**, because the report doesn't work them out yet.
