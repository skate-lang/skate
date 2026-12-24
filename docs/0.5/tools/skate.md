# skate

- **There's one command, `skate`**, with these commands under it: `init`, `check`, `test`, `serve`, `build`, `run`, `package`, `keys`, `explain`, `doc`, and `lsp`. Formatting, linting, and fixing are stages of `skate check`, not commands of their own.
- **`skate <command>` runs a separate program called `skate-<command>`.** It looks in `skate`'s own directory first, then on `PATH`. Other tools can therefore add commands, and you can replace any command.
