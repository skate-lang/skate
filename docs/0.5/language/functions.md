# Functions

<!-- fragment: uses the document's example types without declaring them -->
```sk8
export constant createUser = (db: Database, email: string, role: Role = 'member'): Result<User, CreateUserError> => ok(User({ email, role }));
createUser(db, 'ann@example.com', role = 'admin');
constant emails = users.filter((user) => user.active).map((user) => user.email);
```

- **Arrow syntax only**, bound with `constant`. The return type follows `:`. Top-level functions are fully annotated. Returns are explicit, except in expression lambdas. A lambda is a function written as a value, such as `(user) => user.active`. Parameters are always in parentheses.
- **Parameters** can have defaults, which Skate evaluates only when the argument is left out. Skate can infer a [type variable](generics.md) from a left-out parameter's default, if it can't infer it from anything else in the call. Parameter names are part of an exported function's interface.
- **Named arguments**, `name = value`, come after positional ones, in any order. You can use them only on direct calls to a declared function (**provisional**).
- **Unused results:** ignoring a `Result` is an error. Ignoring the result of a pure call is a lint warning.
- **`self` functions** (methods, in other languages) have `self` as their first parameter and are called with `.`: `circle.area()`. You declare them where their type is declared (the type's file, or the block of a local type), and they're available wherever the type is. `x.f(args)` calls a `self` function if there is one, otherwise a function-typed field.
- **One `self` function for a type and its subtypes:** `constant renumbered = (self: $E extends Entity, id: integer): $E => …;`. `$E` is whichever type you call it on, so a `User` gets a `User` back and you can keep chaining calls.
  - `Entity` must be declared in the same file, at the top level.
  - Inside the function, `$E` has what `Entity` has. The only values sure to be a `$E` are the one passed in and copies of it (`mutable copy = self;`), so returning an `Entity` or a spread is refused.
  - The function takes its name on `Entity` and on everything that extends it.
- **Properties** are facts about a value, read without `()`: `items.length`, `user.fullName`. You declare one with `property`: `export property fullName = (self: User): string => self.first + ' ' + self.last;`. A property is otherwise a `self` function with no other parameter.
  - A property can't return a `Result` or change its value. It shares the one-name-per-member rule with fields and `self` functions.
  - Built-in types have `length` (strings, arrays, maps, sets, and `bytes`) and `byteLength` (strings).
  - A record type declares its computed members as getters in its body instead ([*Getters, setters and private fields*](records.md#getters-and-setters)). `property` is for types without a record body.
- **Every function's name starts with a verb** that says what it does (`fetchOne`, `readAs`, `isEqualInConstantTime`, `divideWhole`). Nouns belong to types, fields, and properties (`keys`, `received`, `length`).
  - A conversion is a verb by convention: `to` or `from` followed by what it converts to or from (`toHex`, `toIso`, `fromSeconds`, `Json.fromData`), never the bare word.
  - The standard library follows this rule, and a test checks it. It keeps a few names that every reader knows: `Timestamp.now()`, `indexOf`, `lastIndexOf`, `some`, `every`, and a `Set`'s `union`, `intersection`, and `difference`.
  - A name the library had before the rule (`db.one`, `it`, `quotient`) is an error whose fix is the new name.
  - Skate doesn't check your own code for this, but your code reads best if it follows the same rule.
- **Associated functions and constants** belong to a type: `export constant Circle.fromDiameter = (…) => …;`, called as `Circle.fromDiameter(4.0)`.
- **Hooks** (`@name`) are functions the language calls for you: `@add` `@subtract` `@multiply` `@divide` `@remainder` `@negate` `@compare` for operators, `@toString` for text templates, `@iterate` for `for`, and `@get`/`@set` for `[ ]`. **You never call a hook by name**: write `a + b`, not `a.@add(b)`.
  - **Their shapes are fixed.** An operator hook takes its operands (`@compare` returns an `Ordering`, `'less' | 'equal' | 'greater'`, and none returns a `Result`). `@toString` is `(self: T): string`, and `@iterate` is `(self: T): Iterator<Item>`. `@get` is `(self: T, key: K): Result<V, MissingKey | IndexOutOfRange>`, and `@set` is `(self: mutable T, key: K, value: V): void`.
  - **There is no hook for decoding or validation.** An associated function (declared on the type itself; a static method, in other languages) that returns a `Result` builds a validated type (`Email.parse(text)`), so a value of the type is valid by construction.
  - **A hook belongs to a type it works on, and is declared in that type's own file.** An operator hook goes in the file of one of its operand types; every other hook goes in the file of its `self` type. It applies wherever values of that type reach, whether or not it's exported.
  - **You never import a hook:** what `a + b` means never depends on which files are imported.
  - For an operator between two types you don't own, declare a record type of your own that wraps one of them. Every non-operator hook already required this.

## Function values {#function-values}

<!-- fragment: uses the document's example types without declaring them -->
```sk8
type Visit = (user: User, position: integer, total: integer) => string;
constant greet: Visit = (user) => `Hello, {user.email}`;
greet(user, 1, 3);
```

A function is a value, and its type is written `(name: Type, …) => Result`.

**A function that takes fewer parameters fits a function type that passes more.** When it's called, the arguments it doesn't take are dropped: `greet` takes only the `user`. The parameters it does take are the type's first ones, in order, so it can leave off only the last ones. A lambda's parameters without a type take the type at their place, as `user` takes `User`. This holds wherever a function value meets a function type: an argument, a binding, a field, a returned value, a member of a union, or an alias such as `Visit`. It holds for a named function as for a lambda.

A function that takes **more** parameters than the type passes doesn't fit (E0304), even when the extra ones have defaults. A call through a function value fills no default, so nothing would give those parameters a value.

So a callback leaves off what it doesn't need, rather than naming arguments it ignores. Skate checks the ones it takes by place, which catches a function written for another order.
