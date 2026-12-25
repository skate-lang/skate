# Records

```sk8
type User = { id: string, email: string, displayName: string | null };
type Admin extends User = { permissions: string[] };
```

- Named record types are **nominal**: two types with different names are different types, even with the same fields. Each value carries a runtime type tag. Anonymous records are structural: only their fields count.
- **`type Point = { … };` is the one spelling of a record type's declaration.** Parentheses only group. So a body in them, `type Point = ({ … });`, is refused (E0233) with a fix that removes them; it isn't read as an alias of a record with no name. The same goes for `native` and `opaque(…)`.
- **Every encoder takes the type it writes, first, and writes exactly that type's fields.** `Json.encode(Public, user)` mirrors `Json.decode(Public, text)`. So do `Json.fromData(Public, user)`, `message.setJson(Public, user)`, `message.setForm(Public, user)`, and every `sendJson` (`socket.sendJson(Public, user)`, `groups.sendJson(name, Public, user)`).
  - **What leaves the program is the type written at the call, never whatever the value happens to hold.** A `User extends Public` written as `Public` leaves out the fields only `User` has. A value held as `{ name: string }` with a `passwordHash` writes `type { name: string }`'s `{"name":"ann"}`.
  - **In a union, a record is written as the member it is.** If it isn't one, it is written as the nearest named type it extends (`Public | User` writes an `Admin extends User` as a `User`), or else as an anonymous member. To write a subtype's fields, name that type, or a union of the subtypes.
  - A call that leaves the type out is E0419, and `skate check --write` names the value's own type.
  - **A generic wrapper takes the type as a parameter**, as decoding does: `($Body: type extends Data, value: $Body) => Json.encode($Body, value)`.
  - **Where there's no call to write a type at, Skate writes the type the program holds the value as.** These places are a JSON `<script>` interpolation, `Map(record)` and so `Query(record)` and `Headers(record)`, and a value shown in a log or an error's report inside a named type whose field is the narrower type.
  - A record can't fill a SQL or `redis` interpolation at all (E0662, E0698).
- **`==` compares the whole value**: the runtime tag and every field it holds. A value held as an anonymous record type can hold more fields than the type lists, so a `User` held as `{ name: string }` isn't equal to `{ name: 'ann' }`.
  - `==` or `!=` with an anonymous record type on either side is a warning (L0021). Compare the fields you mean, `user.name == 'ann'`, or first convert both sides to a named type, whose values hold only the fields it declares. Named types don't warn.
- **Construction:** `TypeName(value)` checks a value against the type and tags it: `NotFound({ id })`, `User(draft)`. An untyped literal is tagged where the expected type is a named record. For your own types, `TypeName(value)` only constructs: the value must already have the type's shape, because there's no conversion hook. Passing a value that already is the type (`User(admin)`) is an error.
- You still write a field that can be `null`, `displayName: null`, unless the type gives it a default (*Field defaults*, below).
- **`extends` adds fields and inherits abstract functions**, from one parent or several. It's data only: there are no classes, methods, or behaviour inheritance. Recursive types are allowed.
  - A subtype has every field of its parents, with their types. Declaring one again is refused (E0232), except with the same type and a new default (*Field defaults*).
  - Two parents may share a field only if it has the same type in both (E0321).
- **One name, one member.** A type's fields, `self` functions, properties, and associated declarations share one set of names, so `value.name` and `Type.name` each mean one thing.
  - **This counts both ways through `extends`** (E0215): a type can't declare a member beside a field it inherits, nor a field beside a member it inherits. Without the rule, the second case would be easy to miss, because a field doesn't replace the parent's function. The name would give the field when read on the subtype, and call the function when the same value is passed as the parent. With a `property`, the two aren't even spelled differently.
  - To let a subtype answer a name its own way, put an **abstract function** on the parent. Shadowing the name doesn't do it.
  - The rule holds inside the standard library. A `self` function declared for a type's subtypes (`self: $M extends Message`) takes the name on every one of them.
- `type A = B` is an alias: another name for the same type, interchangeable with it. An alias may take type arguments, `type Step<$Context> = …` (see [*Generics*](generics.md)). To declare a new type of its own, use a record body, or `opaque(B)` below.

## Field defaults {#field-defaults}

```sk8
type Settings = {
    theme: 'light' | 'dark' = 'light',
    pageSize: integer = 20,
    title: string,
};

constant settings = Settings({ title: 'Guestbook' });   // theme: 'light', pageSize: 20
```

