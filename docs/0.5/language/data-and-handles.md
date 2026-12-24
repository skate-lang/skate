# Data and handles

- **`Data`** means plain data that Skate can decode and encode automatically: numbers, strings, booleans, literal types, `null`, and arrays, unions, and records of those.
  - Every such type is `Data` without declaring it. You use `Data` as a constraint (`$Row: type extends Data`).
  - A type with a function, `Set`, `Iterator`, or handle anywhere inside isn't `Data`.
  - **A `Map` with `string` keys is `Data` to JSON and TOML only**, as an object ([`@skate.json`](../std/json.md)) or a table (`@skate.toml`). A database row, a form, environment variables, and a program's own `extends Data` refuse it, because none of them has a form for a map.
  - `Json` (any JSON value, [`@skate.json`](../std/json.md)) is `Data` too.
  - A `Secret` (below) can be read but never written.
  - `==` is always structural, including the runtime type tag.
- **`Secret<$Value>`** holds a sensitive value; see [*Secrets*](../std/secret.md#secrets).
- **Resource handles** (`Database`, …) are opaque standard-library types. If you copy a handle, both copies share the resource. Handles are lazy ([The request lifecycle](../tools/request-lifecycle.md)).
