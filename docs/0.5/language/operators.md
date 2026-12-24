# Operators and evaluation order

## Operator precedence (highest first) {#precedence}

| Level | Operators |
|---|---|
| Postfix | `()` call, `.`, `[ ]`, `?.`, `?.[` |
| Prefix | `-`, `try` |
| Multiplicative | `*` `/` `%` |
| Additive | `+` `-` |
| Fallback | `??` (right-associative, chainable) |
| Relational | `<` `<=` `>` `>=` `is` (not chainable) |
| Equality | `==` `!=` |
| Logical | `&&`, then `\|\|` |
| Ternary | `(c) ? a : b` (lowest; not nestable) |

`??` can't be mixed with `&&`, `||`, comparisons, or `==`/`!=` without parentheses: `(x ?? 0) > 5`. In PHP and JavaScript, `??` binds less tightly than comparisons, so either reading would surprise someone. An `is` binding is in scope for the rest of an `&&` chain and for the block the condition governs.

## Evaluation order {#evaluation-order}

**Skate evaluates expressions left to right, in the order written.** So a call with a side effect (a log line, a query, a `Shared` update) runs where it appears:

- **A record literal's fields** run in the order written. So do a constructor's (`Point({ y: next(), x: next() })` calls `next` for `y` first), and a spread and the fields after it. The defaults of the fields left out come after every field written, in the type's order, and then the setters ([*Field defaults*](records.md#field-defaults)). The record itself keeps its fields by name, which is why `Map(record)` is ordered by name.
- **A call's arguments**, named ones included, run in the order written, whatever order the parameters are declared in (`entry(level = count(), name = read())` runs `count` first). The defaults of the parameters left out come after every argument written, in the parameters' order.
- **Array items, template interpolations, and the two operands of an operator** run in the order written.
- **The receiver of a method call** runs before its arguments, a function value before its arguments, and a value before its index. In `x[k] = v`, `k` runs before `v`.

## Operators {#operators}

| Operator | Meaning |
|---|---|
| `+ - * / %` | Arithmetic (types can define them with `@add`, `@subtract`, …) |
| `== !=` | Structural equality (not overridable) |
| `< <= > >=` | Comparison (types define it with one `@compare` hook) |
| `&&` `\|\|` | Logical and/or, on booleans only (no `!`: write `x == false`) |
| `(c) ? a : b` | Ternary |
| `??` | Fallback for `null` or a failed `Result` |
| `try` | Pass a failure on to the caller |
| `?.` `?.[` | Null-safe access |
| `=` and `+= -= *= %=` | Assignment and compound assignment, on `mutable` bindings (there is no `/=`) |
| `=>` | Lambda body; `match` arm |
| `...` | Spread and rest |
| `\|` | Union of types; several types or literals in a `match` arm |
| `$Name` | Type variable; `{$name}` is a template placeholder |
| `@name` | Hook, a function that the language calls for you; at the start of an import path, a package namespace (`@skate.http`) |