- **`field: T = value` gives a field a default: the value it has when it's left out.** You must write every other field, even one that can be `null` (E0305). `| null` says only that the field may hold `null`; a field that may be left out is `note: string | null = null`. You always write the type (E0172).
- **Wherever a value is built, a field left out takes its default:**
  - a record literal given to `Settings(…)`, an annotation, an argument, or a return;
  - `Settings(draft)` from a record that lacks the field (one the record has is copied, so `Settings(draft)` and `Settings({ title })` agree);
  - a literal whose spreads don't bring the field (`{ ...overrides, title }`). A spread of a value that has the field always brings it, so copying a value never resets a field to its default.
- **A default is any expression of the field's type, and Skate runs it each time the field is left out**, as it does a parameter's default. It never runs when the field is given, and never just once at load.
  - It sees the file's top level (its constants, functions, and imports). It doesn't see the record's other fields (E0230): to work a member out from the others, write a getter. A default that takes `self` is E0229.
  - It doesn't see anything local to where the type is written.
  - It can't fail (E0513): write `?? …` for a value that might be missing.
  - **The fields written run first, in the order written; then the defaults of those left out, in the type's order; then each field's setter.** A default passes through the setter like any value.
- **Decoding uses defaults too**, because decoding builds a value. This covers JSON and `readAs`, a form, a query, the environment, profile parameters, a Redis map, and a database row (a column the query doesn't return).
  - **A key that's absent takes its field's default, and a key whose field has none is required, even when the field can be `null`.** So "may be left out" is spelled one way in code and in the data that's sent.
  - Only an absent key takes the default. An explicit `null` for a field that can't hold it is an issue that says to leave the key out, so `retries: integer | null = 3` tells `null` from absent.
  - Defaults run once the whole value fits, so a decode with an issue runs none.
  - A route's optional parameter that matched nothing is left out of its values, so its field needs a default (E0691).
  - Defaults let you add a field to a wire type: with `currency: 'EUR' | 'USD' = 'EUR'`, every stored document and older client still decodes.
- **A subtype inherits its parents' defaults, and may change one by declaring the field again with the same type and a new default**, `type AdminInvite extends Invite = { role: Role = 'admin' }`. Any other redeclaration is E0232, because a value used as its parent must hold what the parent says.
  - When two parents give a field different defaults, the type declares it itself (E0321).
  - A generic record's default must fit every type argument (`items: $Item[] = []`, `next: $Cursor | null = null`; `meta: $Meta = {}` is E0304).
  - An abstract function or a hook has no default (E0231).
- **A default isn't part of the value.** `Settings({ title: 'x' }) == Settings({ title: 'x', theme: 'light', pageSize: 20 })`, and `Json.encode` writes every field. Changing a default changes how every value built or decoded without the field reads.
- **A record type with no name takes defaults too**, wherever it's written: `Json.decode(type { note: string | null = null }, text)`, a route's `type { page: integer = 1 }`, `(options: { term: string, limit: integer = 10 })`.
  - Two record types that differ only by their defaults are the same type, so a `Box<{ size: integer = 3 }>` is a `Box<{ size: integer }>`.
  - A default in a type that an `is` test or a `match` arm reads does nothing, because a test builds nothing. It is a warning (L0020).
- **The standard library's records have defaults where a field's value means "nothing" or is one the library already applies:**
  - a request's `headers` (none), `body` (empty), and `clientAddress` (`null`), and its `url`'s `query` and `rawQuery` (empty);
  - a response's `status` (200, as the initial response has);
  - an error's optional details (`null`), and a `DecodeError`'s `truncated` (`false`);
  - a handler's functions (`null`), and an `Application`'s `onStart` (nothing to do).

  **A field added to an exported record of the standard library always has a default**, so code that builds or decodes one keeps working.

## Opaque types {#opaque-types}

`type Timestamp = opaque(s64);` makes a type that **holds** an `s64` but doesn't show it to other files. `opaque` comes from `@skate.typing` (`import @skate.typing [opaque];`). Skate recognises it by which definition it is, so you can rename it on import, and your own `opaque` means whatever you declare it to mean. You call it like a function, but it isn't one: each occurrence makes its own type, which no function can do. In the same way, two record declarations with the same fields are already two types.

Compare the three ways to name a type over another:

| Written | Same type as `B`? | Representation visible? |
|---|---|---|
| `type A = B;` | yes | yes |
| `type A = opaque(B);` | **no** | **only in `A`'s own file** |
| `type A = { value: B };` | no | yes (as a field) |

- **Inside the file that declares it, you can use a value of the type as what it holds:** `export constant toEpochMillis = (self: Timestamp): s64 => self;`. You always write the other direction out, so construction is visible where it happens: `Timestamp(millis)`.
- **In that file, `.` reaches the fields of a record it holds; in any other file, nothing reaches them.** For a `Label` that holds a record, `self.storedText` reads the field in `Label`'s own file. In any other file it is E0325, because a `Label` has only its members there. So a property or `self` function can't have the name of a field of the record it holds (E0215): `self.text` would mean two things, and a `property text` that means the field would read itself, forever.
- **An opaque type can take type arguments, and what it holds has them filled in.** `type Box<$Value> = opaque($Value);` makes a `Box<integer>` that holds an `integer`. In its own file, `export constant Box.create = (value: $Value): Box<$Value> => Box(value);` builds one, and `export constant open = (self: Box<$Value>): $Value => self;` reads it back as whatever the caller's `$Value` is. Without an expected type, the arguments come from the value, as for a generic record: `Box(5)` is a `Box<integer>`.
- **Outside that file, no code can see what the type holds.** `Timestamp(1700000000000)` is refused (E0427). An `s64` is not a `Timestamp`, and a `Timestamp` is not an `s64` (E0304). So the only way to make one is the type's own associated functions, and that makes a validated type valid by construction. This is the *parse, don't validate* pattern, enforced rather than advised.
- **An opaque type doesn't get its representation's operators** (E0311). If it silently got `s64`'s arithmetic, `a + b` on two instants would add two numbers, which observes the representation. An opaque type gets arithmetic or ordering from a hook declared with it, or not at all.
- **There is no wrapper at runtime**: a value *is* its representation, with no tag. So `==` compares what two values hold.
- **Encoding writes what the value holds:** an opaque field crosses a JSON boundary as its representation. The standard library's own `Timestamp` is the exception. Its codec (the code that encodes and decodes it) knows the type and writes RFC 3339 ([`@skate.timestamp`](../std/timestamp.md)), because the compiler passes the type alongside the value. Any type will be able to say how it crosses a boundary once codec protocols exist; until then only the standard library can.
- **Decoding is refused** (E0416, naming the field), because decoding *builds* a value and only the declaring file can. Decode a type whose fields are what arrives on the wire, then pass each to the opaque type's own function. The two directions differ because writing only reads a value, while reading makes one.
- **In a union, an opaque type can only be joined with `null`**, as `| null` (E0320). There is no tag to test. So `Timestamp | Ticket`, two opaque types over an `s64`, would give `is` and `match` nothing to tell them apart by. `Timestamp | null` works only because `null` is the one thing a representation can be told from. Where the representation can itself be `null`, even that is refused. Inside `T | null`, `match (at) { t: Timestamp => … }` reads as "isn't null", which is what it compiles to.
- **`opaque(…)` takes exactly one type** (E0426). With nothing, it would hide nothing. With several, there would be no way to say which part is which; for that, use a record, whose fields have names.

## Local types {#local-types}

You can declare a `type` inside a function or any block. It behaves exactly like a top-level type, scoped to its block: it's nominal, and works with `is`, `match`, construction, and `db.fetchAll(Row, query)`. It can use the enclosing function's type variables. You declare its `self` functions, hooks, and `Type.name` declarations in the same block.

```sk8
constant listUsers = (db: Database): Result<Html, DatabaseError | DecodeError> => {
    type Row = { id: integer, name: string };
    constant rows = try db.fetchAll(Row, sql`SELECT id, name FROM users`);
    return ok(html`<ul>{rows.map((row) => html`<li>{row.name}</li>`)}</ul>`);
};
```

## Abstract types and functions {#abstract-types}

<!-- fragment: declares `Error` to show the standard library's abstract type, which shadows the built-in name -->
```sk8
type Error = { getter message: string };
type Shape = { name: string, area: (self: Self) => float };
type NotFound extends Error = {
    id: integer,
    getter message: string = (self) => `not found: {self.id}`,
};
```

A type can list getters, `self` functions, and hooks (functions that the language calls, such as `@add`) that its subtypes must implement:

- **A getter with no function is a required getter** (`getter message: string`). Each subtype implements it with a getter of its own, and callers read it without `()`: `failed.message`.
- **A member whose function type starts with `self` is a required `self` function.** Each subtype's file implements it as a `self` function, and callers call it: `shape.area()`.

Fields have no `constant` or `mutable` of their own: a field can change when the value is held in a `mutable` binding.

An abstract function may say its `self` is `mutable` (`bump: (self: mutable Self, by: integer) => void`), and an implementation's `self` is `mutable` exactly when the abstract function's is. When you call it through the abstract type, or through a variable bounded by it, the implementation's final `self` is written back where the value came from, as for any `mutable self` call. Through a union the call is refused (E0349), because narrowing gives a value, not a place.

A type that doesn't implement its own abstract functions is **abstract**: it has no literals, and a value of the type holds one of its subtypes. That covers what interfaces do in other languages, with ordinary subtyping.

## Getters, setters and private fields {#getters-and-setters}

```sk8
export type Product = {
    title: string,
    sku: string,
    setter sku = (sku) => sku.trim().toUpperCase(),
    private cents: integer,

    getter price: integer = (self) => self.cents.divideWhole(100),
    setter price = (self: mutable Product, value) => {
        self.cents = value * 100;
    },

    getter label: string = (self) => `{self.title} ({self.sku})`,
};
```

A record type's body lists every member, one entry each. An entry says where the member's value comes from:

- **`name: type` is always stored:** you give it at construction, `==` compares it, and it is decoded and encoded.
- **`getter name: type = function` is computed and never stored.** You read it like a field, `product.label`. It can't be given at construction, assigned, decoded, encoded, or compared.
  - The function takes the value (`self`, whose type is the record's own; you may leave the parameter's type off). It may be an expression or a block.
  - It follows the property rules: no `Result`, and no change to the value. It should be cheap.
  - You always write the member's type.
- **`setter name = function` runs when the member is assigned.** It takes its type from the member it sits under, so you write no type after its name (E0170).
  - **A stored field's setter** is given the new value and gives back the one to store, `setter sku = (sku) => sku.trim().toUpperCase()`. One that takes `self` is E0222. Every value put in the field passes through its setter:
    - at construction (`Product({ … })`, a spread into one, a subtype's construction);
    - on assignment (`=` and `+=`);
    - when a value is decoded (JSON, a form, a query, the environment, a database row, a route's parameters);
    - when a field takes its default.
  - **You can't change part of a field that has a setter in place** (E0227): `order.tags.push(tag)` would skip the setter. Copy the field out, change the copy, and assign it back.
  - **A getter's setter** changes the record: `setter price = (self: mutable Product, value) => { self.cents = value * 100; }`. Assigning the member runs it, and it writes the members the getter reads. `+=` reads through the getter and writes through the setter. The setter changes the record, so you write its `self` as `mutable`, as for any function that changes the value it's called on (E0223, with a fix that adds it). A getter with no setter can't be assigned (E0424).
  - **A setter can't fail.** For a write that can refuse, use an ordinary `set…` function that returns a `Result` (`try booking.setEnd(later)`).
  - Put a setter's entry directly under its field or getter (E0224, with a fix that moves it). A member has at most one setter. A setter with no function would ask subtypes for one, which isn't built (E0168).
- **`private` at the start of a field's or getter's entry hides the member outside the type's file.** It never goes on a setter's entry (E0170).
  - Outside the file, code can't read or set the member, or copy it out by a spread or a pattern that names it or takes the rest (E0225). A codec can't write it out or read it in (E0416).
  - A value of the type is built only in its file (E0226), so the file exports a function that builds one, such as `User.create`. A type in another file can't extend it (E0226).
  - In the type's own file it's an ordinary member. `==` compares it everywhere.
- **A stored field can implement a required getter:** `type Tag extends Named = { label: string };` gives `Named`'s `getter label: string`, and you read it through a `Named` like any other. The field must have the getter's type (E0324).
- A field and its setter, or a getter and its setter, are one member under *one name, one member*; any other repeat is E0215.
- The formatter keeps each member's entries together, getter before setter, with a blank line around a member that spans several lines. A clause that fits stays on one line.

Types with no record body (`string`, arrays, `Map`, `Set`, `bytes`, opaque types, and the standard library's native types) keep top-level **properties** ([Functions](functions.md)).
