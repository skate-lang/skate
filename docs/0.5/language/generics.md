# Generics

<!-- fragment: lines from different files, shown together -->
```sk8
constant first = (items: $Item[]): $Item | null => items[0];    // $Item inferred
export constant fetchAll = (self: Database, $Row: type extends Data, query: Sql): Result<$Row[], DatabaseError | DecodeError> => native;
constant user = try db.fetchOne(User, query);                          // a type passed as an argument
type Page<$Item> = { items: $Item[], total: integer };
```

- **Type variables start with `$`.** How you declare one depends on where it appears:
  - If it appears in a parameter's type, its use declares it. Skate infers it from the arguments, or from a left-out parameter's default (below).
  - If it only appears in the return type, declare it as a `$Name: type` parameter. You then pass the type as an ordinary argument: a bare type, `T[]`, or `T | null`. There are no `<…>` type arguments on calls.
- **A type variable bound by an argument's type can also be used as a type** (`Json.decode($Data, text)` in `open = (self: Box<$Data extends Data>, …)`). Each call passes the type it's bound to there, and a closure made for one type keeps it. There are two limits:
  - A function can't pass on a variable it only knows from an argument's type, unless it writes the variable as a type argument itself (E0354).
  - A function that needs such a variable can't be used as a value or implement an abstract function, because no call would pass it there (E0355).
- **Skate can infer a type variable from a left-out parameter's default**, if it can't infer it from anything written in the call. `wrap('a')` for `(label: string, item: $Item = {})` makes `$Item` the type `{}`.
  - **The arguments come first.** If Skate can infer a variable from an argument's type, it doesn't use the default. A default that doesn't fit the type inferred from the arguments is refused (E0356).
  - **Skate infers nothing from a lambda's unannotated parameter**, so the parameter takes its type from the default. In `describe((item) => …)` for `(show: (item: $Item) => string, item: $Item = { id: 7 })`, the lambda's `item` is a `{ id: integer }`. Skate does infer the variable from an annotated parameter, `(item: User) => …`, or from what the function returns, as from any argument.
  - **A default that uses an earlier parameter takes the type that parameter has in the call.** With `(first: $First, second: $Second = first)`, `$Second` is `integer` in a call that gives `first` an integer.
  - A variable that Skate can't infer from an argument or a default is still an error (E0405). The error names the lambda's parameter that needs a type, when there is one.
- **A `$Name: type` parameter can have a default**, a type written as the argument would be: `($Row: type extends Data = type { id: integer }, text: string)`. A call that leaves the parameter out passes the default as if it had written it, so `read(text = '{"id": 7}')` reads a `{ id: integer }`. The call then gives the parameters after it by name.
  - The default is one type for every call, so it names no type variable (E0359).
  - It has to fit the parameter's `extends`, which Skate checks where the default is written (E0416).
  - The standard library uses this in `Routes.create($Context: type = type {})`: routes whose handlers take no context are `Routes.create()`.
- **To write a record type inline as an argument, put `type` in front:** `Json.decode(type { id: integer }[], text)`. You don't have to declare the type first. In an argument, braces alone are a record value. The keyword tells the reader (and the editor) that these braces are a type, without knowing what the function takes.
  - The one `type` covers what follows the braces (`[]`, `| null`). Braces inside it, or anywhere else a type is written (an annotation, after `is`), are a type already and take no `type`.
  - Braces without it get E0430, and a `type` that isn't needed gets E0165. `skate check --write` fixes both.
  - A generic type such as `Page<User>` can't be an argument, because `<` is a comparison there. Give it a name first, `type UserPage = Page<User>;` (E0166).
