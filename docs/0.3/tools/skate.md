# skate

- **One command, `skate`**: `init`, `check`, `test`, `serve`, `build`, `run`, `package`, `keys`, `explain`, `doc` and `lsp`. Formatting, linting and fixing are stages of `skate check`, not commands of their own. `skate <command>` runs a separate program called `skate-<command>` (from `skate`'s own directory first, then `PATH`), so other tools can add commands, and any command can be replaced.
