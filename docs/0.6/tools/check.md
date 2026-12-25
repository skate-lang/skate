# skate check

- **`skate check` runs four stages: validate, lint, fix, and format.** By default it changes nothing. **`--write`** applies the safe fixes and formats the files, then reports what's left. To turn a stage off, use **`--no-lint`**, **`--no-fix`**, or **`--no-format`**.

  **`skate check [paths…]`** checks the current folder by default:
  - If you give a project's folder, or its `skate.toml`, the command checks the project's own files: those under its `source`.
  - If you give any other folder, the command searches it for `.sk8` files. It leaves out a folder that holds a `skate.toml` of its own, which is another project.
  - If no project claims a file, the file gets a syntax check only ([*Which project a file belongs to*](skate-toml.md#which-project)).

  The command always reports errors. It fails on errors and warnings, not on notices. The formatter has no settings.

  `--write` applies a fix only when the fix can't change what the code means, such as removing an unused import. There's one exception: it moves a project to the running Skate (E0717), because nothing else lets the project run. `--write` reports that move by name, and doesn't count it among the fixes.
- **Validate asks "is this valid Skate?"; lint asks "is it good Skate?"** Lints run on a project with no errors, and report warnings about valid code that's probably wrong:
  - an import, a local, or a private declaration that nothing uses. A local is any name that a declaration, a destructuring, or an `is` or `match` binding gives. It's never a parameter, which belongs to a signature that the caller often decides;
  - a pure call whose value is thrown away (`name.trim();`);
  - `?? fail`, `?? continue`, or `?? break` that treats several kinds of failure alike;
  - a `match` arm that can never match;
  - changes to a loop's copy that are lost;
  - `[ ]` on entries that can be `null`;
  - a doc comment's link that names nothing;
  - a function that calls itself on every path, so it can never return (`total = (items) => total(items) + 1`, or a property that reads `self.` and its own name).

  Notices are hints. For example, `${` in a template is valid text (`$19.99`), but is often a JavaScript habit. The editors show both warnings and notices. There's no configuration file.
- **To allow a warning where you intend it, write a comment with its code and the reason:** `// allow L0002: kept for the next release`, on the line before or at the end of the line. An `allow` without a reason, or one that allows nothing, is itself a warning.
- **Diagnostics have three levels, each with its own codes:** an **error** (`E…`) fails the build, a **warning** (`L…`) comes from the linter, and a **notice** (`N…`) is a hint that never fails a build and needs no `allow`.
- **One mistake gives one report.** When Skate can't resolve a name, it doesn't report what depends on that name: a misspelt import is one error, not one for each use of its names. When an unknown name or member is used in several places, Skate shows it once, with a label at each place (`unknown name `Entry`, in 4 places`). The JSON output keeps one diagnostic per place, for editors. Other errors that read alike, such as two `break`s outside a loop, stay separate, because each is its own mistake.
- **Diagnostics have stable codes, labelled spans, and suggested code**, in human-readable and JSON form. `skate explain <code>` explains any code. **A code takes one of three forms**, in the JSON too:
  - Skate's own code is a letter and four digits (`E0304`).
  - A package's code comes from a check of its own that refused the program, and follows the package's name (`@acme.table/duplicateRoute`). `skate explain` says that the code is the package's, and that the package's documentation explains it beside the function that raises it.
  - The app's own code follows `app` (`app/unknownRole`) ([`refuse`](../std/diagnostics.md#refuse)). `skate explain` says that it's the app's.

  Explain pages that a package ships are **(later)**.
- **`skate check` refuses what the server couldn't serve**, so after a clean check the server doesn't refuse the shape of the app when it loads the program. It refuses:
  - an `app` that isn't an `Application`, or an `onRequest` that returns a `Result` (E0710);
  - an exported `main(request, response)` with no `app`, the shape that the server used to call (E0725). The error gives the line that serves it;
  - an `Application` in the entrypoint that has another name or isn't exported (E0726);
  - a function given to `Application.create` that takes a different context from the app's. The error names the hook and both types. If you write the context out as a record (`context = { db }`), it takes the type that the `onRequest` function names, because `onRequest` comes first;
  - a function the server calls that takes the context first, as code did before the context came last (E0772). The fix moves the context last in the function and its calls. Review the fix yourself: `--write` doesn't apply it.

  If an entrypoint has no trace of an application, `skate check` accepts it, because a library or a script has none. `skate serve` and `skate build` refuse it (E0727), and give the line to add, built from what the file has.
- **`skate check` doesn't check what the top-level constants compute**, because it runs none of them. That happens as the program loads. Examples are a top-level `try` that fails, a route table whose `finish()` finds two routes that conflict (E0692), and a library's own startup check that refuses the program ([`refuse`](../std/diagnostics.md#refuse)). `skate serve`, a reload, `skate test`, and `skate run` each stop there. They show the error as `skate check` shows its own, with the lines it's about.

## A built program {#built}

- **`skate check app.sk8r`** checks a `.sk8r` as `skate serve` would before running it, and reports what the program may do ([`skate build`](build.md) lists what's in the report). **It unpacks the file as `skate serve` does**, up to the size that the header records ([`[project] buildSize`](skate-toml/project.md#buildSize), up to the 4 GB that any `.sk8r` may hold). If a file unpacks to more than its header says, the command refuses it as damaged.

## Translations {#translations}

- **`skate check --translations[=missing|all] [--locale <tag>]… [--match <pattern>]… [prefix…]`** reports a program's translations, for translators and project leads. It writes the report on standard output beside the check, and keeps the check's exit status.

  **`missing`**, the default, lists each partial language's missing messages, by group. Each message has the locale it falls back to and the default's text:

  ```text
  pl (Polish): 2 of 4 messages missing
    i18n/pages
      welcome    ← en  Welcome, {$name}!
      signed-in  ← en  You're signed in, {$name}.
  ```

  **`all`** lists every message of each `--locale`: its own wording, or an arrow to where the wording comes from (`← fr`). It shows two or more locales side by side, so you can compare French and Canadian French at a glance.

  These options choose what the report shows:
  - **`--locale`** may be repeated. By default, `missing` reports every partial language, and `all` reports every served one.
  - **`--match`** keeps only the keys that match, written as the `.mf2` file writes them. `*` matches any characters, including dots, so `button*` and `button.*` both select the `button` section.
  - A word that names no file or folder is a prefix (`i18n/pages`), and chooses its group. By default, the report has every group that `addMessages` names.

  The command says so if a pattern matches nothing, if a locale isn't served, or if the program doesn't name a prefix. With `--format json`, the report is the document's `translations` object, and each message has the file and line that its text comes from.
