# Values and bindings

- **Value semantics** for records, arrays, and maps: assigning a value or passing it as an argument copies it (copy-on-write). Functions never modify their arguments; they return new values. There are no language-level references.
- **Bindings** (names for values): `constant` (deeply immutable) and `mutable`. Every binding is initialised; there is no `undefined`.
- **A binding with no annotation has its value's type**, except that a literal's type widens to its primitive.
  - `constant order = a.compare(b)` is an `Ordering`, while `mutable label = 'none'` is a `string`, so it can hold any text later.
  - A value that can be a literal widens too: `(early) ? 'a' : 'b'` is a `string`, and so is `found ?? 'equal'` when `found` is an `Ordering | null`.
  - You can only assign another `Ordering` to a `mutable` that holds an `Ordering`. If it must hold any text, annotate it: `mutable order: string = a.compare(b)`.
  - A record literal's fields follow the same rule.
- **No shadowing**, including lambda parameters (**provisional**).
- Parameters, `match` bindings and `is` bindings are constants; loop variables say `constant` or `mutable`.
- **Closures** can read but not modify captured variables, and capture their values when created.
- **A file's top level** holds `import`, `type`, and `constant` declarations.
  - Skate computes top-level constants once per load (at startup, and on each reload). Everything that runs later shares them read-only: code that changes its copy of one (`mutable rows = allRows;`, then `rows.push(…)`) changes only that copy.
  - Their initialisers may do I/O and hold resource handles.
  - The top level behaves like a function that returns `Result<void, Error>`: `constant config = try loadConfig('config.json');`. A failure there stops that version of the program from loading. The program doesn't start, or a reload keeps the version that's already running.
- **Destructuring:** `constant { id, email } = user;`. You can rename a field with `as` (`{ email as address }`), take the rest of a record (`{ passwordHash, ...publicUser }`), and destructure a map's entries in a `for` loop (`for (constant { key, value } in prices)`, see below). Arrays of unknown length destructure only in `match`.
- **Object literals** have a shorthand, `{ id }` for `{ id: id }`. **Spread:** `{ ...user, email: newEmail }`, `[...a, ...b]`.
