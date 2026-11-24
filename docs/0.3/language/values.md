# Values and bindings

- **Value semantics** for records, arrays and maps: assignment and argument passing copy (copy-on-write). Functions never modify their arguments; they return new values. There are no language-level references.
- **Bindings:** `constant` (deeply immutable) and `mutable`. Every binding is initialised; there is no `undefined`.
- **No shadowing**, including lambda parameters (**provisional**).
- Parameters, `match` bindings and `is` bindings are constants; loop variables say `constant` or `mutable`.
- **Closures** can read but not modify captured variables, and capture their values when created.
- **A file's top level** holds `import`, `type` and `constant` declarations. Top-level values are computed once per load (at startup, and on each reload) and shared read-only by all requests: a request that changes its copy of one (`mutable rows = allRows;`, then `rows.push(…)`) changes only its own. Their initialisers may do I/O and hold resource handles. The top level behaves like a function returning `Result<void, Error>`: `constant config = try loadConfig('config.json');`, where a failure stops that version from loading: the server doesn't start, or a reload keeps the version already serving.
- **Destructuring:** `constant { id, email } = user;`, renaming with `as` (`{ email as address }`), the rest of a record (`{ passwordHash, ...publicUser }`) and a map's entries in a `for` loop (`for (constant [key, value] in prices)`, becoming `{ key, value }` — see below). Arrays of unknown length destructure only in `match`.
- **Object literals** have a shorthand, `{ id }` for `{ id: id }`. **Spread:** `{ ...user, email: newEmail }`, `[...a, ...b]`.
