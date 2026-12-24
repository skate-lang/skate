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

- **`///` documents what's directly below it; `//!` at the top of a file documents the file.** A `////` rule is an ordinary comment, and tools never read a plain `//`. A `///` can document:
  - a top-level declaration (a type, a constant, or an associated or `self` function);
  - a field, getter, or setter of a declared record type;
  - an alternative of a declared union written as a name or a literal (a `///` above `| 'square'` documents `'square'`).
- **A doc comment that documents nothing is an error** (E0171), and `skate check --write` turns it into `//`. These document nothing:
  - a doc comment followed by a blank line, or on the same line as code;
  - one above a statement, an import, a declaration inside a function, or a member of an inline record type;
  - a `//!` after the file's first code.
- **The formatter keeps every doc comment directly above what it documents**, and puts each alternative of a documented union on its own line.
- **The text is Markdown (CommonMark)**, with no tags such as `@param`. The signature gives the types, and the prose says what a parameter means. Raw HTML in it will be shown as text, never rendered **(later)**: nothing renders documentation as HTML yet.
- **`[Name]` links to another item.** Name the item as the file's code would name it:
  - a name the file declares or imports, then members (`[Money.cents]`, `[Duration.toIso]`);
  - a full path to another file's exported item (`[@skate.http.Request]`, `[lib.money.add]`);
  - a whole file, by its id (`[@skate.http.sk8]`, `[lib.money.sk8]`).

  A link is a warning (L0012), with the nearest name as its fix, if it names nothing, or names an item that another file doesn't export. A link counts as a use of the import it goes through. Markdown's own links (`[text](https://…)`), code spans, and escaped brackets (`\[`) aren't checked.
- **`skate check` checks ` ```sk8 ` examples.** It checks each one as the top level of a test file of its own, so a top-level call such as `assert(…)` is allowed. What the documented file exports is in scope without an import; the example imports anything else it uses. `skate check` reports an example's errors where they are in the comment, once the rest of the code has none. A block in another language (` ```toml `, ` ```text `) isn't checked. Running examples as tests is **(later)**.
- **When you hover over a name in the editor, it shows what the name declares or refers to: its signature, then its doc comment.** This works on the declaration, on any use of it, and on a member read from a named value (`total.cents`). Anything else shows its type. A member read straight from a constructor call (`Money({ cents: 1 }).cents`) shows nothing yet **(later)**.
- **Every item that can be documented has an id** that stays the same from one version to the next: the file's import path, then the item's path in it (`@skate.http.Request`, `lib.money.Money.cents`). Some items have a special form:
  - a `self` function is under its type (`@skate.timestamp.Duration.toIso`), and a generic one is under its bound (`@skate.http.Message.setHeader`);
  - a setter is under its member (`lib.money.Money.cents.setter`);
  - a union alternative is as written (`@skate.http.BodyFormat.'json'`);
  - a hook is named by its operand types (`@skate.timestamp.@add(Duration,Duration)`).
- **A file's own id is its import path, then `.sk8`** (`@skate.http.sk8`, `lib.users.admin.sk8`), so it is never an item's: an `admin` exported by `lib/users.sk8` is `lib.users.admin`. For the same reason no top-level name can be `sk8`, exported or not (E0234), though a local, a parameter, or a field can.
- **Links resolve to ids**, and the documentation is extracted as JSON by id (`skate_semantics::docs_json`, a public interface versioned like the diagnostics JSON). [`skate doc`](../tools/doc.md) writes a file's page from its doc comments, for a project's file or the standard library's. Writing the JSON is **(later)**.
