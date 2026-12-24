# skate build

**`skate build [path/to/project | app.sk8r] [--emit <what>] [-o <path>] [--only <name>]`** compiles the project into a **`.sk8r`**, which **`skate serve app.sk8r`** runs without the source. Write the project as a path, as [`skate serve`](serve.md) takes it: `./guestbook`. A bare `guestbook` is refused, and the error gives that fix.

- **A `.sk8r` holds only the files that the entrypoint and the declared scripts reach** ([`skate run`](run.md)): the files they import, and the files those import in turn. The build follows imports into packages file by file, so it includes a package's file only when something reaches it, and leaves out a package that nothing imports. It doesn't compile or ship a file that nothing imports, such as a test file. An error in such a file doesn't stop the build, but `skate check` reports it.
- **A `.sk8r` has the project's `skate.toml` built into it, and runs under that file's profiles only.** `skate build` checks the file, and a setting with an error stops the build. When a command reads the `.sk8r`, it verifies the `skate.toml` against its hash. So a built program is the code and its reviewed settings, and a deployment adds environment variables and `--profile`.

  Skate doesn't read a `skate.toml` beside the `.sk8r`. If that file differs from the one built in, the server names it in a warning when it starts, so a new build copied over an old folder never runs under the old settings. To change a setting, build again. Naming another file at startup (`--config`) is **(later)**, if it proves needed. The server's first line names the settings it runs under and its working directory.
- **`--emit` chooses what to write:**
  - `bytecode`, the default;
  - `listing`, the bytecode as text, in a `.sk8listing`;
  - `intermediate`, the typed form that the checker gives the compiler, in a `.sk8intermediate`;
  - `native` **(later)**.
- **Every form is written to a file**, `<project>.<extension>`, beside `skate.toml` and named after the folder that holds it. To name another file, use `-o`. `-o -` writes to standard output, but `skate build` never writes a `.sk8r` to a terminal.
- **The text forms show what the program can reach**: its own functions, the standard library's functions that they call, and every function that those call in turn. They keep every function that a requirement or hook call could pick, and `Error`'s `message`, which the runtime calls. `--only index.respond` limits a text form to one function, which you name by file and name as the listing does. It shows any function, reached or not. The `.sk8r` itself holds the whole standard library. Trimming it in the same way is **(later)**, when its size or load time matters.
- **A build goes forward or sideways, never back.** Forward is from source to the intermediate representation to bytecode. Sideways is between bytecode's two forms, from a `.sk8r` to its listing. A `.sk8r` has no types left, so `skate build` can't make the intermediate representation from it. Reading a listing back in is **(later)**.
- **A `.sk8r` is always compressed with zstd**; there's no setting. This site's 1.8 MB program is a 280 KB file. Compression takes 0.15 s more per build, and unpacking adds under a millisecond to starting.

  The header isn't compressed. It starts with a fingerprint of the bytecode format and the version of Skate that wrote the file. If another build of Skate wrote the file, Skate refuses it before unpacking anything, names that version, and gives the fix: run `skate build` again. In the same way, it refuses a file from before compression, or from before the header recorded the size below.
- **A program larger than [`[project] buildSize`](skate-toml/project.md#buildSize) unpacked isn't built.** The limit is 256 MB unless the setting raises it, up to 4 GB. The error gives the size that the program needs and the line to write.

  The header records the setting, and `skate serve` and `skate run` unpack up to it. They refuse a file as damaged if it would unpack past that size, whatever size its frame claims, or if its header records more than 4 GB. [`skate check app.sk8r`](check.md#built) unpacks only up to 256 MB unless told more.
- **`skate check app.sk8r` checks a built program and reports what it may do.** Whenever Skate loads a `.sk8r`, it verifies the file and checks that this Skate has every native function the file calls. The command makes the same checks and says what the file is. It then reports:
  - the Skate that built it, and what it runs;
  - the source files it holds (`Source`, `sources` in the JSON);
  - the files that every profile may read and write, and where it may connect;
  - its packages and their capabilities;
  - its embedded files, by path, including each file that an `embedFiles` pattern matched;
  - each profile, the default first, with its address, working directory, limits, `[daemon]` files, log rotation, log, and the entries it adds;
  - the `skate.toml` built into it.

  With `--format json`, all of this is in a `program` object beside the diagnostics. What the code itself can do, the databases it names, and the environment variables it reads are **(later)**, because a `.sk8r` doesn't record them yet.

  The check covers the bytecode's structure, including that each call passes as many arguments as the called function's signature takes. It doesn't yet cover the types of those arguments (a typed verifier **(later)**).
