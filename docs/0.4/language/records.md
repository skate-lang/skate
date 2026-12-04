# Records

```sk8
type User = { id: string, email: string, displayName: string | null };
type Admin extends User = { permissions: string[] };
```

- Named record types are **nominal** and carry a runtime type tag; anonymous records are structural.
- **`type Point = { … };` is the one spelling of a record type's declaration.** Parentheses only group, so a body in them, `type Point = ({ … });`, is refused (E0233) with a fix that removes them, rather than read as an alias of a record with no name. The same goes for `native` and `opaque(…)`.
- **Every encoder takes the type it writes, first, and writes exactly that type's fields.** `Json.encode(Public, user)` mirrors `Json.decode(Public, text)`, and so do `Json.fromData(Public, user)`, `message.setJson(Public, user)`, `message.setForm(Public, user)` and every `sendJson` (`socket.sendJson(Public, user)`, `groups.sendJson(name, Public, user)`). A `User extends Public` written as `Public` leaves out the fields only `User` has, and a value held as `{ name: string }` with a `passwordHash` writes `type { name: string }`'s `{"name":"ann"}`: what leaves the program is the type written at the call, never whatever the value happens to hold. In a union, a record is written as the member it is, else the nearest named type it extends (`Public | User` writes an `Admin extends User` as a `User`), else an anonymous member. To write a subtype's fields, name that type, or a union of the subtypes. A call that leaves the type out is E0419, and `skate check --write` names the value's own type. **A generic wrapper takes the type as a parameter**, as decoding does: `($Body: type extends Data, value: $Body) => Json.encode($Body, value)`. Where there's no call to write a type at, the type the program holds the value as is the one written: a JSON `<script>` interpolation, `Map(record)` and so `Query(record)` and `Headers(record)`, and a value shown in a log or an error's report inside a named type whose field is the narrower type. A record can't fill a SQL or `redis` interpolation at all (E0662, E0698).
- **`==` compares the whole value**: the runtime tag and every field it holds, which for a value held as an anonymous record type can be more than the type lists, so a `User` held as `{ name: string }` isn't equal to `{ name: 'ann' }`. `==` or `!=` with an anonymous record type on either side warns (L0021): compare the fields meant, `user.name == 'ann'`, or convert both sides to a named type first, whose values hold only the fields it declares. Named types don't warn.
- **Construction:** `TypeName(value)` checks a value against the type and tags it: `NotFound({ id })`, `User(draft)`. An untyped literal is tagged where the expected type is a named record. For your own types, `TypeName(value)` only constructs: the value must already have the type's shape (there's no conversion hook), and passing a value that already is the type (`User(admin)`) is an error.
- A field that can be `null` is still written, `displayName: null`, unless the type gives it a default (*Field defaults*, below).
- `extends` adds fields and inherits requirements, from one parent or several. It's data only: no classes, methods or behaviour inheritance. Recursive types are allowed. A subtype has every field of its parents, with their types: declaring one again is refused (E0232), except with the same type and a new default (*Field defaults*), and two parents may share a field only with one type (E0321).
- **One name, one member.** A type's fields, `self` functions, properties and associated declarations share one set of names, so `value.name` and `Type.name` each mean one thing. This counts both ways through `extends`: a type can't declare a member beside a field it inherits, nor a field beside a member it inherits (E0215). The second half is the one that would otherwise go unseen — a field doesn't replace the parent's function, so the name would give the field when read on the subtype and call the function when the same value is passed as the parent, and with a `property` the two aren't even spelled differently. A subtype answers a name its own way through a **requirement** on the parent, not by shadowing it. The rule holds inside the standard library, and a `self` function declared for a type's subtypes (`self: $M extends Message`) takes the name on every one of them.
- `type A = B` is an alias: another name for the same type, interchangeable with it. An alias may take type arguments, `type Step<$Context> = …` (see [*Generics*](generics.md)). A new type of its own needs a record body, or `opaque(B)` below.

## Field defaults {#field-defaults}

