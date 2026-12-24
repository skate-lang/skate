# Keywords and reserved words

- **Keywords as names:** you can use keywords and reserved words where a name is always reached through `.`. These places are field names and object keys (`{ class: 'card' }`, `routes.match`), associated declarations (`Routes.match`), and `self` functions (`constant match = (self: Routes, request: Request) => …`). Anywhere else, a keyword can't be a name.
- **`property`, `getter`, and `setter` are keywords only where a declaration starts:** `property` at a file's top level, and `getter` and `setter` at the start of an entry in a record type's body. They stay usable as names elsewhere. In that position `setter` is reserved until setters are built (later).
- **Reserved words**, each with a helpful error: `public`, `private` (for private fields, later), `protected`, `final`, `discard`, `class`, `elseif`, `elif`, `new`, `async`, `await`, `typeof`, and `where`. Words and symbols from other languages (`const`, `let`, `function`, `throw`, `try { }`, `->`, `and`, …) aren't reserved, but the compiler recognises them and suggests the Skate form.

## Keywords {#keywords}

| Keyword | Meaning |
|---|---|
| `constant`, `mutable` | Immutable and mutable bindings |
| `type` | Declares a type: a record, a union or an abstract type |
| `extends` | Inherits fields and abstract functions; also a generic constraint |
| `export`, `import` | Make a top-level declaration importable; import names from another file |
| `as` | Renames, in imports and destructuring |
| `if`, `else` | Conditionals; also postfix `if` on a single control-flow statement |
| `match` | Exhaustive branching on values and types |
| `for`, `in` | Loops over anything with an `@iterate` hook |
| `while` | Loops while a condition holds |
| `continue`, `break` | Loop control |
| `defer` | Runs a statement when its block ends, on every way out |
| `return` | Returns from a function (always explicit, except in expression lambdas) |
| `try` | Passes a failed `Result` on to the caller |
| `fail` | Returns an expected error from a function that returns a `Result` |
| `true`, `false`, `null` | Booleans and the single "no value" |
| `is` | Tests a value's type; with a binding, `x is admin: Admin`, names the narrowed value |
| `void`, `never` | No return value; no possible value |
| `self`, `Self` | A `self` function's first parameter; in a type's abstract functions, the extending type |
| `property` | Declares a computed member of a type without a record body: `property length = (self: bytes): integer => …` |
| `getter` | A computed member in a record type's body; with no function, a required getter |
| `setter` | **(later)** Runs when a member is assigned. A stored field's setter gives back the value to store, and a getter's setter changes the record |

`panic`, `ok`, and `failure` are built-in functions, not keywords. `sql` and `html` are ordinary imported names.