- **A generic function used as a value takes its types from where it goes.** `[1, 2].map(show)` uses `show` with its `$Shown` as `integer`, because `map` wants an `(item: integer) => …`. `constant one: (value: integer) => string = show;` works the same way. Skate checks each type against the variable's `extends`, as it does for a direct call. Where Skate can't infer the types (`constant kept = show;`), it's an error (E0432) that suggests an annotation. A value can't stay generic and choose its types at each call.
- **A generic record type** declares its variables in `<…>` and stands for a type wherever the body names them. You construct it like any other, `Page({ items: [1], total: 1 })`.
  - **The type arguments come from the value's own fields.** An `integer[]` where the declaration has `$Item[]` makes it a `Page<integer>`, so there are no `<…>` arguments at the construction either.
  - Sometimes Skate can't infer them from the value: the array is empty, or no field uses the variable. Then the type arguments come from the type the value is used as: an annotation, a parameter, or a return type.
  - **Every variable the body uses must be in that `<…>` list** (E0352), because a use writes them by position. An abstract function can't have a type variable of its own yet.
- **An alias may take type arguments:** `type Step<$Context> = (context: $Context, count: integer) => integer;`. `Step<string>` *is* that function type with `string` where `$Context` was, and the two are interchangeable both ways. A function written out in full is a `Step<string>`, and a `Step<string>` goes wherever the full type is expected.
  - There is nothing to construct, so you can't call the name (`Step(value)` is E0764). Give the type in an annotation instead.
  - Type arguments don't change which declarations are aliases. A declaration whose type is a record body, `native`, or `opaque(…)` declares a type of its own. Any other is an alias, with or without variables.
  - **Every variable must be used** in the type (E0763). One it doesn't mention would make `Step<string, integer>` and `Step<string, boolean>` the same type.
  - An alias **can't refer to itself**, at any depth (`type Nested<$Item> = $Item | Nested<$Item>[];` is E0301). A record type can.
  - An alias's variables **have no defaults** (E0353).
  - You write an alias with **one argument per variable**. Otherwise the message says how many it takes (E0303).
  - **A message shows an alias as the code it's about wrote it**, `Step<string>` rather than the function type. An alias written in the definition being checked comes before another name for the same type written elsewhere. Where the difference is inside the type, the message also says what the alias stands for ("`Step<string>` is `(context: string, count: integer) => integer`").
  - When you hover over a value whose type is an alias, the editor shows both. Go-to-definition on the name reaches the alias.
- **A type variable may have a default**, used where the type is written without that argument. With `type Page<$Item, $Meta = {}>`, `Page<integer>` is `Page<integer, {}>`.
  - A default may name an earlier variable (`type Pair<$Key, $Value = $Key>`).
  - Arguments are given by position, so only trailing variables can have a default. An alias can't have one (E0353), because all its arguments are written where it's used.
  - The standard library uses this in `Request<$Params = {}>`: a request no route has matched is plain `Request`.
- **A call takes a type variable's default too, for a variable that Skate can't infer from the call**: no argument, no left-out parameter's default, and not the type the result is expected to have. The function's result type must pass that variable where the type has a default. With `createShown = (show: (item: $Item, meta: $Meta) => string): Shown<$Item, $Meta>` and `type Shown<$Item, $Meta = {}>`, `createShown((item: integer) => …)`, whose function leaves off `meta`, is a `Shown<integer>`. A lambda that takes the parameter but doesn't annotate it still needs its type written (E0405).
- **A generic record is a subtype of what it extends, with its own arguments put in.** Where `type Page<$Item> extends Listing<$Item>`, a `Page<integer>` is a `Listing<integer>` (not a `Listing<string>`). A `Box<integer>` is a `Base` when `Box<$T> extends Base`.
- **Constraints use `extends`**, with a type or a set of hooks, which are functions that the language calls (`$Item extends { @compare }`), written where the variable first appears. A type can list hooks for reuse: `type Ordered = { @compare };`.
  - Named types satisfy anonymous shape constraints, and types that list hooks, structurally. Built-in types have their operators' hooks (an integer has no generic `@divide`, because `7 / 2` is a `decimal`).
  - Inside the function, values of the variable support the operators its hooks name, on two values of the variable's type.
- **The type system is deliberately small.** Aliases may take type arguments, but nothing computes types. There are no conditional or mapped types and no `keyof`. There are no conditions on types, no recursion through them, and no looking inside one.
