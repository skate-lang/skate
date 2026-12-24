# Unions, absence and type tests

## Unions and absence {#unions}

- A union is either literals of one primitive kind (`'pending' | 'paid'`) or **named types** (`Circle | Square`). `null` can join any union. Unions are structural; their members stay nominal. Unions of mixed primitive types aren't allowed (**provisional**).
- **A member every alternative has can be read through the union:** you can read `payment.holder` on `Card | Transfer` when both have a `holder`, field or property. Its type is the union of what each gives, which must itself be a valid union. Otherwise, test first with `is` or `match`. To read a member of a value that can be `null`, use `?.`.
- **You call a `self` function that every alternative provides in the same way**, and the value's type decides which one runs. Its parameters must be identical across the alternatives, because an argument has to suit whichever one runs. The return types need only make a union, as a field's do. You can't call a `mutable self` function through a union: narrowing gives a value, not a place to write the changed `self` back to.
- **An optional value is `T | null`.** There's no `T?`.
- **The order of a union's members doesn't change its type:** `NotFound | SimpleError` and `SimpleError | NotFound` are one type. Messages, hover, and the docs show a union in the order your code wrote it (the first order your files write, if they write it more than one way). If the checker works a union out, it shows the order of the union it came from. What's left after a test keeps its order. Two branches joined show the first branch's members first, with `null` last.

## Type tests {#type-tests}

- `is` tests a value against any alternative of its union. On a `Result`, `is` and `match` test the success and error types.
- **A record type written inline is a structural test**: `shape is { radius: integer }` and the arm `round: { radius: integer } =>` match a value that has each of its fields, holding a value of that field's type. A wider record matches too. A field of the right name that holds a `string` doesn't. The test binds and narrows the value as that record type, and where the test failed, the name has what's left.
  - **Among named types, the checker decides which have the fields.** On `Circle | Square`, `Circle` has `radius: integer` and `Square` doesn't. So the test is a test for a `Circle` (or for a subtype that has the fields, as when a `Base` is a `Wheel`), and after it fails `shape` is a `Square`. A `match` arm covers the alternatives that always have the fields, so `round: { radius: integer } =>` alone covers `Circle | Ring`. On `{ x: integer } | null`, the test means "isn't null".
  - **A `Json` or a type variable's value is checked as the program runs.** A `Json` is read as `readAs` reads it, and the narrowed name or the binding is the value read as the record (`if (event is { id: integer }) { return event.id; }`). Any other value is checked by what its fields hold (a `Json` passed as a type variable is read as one).
  - **What the test can't check is an error** (E0523). On a `Json`, that is a record type that isn't plain data. On a type variable, it is a field whose values don't show their type, such as an opaque type (`Timestamp`, held as its number), a function, or a generic type's arguments.
  - A record type that no alternative can have is a warning (L0022), because the test is always false.
- **A passing test narrows a name that can't change.** Where `x is T`, `x == null`, or `x != null` is known to hold, a constant or parameter `x` has the narrower type. This applies in:
  - an `if` block: `if (name != null) { greet(name); }`;
  - the statement of a postfix `if`: `return failed.status if (failed is HttpError);`;
  - the right of `&&`;
  - a ternary's branch: `(person is Admin) ? person.level : 0`;
  - a `match` arm: `match (payment) { Card => payment.lastFour, else => payment.reference }`.
- **Where a test is known to have failed, the name has what's left**, so a guard clause narrows the rest of the block. After `return response.setStatus(Status.notFound) if (user == null);`, `user` is a `User`. The same applies in:
  - an `else` branch;
  - the right of `||`;
  - a `match`'s `else`;
  - the rest of the block after a statement whose value is `user ?? return …`, a ternary with a branch that leaves (`(user == null) ? return … : …`), or a `match` whose arms for some types leave (the other arms' types remain).

  What's left must be a type. An `Error` that isn't an `HttpError` stays an `Error`, and a `Result` keeps its full type after one of its errors is ruled out.
- **Some names never narrow:** a `mutable` (it could change between the test and the use), `self` in a `mutable self` function, which is a `mutable` too, and a field (`user.displayName`). Copy the field into a constant, or name the value (below).
- If you handle `null` again where narrowing ruled it out, you get the same error as for any value that can't be `null` (`name ?? 'x'`, E0317). The message points at the test.
- **To name the value instead, bind it:** `if (find(id) is user: User) { greet(user); }`. This works for any value, not only a name. Bindings are allowed only in `if` and `while` conditions (and their `&&` chains).
- **There are no unchecked casts.** `as` only renames, in imports and destructuring. On a `Json` value, `.readAs(T)` reads it as a `T` or gives `null`.
