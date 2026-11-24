# Doc comments

```sk8
//! Money amounts and the arithmetic on them.

/// An amount in one currency, in its smallest unit.
export type Money = {
    /// The amount: `1250` is $12.50.
    cents: integer,
    /// The ISO 4217 code, such as `'USD'`.
    currency: string,
};
```

- **`///` documents what's directly below it; `//!` at the top of a file documents the file.** A `///` can document a top-level declaration (a type, a constant, an associated or `self` function), a field, getter or setter of a declared record type, and an alternative of a declared union written as a name or a literal (a `///` above `| 'square'` documents `'square'`). A `////` rule is an ordinary comment, and tools never read a plain `//`.
- **A doc comment that documents nothing is an error** (E0171): one followed by a blank line, on the same line as code, above a statement, an import, a declaration inside a function or a member of an inline record type, or a `//!` after the file's first code. `skate check --write` turns it into `//`. The formatter keeps every doc comment directly above what it documents, and puts each alternative of a documented union on its own line.
- **The text is Markdown (CommonMark)**, with no tags such as `@param`: the types are in the signature, and what a parameter means goes in the prose. Raw HTML in it will be shown as text, never rendered **(later)**: nothing renders documentation as HTML yet.
- **`[Name]` links to another item**, named as the file's code would name it: a name the file declares or imports, then members (`[Money.cents]`, `[Duration.toIso]`), a full path to another file's exported item (`[@skate.http.Request]`, `[lib.money.add]`), or a whole file, by its id (`[@skate.http.sk8]`, `[lib.money.sk8]`). A link that names nothing, or names another file's item that file doesn't export, is a warning (L0012), with the nearest name as its fix. A link counts as a use of the import it goes through. Markdown's own links (`[text](https://…)`), code spans and escaped brackets (`\[`) aren't checked.
- **` ```sk8 ` examples are checked by `skate check`**, each as the top level of a test file of its own (so a top-level call such as `assert(…)` is allowed), with what the documented file exports in scope without an import; anything else it uses, it imports itself. Its errors are reported where they are in the comment, once the rest of the code has none. A block in another language (` ```toml `, ` ```text `) isn't checked. Running examples as tests is **(later)**.
- **Hovering over a name in the editor shows what it declares or names: its signature, then its doc comment**, on the declaration, on any use of it, and on a member read from a named value (`total.cents`); anything else shows its type. A member read straight from a constructor call (`Money({ cents: 1 }).cents`) shows nothing yet **(later)**.
- **Every item that can be documented has an id** that stays the same from one version to the next: the file's import path, then the item's path in it. A file's own id is its import path then `.sk8` (`@skate.http.sk8`, `lib.users.admin.sk8`), so it is never an item's: an `admin` exported by `lib/users.sk8` is `lib.users.admin`. For the same reason an export can't be named `sk8` (E0234), though a local, a constant the file doesn't export or a field can. `@skate.http.Request`, `lib.money.Money.cents`; a `self` function under its type (`@skate.timestamp.Duration.toIso`, a generic one under its bound: `@skate.http.Message.setHeader`), a setter under its member (`lib.money.Money.cents.setter`), a union alternative as written (`@skate.http.BodyFormat.'json'`), a hook by its operand types (`@skate.timestamp.@add(Duration,Duration)`). Links resolve to ids, and the documentation is extracted as JSON by id (`skate_semantics::docs_json`, a public interface versioned like the diagnostics JSON). [`skate doc`](../tools/doc.md) writes a standard-library file's page from its doc comments; writing the JSON, and pages for a project's own files, are **(later)**.
