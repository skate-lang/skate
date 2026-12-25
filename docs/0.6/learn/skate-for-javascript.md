# Skate for JavaScript and TypeScript developers

Skate reads a lot like TypeScript. It has `constant` and `mutable`
bindings, arrow functions, `?.` and `??`, backtick templates, and
`describe` and `assertEqual` in tests. Where Skate is close to JavaScript
but not the same, the difference is easy to miss, so this page lists the
differences. Most of them come from two rules: **every function's name
starts with a verb**, and **there is one way to write each thing**. The
compiler knows most of the JavaScript spellings below and suggests the
Skate one, usually as a fix that `skate check --write` can apply.

[*The language*](../language/syntax.md) is the full description of the language.
Each row here is a pointer into it, not a definition.

## Syntax {#syntax}

| JavaScript / TypeScript | Skate | Why |
|---|---|---|
| `const total = 0;` | `constant total = 0;` | |
| `let count = 0;` | `mutable count = 0;` | |
| `function area(c) { … }` | `constant area = (c: Circle): float => { … };` | Functions are values; parameters and results are typed. |
| `` `Hello ${name}` `` | `` `Hello {name}` `` | An interpolation is `{…}`; `$` is for type variables (`$Item`). |
| `!user.active` | `user.active == false` | There's no `!`: a negation is easy to miss when reading. |
| `a === b`, `a !== b` | `a == b`, `a != b` | Skate has no loose equality, so there's no second form. |
| `undefined` | `null` | There's one absent value. |
| `if (items.length)` | `if (items.length > 0)` | A condition is a `boolean`: there's no truthiness. |
| `new User({ id: 1 })` | `User({ id: 1 })` | A type's name builds a value of that type. |
| `this.name` | `self.name` | A `self` function names its value as its first parameter. |
| `throw new NotFound()` | `fail NotFound({ … });` | A failure is a value of a function's `Result` type. |
| `try { … } catch (e) { … }` | `try load(id)`, `.catch((error) => …)` | `try` passes a failure on; `.catch` handles it. |
| `async` / `await` | (none) | A call that does I/O returns when it's done. |
| `value as User` | `if (value is User) { … }` | There are no unchecked casts; `as` only renames. |
| `typeof value === 'string'` | `value is string` | `typeof` is reserved. |
| `items.forEach((item) => …)` | `for (constant item in items) { … }` | A loop is a `for`. |
| `x /= 2` (on an integer) | `x = x.divideWhole(2)` | `7 / 2` is the `decimal` `3.5`, so there's no `/=`. |
| `Math.trunc(7 / 2)` | `7.divideWhole(2)` | Whole-number division, rounded towards zero. |

## Names {#names}

| JavaScript / TypeScript | Skate | Why |
|---|---|---|
| `text.includes('a')` | `text.contains('a')` | |
| `items.includes(x)`, `set.has(x)` | `items.has(x)`, `set.has(x)` | Arrays, `Map`s and `Set`s are searched with `has`. |
| `map.get(key)` | `map[key]`, or `map.lookup(key)` for a `Result` | |
| `map.delete(key)`, `set.delete(x)` | `map.remove(key)`, `set.remove(x)` | |
| `map.size`, `set.size` | `map.length`, `set.length` | The number of items is `length`, everywhere. |
| `map.keys()`, `map.values()` | `map.keys`, `map.values` | Properties: facts about the value, read without `()`. |
| `text.slice(a, b)`, `text.substring(a, b)` | `text.slice(a, b)` | Counted in code points, as `length` is, not UTF-16 units: `'a😀b'.slice(1, 2)` is `'😀'`. No negative indexes: `text.slice(0, text.length - 1)`, not `slice(0, -1)`. A slice can still split a grapheme (what a reader sees as one character), such as a flag. |
| `items.unshift(x)` | `items.insert(0, x)` | |
| `items.splice(…)` | `items.remove(i)`, `items.insert(i, x)`, `items.slice(a, b)` | |
| `parseInt(text)` | `integer.parse(text)` | It gives a `Result`: the text may not be a number. |
| `JSON.parse(text)` | `Json.decode(Order, text)` | The text is read into a type, and checked. Use `Json.decode(Json, text)` for any JSON. |
| `JSON.stringify(order)` | `Json.encode(Order, order)` | The value is written as the type you name, with only the fields that type lists. |
| `payload.user.name` (parsed JSON) | `payload['user']?.['name']` | A bracket is a lookup that may find nothing. |
| `payload.price as number` | `payload['price']?.readAs(decimal)` | `readAs` checks the value, and gives `null` when it isn't that type. |
| `Date.now()` | `Timestamp.now()` | |
| `crypto.randomBytes(32)` | `bytes.generateRandom(32)` | |
| `crypto.timingSafeEqual(a, b)` | `isEqualInConstantTime(a, b)` | |
| `crypto.createHmac('sha256', key)…` | `computeHmac(key, data, 'sha256')` | |
| `text.match(/[0-9]+/)` | `` regex`[0-9]+`.matchFirst(text) `` | Also `matchWhole` and `matchAll`. |
| `params.getAll('tag')` | `query.getAll('tag')`, `headers.getAll('cookie')` | The same name. |
| `db.query(…)`, `rows[0]` | `` db.fetchAll(Row, sql`…`) ``, `` db.fetchOne(Row, sql`…`) `` | `execute` runs a query for what it changes, and `fetch…` runs one for its rows. |
| `console.log(x)` | `print(text)` in a script; a `Response` in a handler | |
| `it('works', () => …)` | `test('works', () => …)` | |
| `expect(a).toBe(b)` | `assertEqual(a, b)` | |

## The same as JavaScript {#the-same}

These names don't start with a verb. Skate keeps them because JavaScript
readers know them, and no verb-first name reads better: `indexOf`,
`lastIndexOf`, `some`, `every`, and a `Set`'s `union`, `intersection`, and
`difference` (as in ES2025). Conversions keep JavaScript's shape too.
After `to` comes what a value becomes (`toUpperCase`, `toFixed`, `toHex`,
`toIso`). For the other way, after `from` comes what the value is read
from (`Duration.fromSeconds`, `bytes.fromHex`).