```sk8
type Settings = {
    theme: 'light' | 'dark' = 'light',
    pageSize: integer = 20,
    title: string,
};

constant settings = Settings({ title: 'Guestbook' });   // theme: 'light', pageSize: 20
```

- **`field: T = value` gives a field a default: what it has when it's left out.** Every other field is written, even one that can be `null` (E0305); `| null` says only that the field may hold `null`, and a field that may be left out is `note: string | null = null`. The type is always written (E0172).
- **Wherever a value is built, a field left out takes its default:** a record literal given to `Settings(…)`, an annotation, an argument or a return; `Settings(draft)` from a record lacking the field (one the record has is copied, so `Settings(draft)` and `Settings({ title })` agree); and a literal whose spreads don't bring it (`{ ...overrides, title }`). A spread of a value that has the field always brings it, so copying a value never resets a field to its default.
- **A default is any expression of the field's type, run each time the field is left out**, as a parameter's default is: never when the field is given, never once at load. It sees the file's top level (its constants, functions and imports), not the record's other fields (E0230; a member worked out from the others is a getter, and a default taking `self` is E0229) nor anything local to where the type is written, and it can't fail (E0513: write `?? …` for a value that might be missing). **The fields written run first, in the order written; then the defaults of those left out, in the type's order; then each field's setter**, which a default passes through like any value.
- **Decoding uses defaults too**, since decoding is building a value: JSON and `readAs`, a form, a query, the environment, profile parameters, a Redis map and a database row (a column the query doesn't return). **A key that's absent takes its field's default, and a key whose field has none is required, even when the field can be `null`**, so "may be left out" is spelled one way in code and on the wire. Only an absent key takes the default: an explicit `null` for a field that can't hold it is an issue saying to leave the key out, so `retries: integer | null = 3` tells `null` from absent. Defaults run once the whole value fits, so a decode with an issue runs none. A route's optional parameter that matched nothing is left out of its values, so its field needs a default (E0691). This lets a wire type grow a field: `currency: 'EUR' | 'USD' = 'EUR'`, and every stored document and older client still decodes.
- **A subtype inherits its parents' defaults, and may change one by declaring the field again with the same type and a new default**, `type AdminInvite extends Invite = { role: Role = 'admin' }`; any other redeclaration is E0232, since a value used as its parent must hold what the parent says. When two parents give a field different defaults, the type declares it itself (E0321). A generic record's default must fit every type argument (`items: $Item[] = []`, `next: $Cursor | null = null`; `meta: $Meta = {}` is E0304). A requirement or a hook has no default (E0231).
- **A default isn't part of the value.** `Settings({ title: 'x' }) == Settings({ title: 'x', theme: 'light', pageSize: 20 })`, and `Json.encode` writes every field. Changing a default changes how every value built or decoded without the field reads.
- **A record type with no name takes defaults too**, wherever it's written: `Json.decode(type { note: string | null = null }, text)`, a route's `type { page: integer = 1 }`, `(options: { term: string, limit: integer = 10 })`. Two record types that differ only by their defaults are the same type, so a `Box<{ size: integer = 3 }>` is a `Box<{ size: integer }>`. A default in a type an `is` test or a `match` arm reads does nothing, since a test builds nothing, and is a warning (L0020).
- **The standard library's records have defaults where a field's value means "nothing" or is one the library already applies:** a request's `headers` (none), `body` (empty), `clientAddress` (`null`), its `url`'s `query` and `rawQuery` (empty), a response's `status` (200, as the seed response has), an error's optional details (`null`), a handler's functions (`null`), an `Application`'s `onStart` (nothing to do), and a `DecodeError`'s `truncated` (`false`). **A field added to an exported record of the standard library always has a default**, so code that builds or decodes one keeps working.

## Opaque types {#opaque-types}

`type Timestamp = opaque(s64);` makes a type that **holds** an `s64` and won't say so. `opaque` comes from `@skate.typing` (`import @skate.typing [opaque];`) and is recognised by which definition it is, so renaming it on import works and your own `opaque` means whatever you declare it to mean. It is called like a function and is not one: each occurrence makes its own type, which no function can do — just as two record declarations with the same fields are already two types.

Compare the three ways to name a type over another:

| Written | Same type as `B`? | Representation visible? |
|---|---|---|
| `type A = B;` | yes | yes |
| `type A = opaque(B);` | **no** | **only in `A`'s own file** |
| `type A = { value: B };` | no | yes (as a field) |

- **Inside the file that declares it, the equation is in plain view**, so a value of the type is usable as what it holds: `export constant toEpochMillis = (self: Timestamp): s64 => self;`. Going the other way is always written out, so construction is visible where it happens: `Timestamp(millis)`.
- **In that file, `.` reaches the fields of a record it holds; anywhere else nothing looks through.** Over a record, `self.storedText` on a `Label` reads the field in `Label`'s own file, and is E0325 in any other, where a `Label` has only its members. So a property or `self` function can't be named like a field of the record it holds (E0215): `self.text` would mean two things, and a `property text` meaning the field would read itself, forever.
- **An opaque type can take type arguments, and what it holds has them filled in.** `type Box<$Value> = opaque($Value);` makes a `Box<integer>` that holds an `integer`, so in its own file `export constant Box.create = (value: $Value): Box<$Value> => Box(value);` builds one and `export constant open = (self: Box<$Value>): $Value => self;` reads it back as whatever the caller's `$Value` is. Without an expected type the arguments come from the value, as for a generic record: `Box(5)` is a `Box<integer>`.
- **Outside that file, nothing can see in.** `Timestamp(1700000000000)` is refused (E0427), an `s64` is not a `Timestamp` and a `Timestamp` is not an `s64` (E0304). So the type's own associated functions are the only way to make one, which is what makes a validated type valid by construction — the *parse, don't validate* pattern, enforced rather than advised.
- **The representation's operators don't come along** (E0311). If `s64`'s arithmetic arrived silently, `a + b` on two instants would quietly be adding two numbers, which observes the representation. An opaque type gets arithmetic or ordering from a hook declared with it, or not at all.
- **There is no wrapper at runtime**: a value *is* its representation, with no tag. So `==` compares what two values hold, and **encoding writes what the value holds** — an opaque field crosses a JSON boundary as its representation. The standard library's own `Timestamp` is the exception: its codec knows the type and writes RFC 3339 ([`@skate.timestamp`](../std/timestamp.md)), because the compiler passes the type alongside the value. Any type will be able to say how it crosses a boundary once codec protocols land; until then only the standard library can.
- **Decoding is refused** (E0416, naming the field), because decoding *builds* a value and only the declaring file can. Decode a type whose fields are what arrives on the wire, then pass each to the opaque type's own function. The two directions differ because writing only reads a value while reading makes one.
- **A union it is in can only be `| null`** (E0320). There is no tag to test, so `Timestamp | Ticket` — two opaque types over an `s64` — would give `is` and `match` nothing to go on, and `Timestamp | null` works only because `null` is the one thing a representation can be told from. Where the representation can itself be `null`, even that is refused. Inside `T | null`, `match (at) { t: Timestamp => … }` reads as "isn't null", which is what it compiles to.
- `opaque(…)` takes exactly one type (E0426): with nothing it would hide nothing, and with several there would be no way to say which part is which — that is a record, whose fields have names.

## Local types {#local-types}

A `type` can be declared inside a function or any block. It behaves exactly like a top-level type, scoped to its block: it's nominal, and works with `is`, `match`, construction and `db.fetchAll(Row, query)`. It can use the enclosing function's type variables. Its `self` functions, hooks and `Type.name` declarations are declared in the same block.

```sk8
constant listUsers = (db: Database): Result<Html, DatabaseError | DecodeError> => {
    type Row = { id: integer, name: string };
    constant rows = try db.fetchAll(Row, sql`SELECT id, name FROM users`);
    return ok(html`<ul>{rows.map((row) => html`<li>{row.name}</li>`)}</ul>`);
};
```

## Requirements and abstract types {#requirements}

<!-- fragment: declares `Error` to show the standard library's requirement, which shadows the built-in name -->
```sk8
type Error = { getter message: string };
type Shape = { name: string, area: (self: Self) => float };
type NotFound extends Error = {
    id: integer,
    getter message: string = (self) => `not found: {self.id}`,
};
```

A type can list getters, `self` functions and hooks that its subtypes must provide. **A getter with no function is a required getter** (`getter message: string`), which each subtype provides with a getter of its own and callers read without `()`: `failed.message`. A member whose function type starts with `self` is a required `self` function, which each subtype's file provides as a `self` function and callers call: `shape.area()`. Fields have no `constant` or `mutable` of their own: a field can change when the value is held in a `mutable` binding. A requirement may say its `self` is `mutable` (`bump: (self: mutable Self, by: integer) => void`), and a provider's `self` is `mutable` exactly when the requirement's is. Called through the abstract type, or a variable bounded by it, the provider's final `self` is written back where the value came from, as for any `mutable self` call (through a union it's refused, E0349: narrowing gives a value, not a place). A type that doesn't provide its own requirements is **abstract**: it has no literals, and a value of the type holds one of its subtypes. That covers what interfaces do elsewhere, with ordinary subtyping.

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

A record type's body lists every member, one entry each, and an entry says where the member's value comes from:

- **`name: type` is stored**, always: it's given at construction, compared by `==`, decoded and encoded.
- **`getter name: type = function` is computed and never stored.** It's read like a field, `product.label`, and can't be given at construction, assigned, decoded, encoded or compared. The function takes the value (`self`, whose type is the record's own; the parameter's type may be left off) and may be an expression or a block. It follows the property rules: no `Result`, no change to the value, and it should be cheap. The member's type is always written.
- **`setter name = function` runs when the member is assigned.** It takes its type from the member it sits under, so none is written after its name (E0170).
  - **Under a stored field it's a gate**, given the new value and giving back the one to store: `setter sku = (sku) => sku.trim().toUpperCase()`. Every value put in the field passes through it: at construction (`Product({ … })`, a spread into one, a subtype's construction), on assignment (`=` and `+=`), when a value is decoded (JSON, a form, a query, the environment, a database row, a route's parameters), and when a field takes its default. Changing part of a gated field in place, `order.tags.push(tag)`, would skip the gate, so it's refused (E0227): copy the field out, change the copy and assign it back. A gate taking `self` is E0222.
  - **Under a getter it's a computed write**: `setter price = (self: mutable Product, value) => { self.cents = value * 100; }`. Assigning the member runs it, writing the members the getter reads; `+=` reads through the getter and writes through the setter. It changes the record, so its `self` is written `mutable`, as for any function that changes the value it's called on (E0223, with a fix that adds it). A getter with no setter can't be assigned (E0424).
  - **A setter can't fail:** a write that can refuse is an ordinary `set…` function returning a `Result` (`try booking.setEnd(later)`).
  - A setter's entry sits directly under its field or getter (E0224, with a fix that moves it), and a member has at most one. A setter with no function would ask subtypes for one, which isn't built (E0168).
- **`private` at the start of a field's or getter's entry hides the member outside the type's file** (never on a setter's: E0170). Outside it, the member can't be read or set (E0225), copied out by a spread or a pattern that names it or takes the rest (E0225), or written out or read in by a codec (E0416). A value of the type is built only in its file (E0226), so the file exports a function that builds one, such as `User.create`; and a type in another file can't extend it (E0226). In the type's own file it's an ordinary member, and `==` compares it everywhere.
- **A stored field can provide a required getter:** `type Tag extends Named = { label: string };` gives `Named`'s `getter label: string`, read through a `Named` like any other. The field has the getter's type (E0324).
- A field and its setter, or a getter and its setter, are one member under *one name, one member*; any other repeat is E0215.
- The formatter keeps each member's entries together, getter before setter, with a blank line around a member that spans several lines. A clause that fits stays on one line.

Types with no record body (`string`, arrays, `Map`, `Set`, `bytes`, opaque types and the standard library's native types) keep top-level **properties** ([Functions](functions.md)).
