# skate doc

**`skate doc src/lib/users.sk8`** prints the page of a file of your project, as Markdown, on standard output. Skate writes the page from the file's doc comments ([Doc comments](../language/doc-comments.md)). A file with no doc comments still has a page, which shows its signatures.

The project is the one that claims the file: the nearest `skate.toml` above it whose `source` folder holds it ([*Which project a file belongs to*](skate-toml.md#which-project)). The command first checks the project's whole code, as `skate check` does.

- **The page is named by the file's import path** from the project's source folder: `src/lib/users.sk8` is `lib.users`, and the entrypoint is `index`. A library's file is named as a project that depends on it imports it: `@acme.billing` for its `index`, and `@acme.billing.money` for an exported `money.sk8`. A file that the library doesn't export is named in the same way, with a line that says only the library's own files import it, and how.
- **The page has the file's `//!` first, then its items in sections.** It has these parts, in order:
  1. The title, which is the import path.
  2. The `import` line that names every export, or a line that says the file exports nothing.
  3. The `//!` text.
  4. A line of the sections, with every name linked to its heading.
  5. *Recipes*: the headings in the `//!`, and what's below them.
  6. *Types*, then *Functions and constants*, then *Errors*. A type's signature shows its fields, getters, setters, and alternatives. Its associated functions and `self` functions are beneath it.
  7. Where the page's source is.
- **Every heading has an id** that a link finds it by, written `{#id}` at its end. An item's id is its path in the file (`{#Redis.call}`). In a doc comment, write the id of each heading by hand. A heading without one is an error (E0770), and the fix makes an id from the heading's words. Two headings with the same id are an error too (E0771).
- **A `[Name]` link becomes a link to its heading:** `#Shelf` on the same page, and `lib/books.md#Loan` on another file's page. The link is relative to its own page (`../index.md#Shelf` from `lib/books.md`), because a project's pages are placed by their import paths, as the standard library's are. A link to a field, getter, setter, or alternative goes to its type. A link to an item of the standard library or a package is written as code that names it in full (`` `@skate.timestamp.Duration` ``), because its page isn't among the project's. A link to the published documentation is **(later)**.
- **`--top-heading <level>`** gives the title a level from 1 to 6 (`2` makes it `##`). Every other heading moves down with it, and stops at `######`. Use it to put a page inside a longer document.
- **`skate doc` writes a page only from a project with no problems.** If there's an error anywhere in the code or the `skate.toml`, a link that names nothing (L0012), or a broken example, the command reports it on standard error as `skate check` does, and prints nothing. The exit status is 1, as it is for a file that can't be read. If the error is in another file, the report says that it stops this page too.
- **If a path can't be documented, the exit status is 2**, and the error says what to give instead. This happens for a folder (for a project's folder, the error names its entrypoint), a file that isn't `.sk8`, a file outside any project, and a file outside its project's source folder. `-` is refused too: a page is named by where its file is, so `skate doc` reads no file from standard input. There's no `--format json` yet.

## The standard library's pages {#standard-library}

In a checkout of Skate, **`skate doc packages/skate/command.sk8`** prints the page of the standard-library file `@skate.command`. If no project claims a `.sk8` file, and the file is in a `packages/skate/` folder, it's the standard library's. That is the case in Skate's repository, because the `source` of its root `skate.toml` is `tools`. The command reads the file in place of the copy built into Skate. If this Skate wasn't built with that file, the command refuses it and says to build Skate again.

The page is like a project's page, with these differences:

- If the file's names are built in, its `import` line says "Built in: never imported."
- A link to another standard-library file goes to its page in `docs/<minor>/std/` (`http.md#Message.setHeader`).
- A file without a `//!` keeps a page written by hand, with no headings for its items. Until the file has a `//!`, a link to one of its items goes to the page (`http.md`).

**`make docs` writes every page that `skate doc` writes**, into `docs/<minor>/std/`. It runs `tools/docs/generate.sk8`, a Skate script. The script reads the standard library's pages from `docs/<minor>/contents.toml`, and runs `skate doc` for each file with a `//!`.

A test checks that every committed page is what `skate doc` writes now, and the pre-commit hook runs the test when a standard-library file changes. To change a page, change its file's doc comments, never the page itself.
