# The Skate language

A description of Skate as currently designed. Skate is young: this document will change, and parts of it describe features that don't exist yet. The [status](#status) section at the end says which parts are settled.

**Status markers.** Unmarked means decided. **(provisional)** means decided, but may be revised once there is real Skate code to judge it by. **(later)** means adopted in principle but not built yet.

## 1. What Skate is

- **A language for websites and JSON APIs**, aimed at PHP's niche: easy to deploy and run. A request comes in, code runs, a response goes out.
- **Two modes of one language.** **Web mode** compiles to bytecode that runs on a VM written in Rust. **Compiled mode** (later) builds native binaries for general-purpose and systems programming, with a `main` entry point. Every language feature applies to both modes.
- **One command, `skate`**: `serve`, `test`, `check`, `fmt`, `fix`, `lint`, `explain`, `doc`, `lsp` and more, and `build`, with `run` later. `skate <command>` runs a separate program called `skate-<command>` (from `skate`'s own directory first, then `PATH`), so other tools can add commands, and any command can be replaced.
- **Lessons from PHP built in:** dependencies are passed explicitly, SQL is only written through safe templates, HTML is escaped automatically, there's no truthiness, and errors are explicit and typed.
- **Easy to read and generate:** one obvious way to write each thing, a formatter with no settings, and diagnostics that suggest a concrete fix.
- Files use the `.sk8` extension and projects are configured by `skate.toml`. Skate is statically and strictly typed.

## 2. Design principles

1. **Explicit over implicit: no magic.** Behaviour is visible in the code in front of you. Implicit behaviour exists only where it can't change meaning (safe defaults), and can be overridden explicitly.
2. **Compact everyday code through composition, not accumulation.** Common patterns should be short (PHP's `??` is the model), built from a small set of primitives that combine, not from special-case syntax.
3. **Strict first, loosen later.** When in doubt, a rule starts strict. Loosening a rule never breaks existing code.
4. **Least surprise: no grammar gotchas.** Code works the way a reader expects. A syntactic restriction must earn its place through meaning, safety or a genuine ambiguity, never parser convenience alone.
5. **No rules whose only purpose is hygiene.** Strictness is for meaning and safety; good practice belongs in documentation.
6. **Diagnostics are a feature.** Every error says what's wrong, where and why, and suggests a fix, with code where possible.
7. **One way to do each thing**, enforced by the compiler where it matters and by the formatter otherwise.
8. **Don't build it until it's needed, but don't rule it out**: reserve words and leave room in the grammar.
9. **A small, fixed set of built-in names.** Adding a built-in later could break existing code, so new helpers live in importable standard-library files.
10. **A small surface.** Every name a user must learn is a cost: a command, a function, a type, a signature, a keyword. Each job gets one name, and a variation of the job is a flag or a parameter on it, not a sibling name. A family whose names follow one pattern (`fromSeconds`, `fromMilliseconds`) counts as one name, and familiarity from another language doesn't justify two words for one idea (so `length` counts text, arrays, maps and sets alike). Two names are justified when the jobs differ in purpose, not only in degree: `skate check` validates, lints and formats, with flags to narrow it, while `request.decodeJson` and `request.decodeForm` stay two because they read different formats and fail differently.
10. **Familiar first, novel only with a reason.** PHP, TypeScript and Python are the main reference points.

## 3. Syntax basics

- **Every statement ends with `;`.** Block statements (`if`, `else if`, `for`, `while`, `match`) end with `}` and take no `;`. A declaration whose value ends in `}` still needs one: `constant f = (x) => { … };`.
- **Braces are required** on every block, except an expression-lambda body and `else if` (a fixed two-word form, **provisional**). Blocks only follow a keyword or `=>`: there are no free-standing blocks, and a statement that starts with `{` is an object literal.
- **Conditions are in parentheses:** `if (x > 0) { … }`.
- **Comments:** `//` only. There are no block comments, so every line can be read on its own. Doc comments are `///` and `//!` (below).
- **Strings:** `'…'` and `"…"` mean the same thing (no interpolation); the formatter writes `'`. Backtick literals are templates (§11).
- **No hidden characters.** A file reads the way Skate reads it. A direction control (U+202A to U+202E, U+2066 to U+2069), which reorders the text after it on screen, and a control character other than tab and line breaks are refused anywhere, strings, templates and comments included (E0017): write one in a string as an escape, `'\u{202E}'`, and in a template as a hole holding one, `` `x{'\u{202E}'}y` ``. Any other invisible character (`Default_Ignorable_Code_Point` or a format character, such as a zero-width space) is refused in code (E0018), and is text in a string or a comment, where right-to-left text needs the direction marks U+200E, U+200F and U+061C. A byte order mark as a file's first character is skipped, and the formatter removes it. A message names such a character by code point and name, and never prints it.
- **Commas** separate list items, including `match` arms. Trailing commas are allowed everywhere; the formatter adds them to multi-line lists and removes them from single-line ones.
- **Numbers:** `_` may separate digits (`10_000_000`); base prefixes are `0x`, `0o` and `0b`. A literal's type comes from context (§5).
- **Naming:** camelCase for values and functions, PascalCase for types, and acronyms written as words (`HttpError`). This is the standard library's convention; it isn't enforced.
- **Keywords as names:** keywords and reserved words can be used where a name is always reached through `.`: field names and object keys (`{ class: 'card' }`, `routes.match`), associated declarations (`Routes.match`) and `self` functions (`constant match = (self: Routes, request: Request) => …`). Anywhere else, a keyword can't be a name. **`property`, `getter` and `setter` are keywords only where a declaration starts** (`property` at a file's top level, `getter` and `setter` at the start of an entry in a record type's body), so they stay usable as names elsewhere; in that position `setter` is reserved until setters are built (later).
- **Reserved words**, each with a helpful error: `public`, `private` (for private fields, later), `protected`, `final`, `discard`, `class`, `elseif`, `elif`, `new`, `async`, `await`, `typeof`, `where`. Habits from other languages (`const`, `let`, `function`, `throw`, `try { }`, `->`, `and`, …) aren't reserved, but the compiler recognises them and suggests the Skate form.

### Names

- **A name may use letters from any script:** `café`, `Élève`, `名前`, `नाम`. It starts with a letter or `_` and goes on with letters, marks (accents, vowel signs), digits and `_`: Unicode's `XID_Start` and `XID_Continue` (UAX #31). A digit from another script may follow the first character (`x٣`); numbers are written with `0` to `9` (E0011). The same rule covers `$Item` type variables and `{$name}` placeholders.
- **A name may instead be made of emoji, and only of emoji:** `🚀`, `👍🏽`, `🇫🇷🇩🇪`, `👨‍👩‍👧`, and `$📦` as a type variable. Letters and emoji never share a name (E0026): `deploy🚀` is refused, so `price➖discount` can't be one name that reads as a subtraction; write `deploy` or `🚀`. Each emoji is one of Unicode's recommended (RGI) emoji (UTS #51, Unicode 17): a single emoji, one with a skin tone, a flag, or emoji joined by U+200D that Unicode lists as one. Anything else is E0027: a skin tone or a flag letter on its own, a joined pair Unicode doesn't list (the fix removes the joiner), and the twelve keycaps (`1️⃣`), which begin with a digit, `#` or `*`.
- **An emoji written without its variation selector is the emoji with it:** `❤` typed without U+FE0F is the name `❤️`, compared, stored and printed in the full form, and `skate fmt` writes it so.
- **`👍` and `👍🏽` are different names, but one program can't declare both** (E0228, below, whose message says they differ only in skin tone); nor a joined emoji beside the emoji it joins (`👨‍👩‍👧` and `👨👩👧`). Diagnostics underline an emoji as wide as it shows, two columns. A name read out of text may be emoji too: a route's `:🆔`, a `.mf2` key (`❤ = Love` is read as `t.❤️`). An emoji can't name a regex group: the pattern engine takes only letters there (E0684).
- **Two kinds of letter are refused**, because they'd let two different names look the same. A **compatibility form** of an ordinary letter (full-width `ｕｓｅｒ`, the ligature `ﬁ`, mathematical `𝐱`, a superscript `²`) is E0019, and `skate check --write` writes the ordinary letters. An **invisible character** inside a name (a zero-width joiner, a variation selector, a Hangul filler) is E0018, and the fix removes it.
- **A name is its composed form (NFC).** `é` typed as one character and as `e` plus a combining accent is one name everywhere: in scopes, fields, named arguments, imports, the bytecode and every message. `skate fmt` writes names composed. Only names are normalized, never the text of a string: `'cafe\u{301}'` stays five characters. A record's fields are its wire names, so a JSON key is sent and expected composed.
- **Two names that look the same are an error** (E0228): `paypal`, and `pаypal` with a Cyrillic `а`, can't both be declared in one program. Every declared name counts (bindings, parameters, fields, types and type variables) in every file the program reaches, the standard library's included, so a look-alike `Rеsponse` is refused. Looking the same is having the same UTS #39 skeleton. Two ASCII names are never a pair (`l1` and `ll`). The message names the characters that differ by code point and script, and where the other name is.
- **One name that mixes Latin with look-alike letters of another script is a warning** (L0019): `аdmin` reads as `admin` and isn't. Only when every letter outside Latin has a Latin look-alike, so `setИмя` doesn't warn, and a name wholly in one script never does (`хорошо`).
- **An unknown name or a field the type lacks says when it looks like one that exists**, or when a quoted key spells a field with its letters composed differently (`'cafe\u{301}'` for the field `café`): a quoted key is text, compared as written.
- A Unicode upgrade can make two names that compiled into a look-alike pair; the changelog says so when one does.
- **A name read out of text follows the same rule and is composed too**: a route's `:placeholder` (`'/élèves/:prénom'`), a regex group (`(?<année>…)`), a key in a `.mf2` catalog, and a command-line option (`--prénom`). The text around it, the route's literal parts and an option's value, is kept as written. A regex group's name can't hold a combining mark once composed (the engine refuses one), so a Devanagari name with a virama can't name a group.
- **Incoming keys are matched exactly**: a JSON, form or query key isn't composed before it's matched to a field, since Skate never changes the data it's given. A key that's a field spelled with its letters composed differently, or with letters that only look like the field's, makes the decode error say so.
- **File and folder names in an import path may use letters from any script** (`import lib.élèves [Élève];` reads `src/lib/élèves.sk8`). Each is a name, composed when it's read from disk, so a name a file system or git stored decomposed still matches; two files whose names compose to one are refused, naming both. Package and namespace names (`@acme.billing`) stay ASCII lowercase. A path given to `FileReader.open` or `[files]` is text, not a name, and is used exactly as written.

### Operator precedence (highest first)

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

`??` can't be mixed with `&&`, `||`, comparisons or `==`/`!=` without parentheses: `(x ?? 0) > 5`. In PHP and JavaScript `??` binds less tightly than comparisons, so either reading would surprise someone. An `is` binding is in scope for the rest of an `&&` chain and the block the condition governs.

### Evaluation order

**Expressions are evaluated left to right, in the order written**, so a call with a side effect (a log line, a query, a `Shared` update) runs where it appears:

- a record literal's fields, a constructor's (`Point({ y: next(), x: next() })` calls `next` for `y` first) and a spread and the fields after it, though a record keeps its fields by name (which is why `Map(record)` is ordered by name); the defaults of the fields left out come after every field written, in the type's order, and then the setters (*Field defaults*);
- a call's arguments, named ones included, whatever order the parameters are declared in (`entry(level = count(), name = read())` runs `count` first); the defaults of the parameters left out come after every argument written, in the parameters' order;
- array items, template holes, and the two operands of an operator;
- the receiver of a method call before its arguments, a function value before its arguments, and a value before its index; in `x[k] = v`, `k` before `v`.

### Doc comments

```sk8
//! Money amounts and the arithmetic on them.

/// An amount in one currency, in its smallest unit.
export type Money = {
    /// The amount: `1250` is $12.50.
    cents: integer,
    /// The ISO 4217 code, such as `'USD'`.
    currency: string,
};
```

- **`///` documents what's directly below it; `//!` at the top of a file documents the file.** A `///` can document a top-level declaration (a type, a constant, an associated or `self` function), a field, getter or setter of a declared record type, and an alternative of a declared union written as a name or a literal (a `///` above `| 'square'` documents `'square'`). A `////` rule is an ordinary comment, and tools never read a plain `//`.
- **A doc comment that documents nothing is an error** (E0171): one followed by a blank line, on the same line as code, above a statement, an import, a declaration inside a function or a member of an inline record type, or a `//!` after the file's first code. `skate check --write` turns it into `//`. The formatter keeps every doc comment directly above what it documents, and puts each alternative of a documented union on its own line.
- **The text is Markdown (CommonMark)**, with no tags such as `@param`: the types are in the signature, and what a parameter means goes in the prose. Raw HTML in it will be shown as text, never rendered **(later)**: nothing renders documentation as HTML yet.
- **`[Name]` links to another item**, named as the file's code would name it: a name the file declares or imports, then members (`[Money.cents]`, `[Duration.toIso]`), or a full path to another file or its exported items (`[@skate.http.Request]`, `[lib.money.add]`). A link that names nothing, or names another file's item that file doesn't export, is a warning (L0012), with the nearest name as its fix. A link counts as a use of the import it goes through. Markdown's own links (`[text](https://…)`), code spans and escaped brackets (`\[`) aren't checked.
- **` ```sk8 ` examples are checked by `skate check`**, each as the top level of a test file of its own (so a top-level call such as `assert(…)` is allowed), with what the documented file exports in scope without an import; anything else it uses, it imports itself. Its errors are reported where they are in the comment, once the rest of the code has none. A block in another language (` ```toml `, ` ```text `) isn't checked. Running examples as tests is **(later)**.
- **Hovering over a name in the editor shows what it declares or names: its signature, then its doc comment**, on the declaration, on any use of it, and on a member read from a named value (`total.cents`); anything else shows its type. A member read straight from a constructor call (`Money({ cents: 1 }).cents`) shows nothing yet **(later)**.
- **Every item that can be documented has an id** that stays the same from one version to the next: the file's import path, then the item's path in it. `@skate.http.Request`, `lib.money.Money.cents`; a `self` function under its type (`@skate.timestamp.Duration.toIso`, a generic one under its bound: `@skate.http.Message.setHeader`), a setter under its member (`lib.money.Money.cents.setter`), a union alternative as written (`@skate.http.BodyFormat.'json'`), a hook by its operand types (`@skate.timestamp.@add(Duration,Duration)`). Links resolve to ids, and the documentation is extracted as JSON by id (`skate_semantics::docs_json`, a public interface versioned like the diagnostics JSON); a command that writes it, and pages built from it, are **(later)**.

## 4. Values and bindings

- **Value semantics** for records, arrays and maps: assignment and argument passing copy (copy-on-write). Functions never modify their arguments; they return new values. There are no language-level references.
- **Bindings:** `constant` (deeply immutable) and `mutable`. Every binding is initialised; there is no `undefined`.
- **No shadowing**, including lambda parameters (**provisional**).
- Parameters, `match` bindings and `is` bindings are constants; loop variables say `constant` or `mutable`.
- **Closures** can read but not modify captured variables, and capture their values when created.
- **A file's top level** holds `import`, `type` and `constant` declarations. Top-level values are computed once per load (at startup, and on each reload) and shared read-only by all requests: a request that changes its copy of one (`mutable rows = allRows;`, then `rows.push(…)`) changes only its own. Their initialisers may do I/O and hold resource handles. The top level behaves like a function returning `Result<void, Error>`: `constant config = try loadConfig('config.json');`, where a failure stops that version from loading: the server doesn't start, or a reload keeps the version already serving.
- **Destructuring:** `constant { id, email } = user;`, renaming with `as` (`{ email as address }`), the rest of a record (`{ passwordHash, ...publicUser }`) and a map's entries in a `for` loop (`for (constant [key, value] in prices)`, becoming `{ key, value }` — see below). Arrays of unknown length destructure only in `match`.
- **Object literals** have a shorthand, `{ id }` for `{ id: id }`. **Spread:** `{ ...user, email: newEmail }`, `[...a, ...b]`.

## 5. Types

### Primitives and numbers

`boolean`, `string` (UTF-8; `.length` counts code points, `.byteLength` bytes), **`bytes`** (an immutable sequence of `u8`), `void` (return type only), `never` (no values), sized integers `s8`–`s64` and `u8`–`u64`, `f32` and `f64`, the aliases `integer` (`s64`) and `float` (`f64`), and the exact **`decimal`**.

- **Literals take the expected type.** Without one, a whole number is an `integer` and a fractional one is a `decimal` (**provisional**); floats come from an annotation (`constant pi: float = 3.14159;`).
- `7 / 2` is `3.5`; `.divideWhole()` truncates. Overflow and division by zero panic. **No implicit conversions.**
- **A `decimal` carries its places**, and every operator says how many the result has from how many its operands had: `+`, `-` and `%` keep the larger number of places (`1.50 + 1.5` is `3.00`), `*` adds them (`1.50 * 2.00` is `3.0000`), and **a quotient keeps as few places as show it exactly, and no fewer than the dividend's places less the divisor's** — so `10.00 / 4` is `2.50` (an amount in cents divided by a count), `10.00 / 4.00` is `2.5`, and `7 / 2` is `3.5` (whole numbers have no places). A quotient that doesn't come out exactly fills every place a `decimal` holds (`10.00 / 3` is `3.3333333333333333333333333333`), and one too small to represent is `0`. These are IEEE 754-2008's preferred exponents, the same results C#'s `decimal` gives. Places don't affect comparison: `1.0 == 1.00`.
- **`string` is cut with `slice(start, end)`, counted in code points** as `.length` and `indexOf` count, so `'héllo wörld'.slice(1, 4)` is `'éll'` and `'a😀b'.slice(1, 2)` is `'😀'`. It has the array's rules: `end` defaults to `.length`, an `end` past the last character stops there, a `start` at or past `end` gives `''`, and a negative index panics (there's no counting from the end: write `text.length - 1`). A position from `indexOf` is one `slice` takes: `text.slice(0, text.indexOf('=') ?? text.length)`. A code point isn't always what a reader sees as one character, so a cut can split a flag, a family emoji, or a letter from its combining accent. There's no `text[i]`: one character is `text.slice(i, i + 1)`.
- **`bytes` is the binary primitive beside `string`**: immutable, compared structurally, with `.length` counting bytes (`bytes(text).length` is `text.byteLength`). `bytes(text)` takes a string's UTF-8 bytes and never fails; `string(data)` reads bytes back and gives a `Result<string, InvalidUtf8>`, since bytes needn't be UTF-8. It is read as an array of `u8` is — `data[i]` is `u8 | null`, `data.lookup(i)` a `Result<u8, IndexOutOfRange>`, `slice(start, end)` by the array's rules — and `+` joins two sequences. Hex and base64 are named conversions: `bytes.fromHex('89 50 4e 47')` and `data.toHex()` (lowercase), `bytes.fromBase64(text)` and `data.toBase64()`, and **base64url** (RFC 4648's `-` and `_`, unpadded, as JWTs and URLs write it) with `urlSafe = true` on either; the url-safe reader refuses padding, the standard alphabet and trailing bits that aren't zero, so one token has one spelling. **`fromHex` allows ASCII whitespace between bytes and nothing else**, because every digit of an address is also a hex digit, so a reader that took any separator would turn `'10.0.0.1'` into three bytes without complaining (a literal that can only fail is a lint, L0009, and text that reads like an IP address is pointed at `IpAddress.parse`, *IP addresses* in §12). There is no byte literal, so **the only way to write a non-UTF-8 byte in source is `bytes.fromHex('ff') ?? panic(…)`**. `bytes` is not `Data`: JSON has no byte type, so binary in JSON is an explicit `toBase64()`. **A database does have one**: `bytes` binds as a BLOB in a `sql` hole, and a BLOB column reads into a `bytes` field of a row type, byte for byte (a text column doesn't: which encoding it holds is the app's to say).
- **Conversions between built-in types are written `TargetType(value)`**: widening returns the type (`decimal(count)`), narrowing returns a `Result` that fails with `OutOfRange` (`try u8(count)`). A conversion widens only when every value of the source is exactly a value of the target, so `float(count)` from an `integer` is narrowing (a `float` holds whole numbers exactly only up to 2⁵³). A number literal is written as the target type directly: `u8(200)` is a `u8`. Conversions involving your own types are named functions, usually associated functions on the target type: `Fahrenheit.fromCelsius(reading)`. There are no variant arithmetic operations: **overflow panics, and lossy narrowing is `try u8(x)`** — one rule, with no wrapping, saturating or checked alternatives.

### Records

```sk8
type User = { id: string, email: string, displayName: string | null };
type Admin extends User = { permissions: string[] };
```

- Named record types are **nominal** and carry a runtime type tag; anonymous records are structural.
- **`type Point = { … };` is the one spelling of a record type's declaration.** Parentheses only group, so a body in them, `type Point = ({ … });`, is refused (E0233) with a fix that removes them, rather than read as an alias of a record with no name. The same goes for `native` and `opaque(…)`.
- **Every encoder takes the type it writes, first, and writes exactly that type's fields.** `Json.encode(Public, user)` mirrors `Json.decode(Public, text)`, and so do `Json.fromData(Public, user)`, `message.setJson(Public, user)`, `message.setForm(Public, user)` and every `sendJson` (`socket.sendJson(Public, user)`, `groups.sendJson(name, Public, user)`). A `User extends Public` written as `Public` leaves out the fields only `User` has, and a value held as `{ name: string }` with a `passwordHash` writes `type { name: string }`'s `{"name":"ann"}`: what leaves the program is the type written at the call, never whatever the value happens to hold. In a union, a record is written as the member it is, else the nearest named type it extends (`Public | User` writes an `Admin extends User` as a `User`), else an anonymous member. To write a subtype's fields, name that type, or a union of the subtypes. A call that leaves the type out is E0419, and `skate check --write` names the value's own type. **A generic wrapper takes the type as a parameter**, as decoding does: `($Body: type extends Data, value: $Body) => Json.encode($Body, value)`. Where there's no call to write a type at, the type the program holds the value as is the one written: a JSON `<script>` hole, `Map(record)` and so `Query(record)` and `Headers(record)`, and a value shown in a log or an error's report inside a named type whose field is the narrower type. A record can't fill a SQL or `redis` hole at all (E0662, E0698).
- **`==` compares the whole value**: the runtime tag and every field it holds, which for a value held as an anonymous record type can be more than the type lists, so a `User` held as `{ name: string }` isn't equal to `{ name: 'ann' }`. `==` or `!=` with an anonymous record type on either side warns (L0021): compare the fields meant, `user.name == 'ann'`, or convert both sides to a named type first, whose values hold only the fields it declares. Named types don't warn.
- **Construction:** `TypeName(value)` checks a value against the type and tags it: `NotFound({ id })`, `User(draft)`. An untyped literal is tagged where the expected type is a named record. For your own types, `TypeName(value)` only constructs: the value must already have the type's shape (there's no conversion hook), and passing a value that already is the type (`User(admin)`) is an error.
- A field that can be `null` is still written, `displayName: null`, unless the type gives it a default (*Field defaults*, below).
- `extends` adds fields and inherits requirements, from one parent or several. It's data only: no classes, methods or behaviour inheritance. Recursive types are allowed. A subtype has every field of its parents, with their types: declaring one again is refused (E0232), except with the same type and a new default (*Field defaults*), and two parents may share a field only with one type (E0321).
- **One name, one member.** A type's fields, `self` functions, properties and associated declarations share one set of names, so `value.name` and `Type.name` each mean one thing. This counts both ways through `extends`: a type can't declare a member beside a field it inherits, nor a field beside a member it inherits (E0215). The second half is the one that would otherwise go unseen — a field doesn't replace the parent's function, so the name would give the field when read on the subtype and call the function when the same value is passed as the parent, and with a `property` the two aren't even spelled differently. A subtype answers a name its own way through a **requirement** on the parent, not by shadowing it. The rule holds inside the standard library, and a `self` function declared for a type's subtypes (`self: $M extends Message`) takes the name on every one of them.
- `type A = B` is an alias: another name for the same type, interchangeable with it. An alias may take type arguments, `type Step<$Context> = …` (see *Generics*). A new type of its own needs a record body, or `opaque(B)` below.

### Field defaults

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

### Opaque types

`type Timestamp = opaque(s64);` makes a type that **holds** an `s64` and won't say so. `opaque` comes from `@skate.typing` (`import @skate.typing [opaque];`) and is recognised by which definition it is, so renaming it on import works and your own `opaque` means whatever you declare it to mean. It is called like a function and is not one: each occurrence makes its own type, which no function can do — just as two record declarations with the same fields are already two types.

Compare the three ways to name a type over another:

| Written | Same type as `B`? | Representation visible? |
|---|---|---|
| `type A = B;` | yes | yes |
| `type A = opaque(B);` | **no** | **only in `A`'s own file** |
| `type A = { value: B };` | no | yes (as a field) |

- **Inside the file that declares it, the equation is in plain view**, so a value of the type is usable as what it holds: `export constant toEpochMillis = (self: Timestamp): s64 => self;`. Going the other way is always written out, so construction is visible where it happens: `Timestamp(millis)`.
- **In that file, `.` reaches the fields of a record it holds; anywhere else nothing looks through.** Over a record, `self.storedText` on a `Label` reads the field in `Label`'s own file, and is E0325 in any other, where a `Label` has only its members. So a property or `self` function can't be named like a field of the record it holds (E0215): `self.text` would mean two things, and a `property text` meaning the field would read itself, forever.
- **Outside that file, nothing can see in.** `Timestamp(1700000000000)` is refused (E0427), an `s64` is not a `Timestamp` and a `Timestamp` is not an `s64` (E0304). So the type's own associated functions are the only way to make one, which is what makes a validated type valid by construction — the *parse, don't validate* pattern, enforced rather than advised.
- **The representation's operators don't come along** (E0311). If `s64`'s arithmetic arrived silently, `a + b` on two instants would quietly be adding two numbers, which observes the representation. An opaque type gets arithmetic or ordering from a hook declared with it, or not at all.
- **There is no wrapper at runtime**: a value *is* its representation, with no tag. So `==` compares what two values hold, and **encoding writes what the value holds** — an opaque field crosses a JSON boundary as its representation. The standard library's own `Timestamp` is the exception: its codec knows the type and writes RFC 3339 (below), because the compiler passes the type alongside the value. Any type will be able to say how it crosses a boundary once codec protocols land; until then only the standard library can.
- **Decoding is refused** (E0416, naming the field), because decoding *builds* a value and only the declaring file can. Decode a type whose fields are what arrives on the wire, then pass each to the opaque type's own function. The two directions differ because writing only reads a value while reading makes one.
- **A union it is in can only be `| null`** (E0320). There is no tag to test, so `Timestamp | Ticket` — two opaque types over an `s64` — would give `is` and `match` nothing to go on, and `Timestamp | null` works only because `null` is the one thing a representation can be told from. Where the representation can itself be `null`, even that is refused. Inside `T | null`, `match (at) { t: Timestamp => … }` reads as "isn't null", which is what it compiles to.
- `opaque(…)` takes exactly one type (E0426): with nothing it would hide nothing, and with several there would be no way to say which part is which — that is a record, whose fields have names.

### Local types

A `type` can be declared inside a function or any block. It behaves exactly like a top-level type, scoped to its block: it's nominal, and works with `is`, `match`, construction and `db.fetchAll(Row, query)`. It can use the enclosing function's type variables. Its `self` functions, hooks and `Type.name` declarations are declared in the same block.

```sk8
constant listUsers = (db: Database): Result<Html, DatabaseError | DecodeError> => {
    type Row = { id: integer, name: string };
    constant rows = try db.fetchAll(Row, sql`SELECT id, name FROM users`);
    return ok(html`<ul>{rows.map((row) => html`<li>{row.name}</li>`)}</ul>`);
};
```

### Unions and absence

- A union is either literals of one primitive kind (`'pending' | 'paid'`) or **named types** (`Circle | Square`). `null` can join any union. Unions are structural; their members stay nominal. Unions of mixed primitive types aren't allowed (**provisional**).
- **A member every alternative has can be read through the union:** `payment.holder` on `Card | Transfer` when both have a `holder`, field or property. Its type is the union of what each gives, which must itself be a valid union; otherwise test first with `is` or `match`. A member of a value that can be `null` is read with `?.`. **A `self` function every alternative provides is called the same way**, dispatched on the value's type: its parameters must be identical across the alternatives (an argument has to suit whichever it turns out to be), while the returns need only make a union, as a field's do. A `mutable self` function can't be called through a union — narrowing gives a value, not a place to write the changed `self` back to.
- **An optional value is `T | null`.** There's no `T?`.

### Requirements and abstract types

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

### Getters, setters and private fields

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

Types with no record body (`string`, arrays, `Map`, `Set`, `bytes`, opaque types and the standard library's native types) keep top-level **properties** (§6).

### Type tests

- `is` tests a value against any alternative of its union. On a `Result`, `is` and `match` test the success and error types.
- **A record type written inline is a structural test**: `shape is { radius: integer }` and the arm `round: { radius: integer } =>` match a value that has each of its fields, holding a value of that field's type (a wider record matches too, and a field of the right name holding a `string` doesn't). The test binds and narrows the value as that record type, and where it failed the name has what's left. **Among named types the checker decides which have the fields**: on `Circle | Square`, `Circle` has `radius: integer` and `Square` doesn't, so the test is a test for a `Circle` (or for a subtype that has them, a `Base` that is a `Wheel`), and after it fails `shape` is a `Square`; a `match` arm covers the alternatives that always have the fields, so `round: { radius: integer } =>` alone covers `Circle | Ring`. On `{ x: integer } | null` it means "isn't null". **A `Json` or a type variable's value is checked as the program runs**: a `Json` is read as `readAs` reads it, and the narrowed name or the binding is the value read as the record (`if (event is { id: integer }) { return event.id; }`), and any other value by what its fields hold (a `Json` passed as a type variable is read as one). What it can't check is an error (E0523): on a `Json`, a record type that isn't plain data; on a type variable, a field whose values don't show their type, such as an opaque type (`Timestamp`, held as its number), a function or a generic type's arguments. A record type no alternative can have is a warning (L0022), since the test is always false.
- **A passing test narrows a name that can't change.** Where `x is T`, `x == null` or `x != null` is known to hold, a constant or parameter `x` has the narrower type: in an `if` block, the statement of a postfix `if`, the right of `&&`, a ternary's branch and a `match` arm: `return failed.status if (failed is HttpError);`, `if (name != null) { greet(name); }`, `(person is Admin) ? person.level : 0`, `match (payment) { Card => payment.lastFour, else => payment.reference }`. **Where a test is known to have failed, the name has what's left**, so a guard clause narrows the rest of the block: after `return response.setStatus(Status.notFound) if (user == null);`, `user` is a `User`; likewise an `else` branch, the right of `||`, a `match`'s `else`, and the rest of the block after a statement whose value is `user ?? return …`, a ternary with a branch that leaves (`(user == null) ? return … : …`), or a `match` whose arms for some types leave (the other arms' types remain). What's left must be a type: an `Error` that isn't an `HttpError` stays an `Error`, and a `Result` keeps its full type after one of its errors is ruled out. A `mutable` never narrows (it could change between the test and the use), nor does `self` in a `mutable self` function, which is a `mutable` too, nor a field (`user.displayName`): copy it into a constant, or name the value. Handling `null` again where narrowing ruled it out is the same error as for any value that can't be `null` (`name ?? 'x'`, E0317), and the message points at the test.
- **To name the value instead, bind it:** `if (find(id) is user: User) { greet(user); }`, which works for any value, not only a name. Bindings are allowed only in `if` and `while` conditions (and their `&&` chains).
- There are no unchecked casts: `as` renames, in imports and destructuring, and on a `Json` value `.readAs(T)` reads it as a `T` or gives `null`.

### Generics

<!-- fragment: lines from different files, shown together -->
```sk8
constant first = (items: $Item[]): $Item | null => items[0];    // $Item inferred
export constant one = (self: Database, $Row: type, query: Sql<{}>): Result<$Row | null, DatabaseError> => native;
constant user = try db.fetchOne(User, query);                          // a type passed as an argument
type Page<$Item> = { items: $Item[], total: integer };
```

- Type variables start with `$`. They're declared by use when they appear in a parameter's type (and inferred from the arguments; a variable only a left-out parameter's default fixes takes the default's type, so `wrap('a')` for `(label: string, item: $Item = {})` makes `$Item` the type `{}`, and a default that doesn't fit what the other arguments decided is refused, E0356), and declared as `$Name: type` parameters when they only appear in the return type. Then the type is passed as an ordinary argument: a bare type, `T[]` or `T | null`. There are no `<…>` type arguments on calls. **A type variable bound by an argument's type can also be used as a type** (`Json.decode($Data, text)` in `open = (self: Box<$Data extends Data>, …)`): each call passes the type it's bound to there, and a closure made for one type keeps it. A function can't hand on a variable it only knows from an argument's type unless it writes it as a type argument itself (E0354), and a function that needs one can't be used as a value or provide a requirement, where no call would pass it (E0355).
- **A record type is written inline as an argument with `type` in front:** `Json.decode(type { id: integer }[], text)`, with nothing declared first. In an argument, braces alone are a record value, so the keyword tells the reader (and the editor) that these are a type, without knowing what the function takes. The one `type` covers what follows the braces (`[]`, `| null`), and braces inside it, or anywhere else a type is written (an annotation, after `is`), are a type already and take no `type`. Braces without it get E0430, and a `type` that isn't needed gets E0165; `skate check --write` fixes both. A generic type such as `Page<User>` can't be an argument, since `<` is a comparison there: give it a name first, `type UserPage = Page<User>;` (E0166).
- **A generic function used as a value takes its types from where it goes**: `[1, 2].map(show)` uses `show` with its `$Shown` as `integer`, because `map` wants an `(item: integer) => …`; `constant one: (value: integer) => string = show;` likewise. Each is checked against the variable's `extends`, as a direct call is. Where nothing says the types (`constant kept = show;`), it's an error (E0432) suggesting an annotation. A value can't stay generic and choose its types at each call.
- **A generic record type** declares its variables in `<…>` and stands for a type wherever the body names them. It is constructed like any other, `Page({ items: [1], total: 1 })`, and the **type arguments come from the value's own fields** — an `integer[]` where the declaration has `$Item[]` makes it a `Page<integer>` — so there are no `<…>` arguments at the construction either. Where the value can't say (an empty array fixes nothing, and a variable no field names says nothing at all), the type it is used as does: an annotation, a parameter or a return type. **Every variable the body uses must be in that list** (E0352), since a use writes them by position; a requirement member can't have a type variable of its own yet.
- **An alias may take type arguments**: `type Step<$Context> = (context: $Context, count: integer) => integer;`, and `Step<string>` *is* that function type with `string` where `$Context` was, interchangeable with it both ways: a function written out in full is a `Step<string>`, and a `Step<string>` goes wherever the full type is expected. There is nothing to construct, so the name can't be called (`Step(value)` is E0764; the annotation says the type instead). Which declarations are aliases doesn't change: one whose type is a record body, `native` or `opaque(…)` declares a type of its own, and any other is an alias, now with or without variables. The rules are strict: **every variable must be used** in the type (E0763), since one it doesn't mention would make `Step<string, integer>` and `Step<string, boolean>` the same type; an alias **can't refer to itself**, at any depth (`type Nested<$Item> = $Item | Nested<$Item>[];` is E0301; a record type can); its variables **have no defaults** (E0353); and it's written with **one argument per variable**, the message saying how many it takes (E0303). **A message shows an alias as the code it's about wrote it**, `Step<string>` rather than the function type, and an alias written in the definition being checked comes before another name for the same type written elsewhere; where the difference is inside the type, the message also says what the alias stands for ("`Step<string>` is `(context: string, count: integer) => integer`"). Hovering a value whose type is an alias shows both, and go-to-definition on the name reaches the alias.
- **A type variable may have a default**, used where the type is written without that argument: with `type Page<$Item, $Meta = {}>`, `Page<integer>` is `Page<integer, {}>`. A default may name an earlier variable (`type Pair<$Key, $Value = $Key>`). Since arguments are given by position, only trailing variables can have one, and an alias, whose arguments are all written where it's used, can't (E0353). The standard library's `Request<$Params = {}>` is why: a request no route has matched is plain `Request`.
- **A generic record is a subtype of what it extends, with its own arguments put in:** where `type Page<$Item> extends Listing<$Item>`, a `Page<integer>` is a `Listing<integer>` (not a `Listing<string>`), and a `Box<integer>` is a `Base` when `Box<$T> extends Base`.
- Constraints use `extends`, with a type or a set of hooks (`$Item extends { @compare }`), written where the variable first appears. A type can bundle hooks for reuse: `type Ordered = { @compare };`. Named types satisfy anonymous shape constraints and hook bundles structurally; built-in types have their operators' hooks (an integer has no generic `@divide`, because `7 / 2` is a `decimal`). Inside the function, values of the variable support the operators its hooks name, on two values of the variable's type.
- The type system is deliberately small: no conditional or mapped types, no `keyof`; aliases may take type arguments; nothing computes types. There are no conditions on types, no recursion through them and no looking inside one.

### Special types

- **`Data`** means plain data that can be decoded and encoded automatically: numbers, strings, booleans, literal types, `null`, and arrays, unions and records of those. It's a property every such type has without declaring it, used as a constraint (`$Row: type extends Data`); a type with a function, `Set`, `Iterator` or handle anywhere inside isn't `Data`. **A `Map` with `string` keys is `Data` to JSON only**, as an object (below); a database row, a form, environment variables and a program's own `extends Data` refuse it, since none of them has a form for one. `Json` (any JSON value, below) is `Data` too. A `Secret` (below) is read but never written. `==` is always structural, including the runtime type tag.
- **`Secret<$Value>`** holds a sensitive value; see *Secrets*, below.
- **Resource handles** (`Database`, …) are opaque standard-library types. Copying one shares the resource, and they're lazy (§12).
- **Databases:** `Database.configure('sqlite:./data.db')` does no I/O (an unknown driver is a `ConfigurationError`); the first query of a request connects (or `db.connect()` does it up front), and the connection is released when the request or test ends (or sooner, by `db.disconnect()`; the next query connects again). `db.connected` says whether the request holds a connection now, without any I/O. A relative path is relative to the working directory, which `skate serve`, `skate test` and `skate run` set to the project's directory (the one holding `skate.toml`), wherever they're started from, so a script opens the database the server opens. **The file must be in `skate.toml`'s `[files]`** (§12): one that isn't is a `ConfigurationError` naming the line to add (and the profile that lacks it, when another profile lists it), a symbolic link leading out of the entry or capitals that differ from the file's own are a `ConnectError` when it connects, and a file listed only under `read` is opened for reading and never created (a write is a `QueryError` saying so). SQLite creates a missing file but not its folder: a folder that isn't there, or a file that isn't a SQLite database, is a `ConnectError` that says so and what to do. **A query reaches no other file**: `ATTACH` of a file, `VACUUM INTO` and the `PRAGMA`s that point SQLite at a folder are each a `QueryError`; a plain `VACUUM` and attaching `':memory:'` work, and SQLite's temporary files are kept in memory. To use a second database, configure it and list it. `'sqlite::memory:'` is a private database that each request or test starts empty, and needs no entry. `db.execute(query)` gives `{ affectedRows }`; `db.fetchAll(Row, query)`, `db.fetchOne(Row, query)` and `db.fetchOneOrNull(Row, query)` read each row as a `Row`: a record type's fields from the columns of the same names (other columns are ignored), or the one column for a plain type (`db.fetchOne(integer, sql`SELECT count(*) …`)`). `fetchOne` needs exactly one row and `fetchOneOrNull` at most one (giving `null` for none); otherwise it's a `RowCountError`. Generated values come back through `RETURNING`, not a last-insert id: `db.fetchOne(User, sql`INSERT INTO users (name) VALUES ({name}) RETURNING *`)` gives the whole row, defaults included. A column that doesn't fit is a `DecodeError` naming it; nothing is half-filled. A `decimal` is stored as text. **`db.preview(query)`** gives the query as *this* database would run it, values written in: for reading, never for running, and it needs no connection, since `configure` already picked the driver. It is total — a piece that can't be SQL prints why — because a query worth reading is usually one that won't run. It writes parameter values out, so a query carrying a secret doesn't belong in a log; that is why it is a call you make, and why a query in a template hole shows only the SQL, never the values. **Transactions:** a query can't begin, commit or roll back a transaction itself (`BEGIN`, `COMMIT`, `ROLLBACK` and their spellings are a `QueryError`, on every driver), because the database's functions keep track of the one that's open: `try db.beginTransaction();` then `defer db.rollback();` undoes every early way out, and `try db.commit();` keeps the changes, after which the deferred `rollback` does nothing; one transaction at a time (a second `beginTransaction` is a `QueryError`), and a connection released with one open is rolled back.
- **PostgreSQL** is the same `Database` with the same functions: `Database.configure('postgres://ann@db.example.com/app')` (or `postgresql://`). The URL's keys are `sslmode`, `sslrootcert`, `connect_timeout`, `application_name`, `host` and `port`, and any other is refused by name; a password in it is shown as `…` on an error page and in a `ConnectError`. **The connection is encrypted and the server's certificate checked for every host but loopback and a unix socket** (the socket's directory as the host, `postgres://ann@%2Fvar%2Frun%2Fpostgresql/app`, which lets the server check who you are by your account). Going without is `sslmode=disable`, written out; `prefer` and `allow` are refused, because each falls back to plain text without saying so, and `require` and `verify-ca` check as fully as `verify-full`, since a connection that's encrypted to whoever answers isn't private. `sslrootcert` names the certificate file of a private authority the system doesn't know; a relative path is read from the working directory, as a SQLite file's is, never from wherever the server was started, and it must be in `skate.toml`'s `[files] read`. A certificate refused is a `ConnectError` saying why in plain words, as Redis's is: it isn't signed by an authority this machine trusts (name yours with `sslrootcert`), or not by the one `sslrootcert` names, or it's for another name ("the server's certificate is for `localhost`, not `127.0.0.1`"), or out of its dates. **A host over TCP must be in `[network] destinations`** (`'postgres://db.internal'`, or with its port when it isn't 5432), and a unix socket's file (`/run/postgresql/.s.PGSQL.5432`) in `[files] write`: otherwise `configure` is a `ConfigurationError` naming the line to add. Both are checked against the disk again when they are read or connected to, as a SQLite file is: a symbolic link leading out of the entry is refused, saying where it leads. **Connect as a role that isn't a superuser**: Postgres's own file operations (`COPY … TO` or `FROM` a file, `COPY … PROGRAM`, `lo_import`, `pg_read_file`) act on the database server's disk under its own permissions, which Skate can't see, and the roles that may use them are the server's to grant. Every session is pinned to UTC and standard strings, so a query means the same on every server. **A value is sent as the type the server infers for its hole, strictly**: a `string` where the column is an `integer` is a `QueryError` naming the cast that would make it one (`{…}::text`), never converted. Columns read as SQLite's do, plus: `numeric` into a `decimal` exactly, and one with more than 28 places or 29 digits refused rather than rounded; `timestamptz` into a `Timestamp`; `uuid` into a `string` (bound from one, checked); `bytea` and `bytes`; `json` and `jsonb` and `Json`, both ways (a `string` for a `jsonb` hole is refused: `Json.decode(Json, text)` says the text is JSON); and a one-dimensional array into a `T[]` field, `NULL` items included when `T` allows them. **A `timestamp` without a time zone is refused both ways**, since it doesn't say which instant it is: the message suggests `column AT TIME ZONE 'UTC'`. Binding an array waits for `IN {list}`, and `interval` for `Duration` in a column **(later)**; any other type is refused with the cast to `text` that reads it. `QueryError.code` is the server's SQLSTATE (`'23505'` for a duplicate key), and `null` from SQLite. **A failed query aborts a Postgres transaction**: what follows it in the transaction fails too, and `commit` rolls it back and fails, saying so; there are no hidden savepoints to make it behave like SQLite. A pool keeps up to 16 idle connections for each database, with no settings, and a query is never retried.
- **Instants in a SQLite column** are bound in SQLite's own form, `'2026-01-01 12:00:00'`, with **six fractional digits or none**, no `T` and no offset — the form `CURRENT_TIMESTAMP` and `datetime()` write. The form is the store's convention rather than the strictest standard because in SQLite the stored bytes are also the sort key and the column is often shared: with both spellings present `'2026-01-01T12:00:00Z' > '2026-01-01 11:00:00'`, so the same instant orders wrongly, and `'…00.5' = '…00.500000'` is false, so a trimmed fraction breaks equality. A column is read back from that form, from the same with `T` or `t`, and from either with `Z`, `z` or `±HH:MM`; **a value with no offset is read as UTC**, which is a guess the column can't settle and so is said here rather than left silent. A date on its own, a time on its own, a value without seconds, a comma fraction, `+0200`, an INTEGER and a REAL are each a `DecodeError` naming the column: SQLite reads `'12:30:00'` as `2000-01-01 12:30:00`, and a number says nothing about whether it counts seconds, milliseconds or days (`datetime(column, 'unixepoch')` says which). SQLite's own date functions see a `Timestamp` at millisecond resolution, so `datetime(created, '+1 hour')` works and `strftime('%f', …)` rounds. The recommended column keeps another writer's spelling out of it, and still accepts `CURRENT_TIMESTAMP`:

  ```sql
  created DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
    CONSTRAINT created_is_sqlite_utc CHECK (
      created GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] [0-9][0-9]:[0-9][0-9]:[0-9][0-9]*'
      AND (length(created) = 19
           OR (substr(created, 20, 1) = '.'
               AND length(created) = 26
               AND substr(created, 21) NOT GLOB '*[^0-9]*'))
      AND datetime(created) IS NOT NULL
      AND substr(created, 1, 19) = datetime(created)
    )
  ```

  `NOT NULL` is part of it, because a `CHECK` passes on NULL — and so is the last clause, because `datetime('2026-02-30 12:00:00')` is not NULL: SQLite rolls an impossible date over to `2026-03-02`, so only comparing the text with what `datetime` makes of it keeps one out. `DATETIME` rather than `TEXT`, and no `STRICT`: tools key their date handling on the declared type, and `DATETIME` isn't a legal type in a `STRICT` table.
- **Instants:** `Timestamp` is a point on the UTC timeline (`import @skate.timestamp [Timestamp];`), and what it holds is hidden, so it can't be mixed up with a count of anything. In: `Timestamp.now()` (the clock, read on each call), `Timestamp.fromSeconds`, `fromMilliseconds` and `fromMicroseconds`, and `Timestamp.parse(text)`, which takes RFC 3339 and **requires an offset** (`Z` or `+02:00`, applied and kept as UTC) — text without one doesn't say whose clock it is, so it's an `InvalidTimestamp`. Out: `toSeconds()`, `toMilliseconds()` and `toMicroseconds()`, rounded **toward the past** so truncating never moves an instant forward, and `toIso()`, RFC 3339 with `Z`. `<` and `>` come from a `@compare` declared with the type, and `{t}` in a template writes `toIso()`. **On a JSON wire it is RFC 3339 text**, not the number it holds: `Json.encode(order)` writes `"2026-11-02T01:39:35.664102Z"` for a `Timestamp` field. There are no time zones, no calendar arithmetic and no `format(pattern)` yet — those come together, since formatting a date without a zone is half a feature.
- **Spans:** `Duration` is a length of time (`import @skate.timestamp [Duration];`), microseconds like a `Timestamp`, so `later - earlier` is exact; signed, about ±292,000 years. A day is exactly 24 hours: there is no calendar, so no months or years. In: `Duration.fromMilliseconds`, `fromSeconds`, `fromMinutes`, `fromHours` and `fromDays`, and `Duration.parse(text)`. Out: `toMilliseconds()` to `toDays()`, rounded **toward zero** (`Duration.fromMinutes(90).toHours()` is `1`), and `toIso()`. Operators: `instant + span` and `instant - span` give a `Timestamp`, `later - earlier` gives a `Duration`, spans add, subtract, negate (`-span`), multiply by an `integer` and compare; overflow panics. `{span}` in a template writes `toIso()`.
- **A span as text is read in exactly two forms, and nothing else** — by `Duration.parse`, by a `Duration` field in JSON, and by a `Duration` in `skate.toml` (a profile parameter, or a setting such as a timeout):
  1. **The short form:** an optional `-`, then one or more parts, each a whole number followed by a unit, with nothing between: `14d`, `36h`, `1h30m`, `250ms`, `-5m`, `0s`. The units are `d` (24 hours), `h`, `m` (minutes), `s` and `ms`; they go from largest to smallest and each appears at most once. A number has no leading zeros (`0` alone is fine), no fraction and no sign of its own.
  2. **ISO 8601, exact units only:** an optional `-`, then `P`, then days (`nD`) and/or `T` followed by hours, minutes and seconds (`nH`, `nM`, `nS`, in that order, each at most once); seconds may have one to six digits after a `.`: `P14D`, `PT36H`, `PT1H30M`, `PT0.25S`, `P1DT1H`.

  **Refused:** a fraction outside ISO seconds (`1.5h`: write `1h30m`), a leading zero (`01h`), units out of order or repeated (`1m30h`), years, months and weeks (`P1Y`, `P1M`, `P1W`: their length isn't fixed; write days), a `,` as the decimal point, spaces (`3 weeks`), a `+`, a unit that isn't one (`30sec`), a number with no unit (`14`), and a span too long for the range. The error (`InvalidDuration`, which carries no HTTP status) lists both forms. **Written out, a span is ISO 8601 with days as hours** (`PT336H` for 14 days, `PT1H30M`, `PT0.25S`, `-PT5M`, `PT0S`), so any reader gets it back exactly; that's what `toIso()` and JSON give. **Not in a database column yet** (E0416): SQL has no portable type for a span, so store a count (`toSeconds()`) and read it back with `Duration.fromSeconds` **(later)**.
- **JSON:** `Json.decode(Order, text)` reads JSON text as an `Order` and `Json.encode(Order, order)` writes it (`import @skate.json [Json];`). Decoding is strict: field names match exactly, a missing field takes its default and is an error when it has none, even one that allows `null` (*Field defaults*), and extra members are ignored. A `decimal` is read exactly from the number's text, and an integer must be whole and in range. A value that doesn't fit is a `DecodeError` listing **every issue**, each a JSON Pointer to where it is and a reason (`/lines/0/price` should be `decimal`, but it's the string "2"), up to `maxIssues` (100 by default, `null` for every one; `truncated` says more were cut off); text that isn't JSON is an **`InvalidJson`** with a line, column and reason (an `HttpError`, 400). Encoding writes records as objects, fields in declared order. **`Json` is also a value**, for JSON whose shape isn't known: `Json.decode(Json, text)`, or a field `payload: Json`. **A member is looked up with `[ ]`**, by name with a `string` and by position with an `integer`: `event['user']` and `event['tags']?.[0]` give `Json | null`, `null` when the member or item isn't there (or the value isn't an object or an array), and any `string` or `integer` value works as the key, as for a `Map`. Brackets rather than dots, because a dot is a member the compiler knows and a bracket a lookup that may miss, and because JSON keys such as `content-type` aren't names. **`readAs(T)` reads a value as any plain-data type**, giving `null` when it isn't one: `event['user']?.['name']?.readAs(string) ?? 'anonymous'`, `payload['price']?.readAs(decimal) ?? 0`, `payload.readAs(type { id: integer })`. It says nothing of why a value didn't fit; to know that, decode the document as a type with `Json.decode`. **An object whose member names aren't known in advance is read as a `Map`**: `type Prices = Map<string, decimal>;`, then `Json.decode(Prices, text)`, with the members in the order they were written and each value decoded as the `Map`'s value type (an issue's path names the member, `/pear`); a `Map` is written back as an object, in its own order, and only `string` keys are accepted (E0416). **`keys`** gives an object's member names in the order they were written (`string[] | null`), and `isNull` says whether a value is JSON's `null`, which a member that is there can be. **`Json.fromData(Order, order)`** turns any `Data` value into the `Json` that `Json.encode` would write, to put typed data where any JSON fits (a JWT's claims, a session's stored value).

### Secrets

**`Secret<$Value>`** is built in, like `Result`: a password, an API key, a token or a private key, held so that it can't leak by accident. Nothing reads through it except **`secret.reveal()`**, so every place the value leaves is a word a reviewer can search for.

```sk8
import @skate.process [Environment];

type Login = { email: string, password: Secret<string> };
type Keys = { STRIPE_KEY: Secret<string> };

constant authorization = (): string => {
    constant keys = Environment.decode(Keys, Environment.read()) ?? panic('STRIPE_KEY is not set');
    return `Bearer {keys.STRIPE_KEY.reveal()}`;
};
```

- **Made by decoding into a field**, from JSON, a form, environment variables or a database row, which read what it holds and wrap it; or in code with **`Secret.create(value)`**, for a password in a test or text already in hand. A value that fails to decode into one isn't shown in the error: the issue names the field and the type, never the text.
- **Never written out.** `Json.encode` and every other encoder refuse a type with a `Secret` anywhere in it (E0416). A template hole refuses one too, in text, `html` and SQL text alike (E0606), and the fix is `{value.reveal()}` where the text is meant to hold it. It is refused rather than shown as `[redacted]`: a page reading `[redacted]` is a bug that passes every test.
- **Bound into a query as its value**: `sql`…WHERE token = {secret}`` sends what it holds as a parameter, never as text, and **`db.preview(query)` shows `[redacted]`** in its place.
- **Shown as `[redacted]`** wherever the runtime shows a value holding one: a record in the log, a development error page, a failed test's `assertEqual` (`apiKey ([redacted] ≠ [redacted])`).
- **Not compared with `==`** (E0357), whose time says how much of a guess matched: compare with `isEqualInConstantTime(bytes(a.reveal()), bytes(b.reveal()))` from `@skate.crypto`. Testing a `Secret | null` against `null` (`key == null`) is allowed: it says only whether there is one.
- **The crypto functions take one:** `hashPassword`, `verifyPassword`, `computeHmac`'s key, `EncryptionKey.parse`, `SigningKey.parse` and `Totp.parse`. Read from a form or the environment, the value is already a `Secret`; text in hand is wrapped with `Secret.create(text)`.
- **Never read from `skate.toml`** (E0358): it is committed with the code, so a type passed to `ProfileParameters.decode` can't have a `Secret` field. Secrets come from the environment.
- Wiping a secret's memory when it is dropped is **(later)**.

## 6. Functions

<!-- fragment: uses the document's example types without declaring them -->
```sk8
export constant createUser = (db: Database, email: string, role: Role = 'member'): Result<User, CreateUserError> => ok(User({ email, role }));
createUser(db, 'ann@example.com', role = 'admin');
constant emails = users.filter((user) => user.active).map((user) => user.email);
```

- **Arrow syntax only**, bound with `constant`. The return type follows `:`. Top-level functions are fully annotated. Returns are explicit, except in expression lambdas. Parameters are always in parentheses.
- **Parameters** can have defaults (evaluated only when the argument is left out). Named arguments, `name = value`, come after positional ones, in any order, and only on direct calls to a declared function (**provisional**). Parameter names are part of an exported function's interface.
- **Unused results:** ignoring a `Result` is an error; ignoring the result of a pure call is a lint warning.
- **`self` functions** have `self` as their first parameter and are called with `.`: `circle.area()`. They're declared where their type is declared (the type's file, or the block of a local type), and come with the type wherever it goes. `x.f(args)` calls a `self` function if there is one, otherwise a function-typed field.
- **One `self` function for a type and its subtypes:** `constant renumbered = (self: $E extends Entity, id: integer): $E => …;`. `$E` is whichever type it's called on, so a `User` gets a `User` back and a chain keeps going. `Entity` must be declared in the same file, at the top level. Inside, `$E` has what `Entity` has, and the only values sure to be a `$E` are the one passed in and copies of it (`mutable copy = self;`), so returning an `Entity` or a spread is refused. The name is taken on `Entity` and everything extending it.
- **Properties** are facts about a value, read without `()`: `items.length`, `user.fullName`. They're declared with `property` and are otherwise `self` functions with no other parameter: `export property fullName = (self: User): string => self.first + ' ' + self.last;`. A property can't return a `Result` or change its value, and it shares the one-name-per-member rule with fields and `self` functions. Built-in types have `length` (strings, arrays, maps, sets, `bytes`) and `byteLength` (strings). **Every function's name starts with a verb**, saying what it does (`fetchOne`, `readAs`, `isEqualInConstantTime`, `divideWhole`); nouns belong to types, fields and properties (`keys`, `received`, `length`). A conversion is a verb by convention: `to` or `from` followed by what it converts to or from (`toHex`, `toIso`, `fromSeconds`, `Json.fromData`), never the bare word. The standard library holds itself to this, checked by a test, with a few names kept where they're the ones every reader knows: `Timestamp.now()`, `indexOf`, `lastIndexOf`, `some`, `every`, and a `Set`'s `union`, `intersection` and `difference`. A name the library had before the rule (`db.one`, `it`, `quotient`) is an error whose fix is the new name. Your own code isn't checked, but reads best the same way. A record type declares its computed members as getters in its body instead (§5, *Getters, setters and private fields*); `property` is for types without a record body.
- **Associated functions and constants** belong to a type: `export constant Circle.fromDiameter = (…) => …;`, called as `Circle.fromDiameter(4.0)`.
- **Hooks** (`@name`) are functions the language calls for you: `@add` `@subtract` `@multiply` `@divide` `@remainder` `@negate` `@compare` for operators, `@toString` for text templates, `@iterate` for `for`, and `@get`/`@set` for `[ ]`. **Hooks are never called by name**: write `a + b`, not `a.@add(b)`. Their shapes are fixed: an operator hook takes its operands (`@compare` returns an `Ordering`, `'less' | 'equal' | 'greater'`, and none returns a `Result`); `@toString` is `(self: T): string`, `@iterate` `(self: T): Iterator<Item>`, `@get` `(self: T, key: K): Result<V, MissingKey | IndexOutOfRange>` and `@set` `(self: mutable T, key: K, value: V): void`. There is no hook for decoding or validation: a validated type is built by an associated function returning a `Result` (`Email.parse(text)`), so a value of the type is valid by construction. A hook belongs to a type it works on and is declared in that type's own file — an operator hook in one of its operand types' files, every other hook in its `self` type's file — and applies wherever values of that type reach, whether or not it's exported. Hooks are never imported: what `a + b` means never depends on which files are imported. An operator between two types you own neither of needs a record type of your own to wrap one of them, which is what every non-operator hook already required.

## 7. Files and imports

- A `.sk8` **file** is the unit of code. There are no module objects or re-exports; directories are path segments.
- `export` marks a top-level declaration as importable. `import lib.users [User, loadUser as load];` names the file by its dotted path from the source root, then lists the names it uses in brackets. There are no relative imports, wildcards, or default exports.
- **Packages** are imported by namespace and name, both after a single `@`, then an optional path to a file inside the package: `import @acme.billing [Invoice];`, `import @acme.billing.stripe [StripeClient];`. A namespace is an identity, such as an organisation or a user. Your own files never start with `@`, so a package can't collide with them.
- **The standard library is the `@skate` packages**, which ship with Skate and are always available: `import @skate.http [Request, Response];`, `@skate.sql`, `@skate.html`, `@skate.json`, `@skate.test`. Official packages that don't ship with Skate will live under `@skate` too; database drivers aren't among them, since `@skate.sql` has SQLite and PostgreSQL built in (§5, *Databases*). Other packages are listed in `skate.toml` (below); where they're stored never affects imports.
- `import` and `export` appear only at the top level of a file.
- **Built-in names** need no import: `Result`, `Error`, `ok`, `failure`, `Map`, `Set`, `Iterator`, `Text`, `Data`, `never`, `panic` and the built-in types. Every other bare name is declared in the file or imported.
- A name is declared once per file (`self` functions once per type). Circular imports are allowed. Unused imports are a lint warning.

### The environment

- **`@skate.process` exports the environment variables**, as `Environment`, which is `Map<string, string>`: `import @skate.process [Environment];`. **`Environment.read()`** reads them, so a program's own top-level constant is the once-per-load snapshot (`constant environment = Environment.read();`), computed by the rule every top-level value follows. It is a plain map, so everything a map does reads it -- `environment['MODE'] ?? 'prod'`, `has`, `lookup` for a named `MissingKey`, and `for (constant { key, value } in environment)`. **The entries are sorted by name** (a map's order is a guarantee, and `envp`'s order is not Skate's to promise), **the first of a repeated name wins**, as `getenv` does, and a name or value that isn't UTF-8 is left out, since it cannot be a `string`. There is **no way to change the environment**: `setenv` races with reads on other threads, and a child process will take its environment as an argument instead.
- **A record type says what a deployment must set**, and **`Environment.decode(Settings, environment)`** reads one out of any `Map<string, string>` -- the process's, or one a test or a `.env` reader built. Values arrive as text, so each is read into its field's type as a form's values are: `PORT: integer` from `'8080'`, `MODE: 'dev' | 'prod' = 'prod'` validated against the type and `'prod'` when unset, `DEBUG: boolean | null = null` optional and `null` when unset. A variable whose field has no default must be set, even one that can be `null`: the default in the type is the fallback, so code reads `settings.MODE`, never `settings.MODE ?? 'prod'` (which is E0317, since it can't be `null`). `FOO=` is *set and empty*, which POSIX distinguishes from unset, so it satisfies a `string` field. A variable holds one piece of text, so **an array or nested record field can't be filled**, and passing such a type is refused when the program is checked (E0429): declare `TAGS: string` and write `settings.TAGS.split(',')`, so the separator is in your code. Read it at the top level with `try`, and a missing or malformed variable stops the program from loading, saying which one.
- **A failure never shows the value.** `` `PORT` should be `integer`, but it's not one `` names the variable and the type it wanted, because a `DATABASE_URL` or an `API_TOKEN` in a boot log is a leaked credential and the decoder cannot know which variable holds a secret. Where the type lists its values, the message lists them: `` `MODE` should be `'dev' | 'prod'`, but it's not one ``.
- **Profile parameters** are the reviewed half of a deployment's settings: each profile in `skate.toml` lists its own under `[profiles.production.parameters]` (`payments = 'live'`, `signups = false`), and the app reads the selected profile's into a record type the same way, `import @skate.process [ProfileParameters];` then `constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.read());`. **The two sources are never merged:** the environment holds secrets and whatever differs between two machines, the profile holds behaviour you want reviewed, and anything you wouldn't want in `git log` belongs in the environment. Code reads a parameter named for what it controls (`parameters.payments == 'live'`), not which profile it's under. **`readProfileName()`** gives the profile's name (`'development'`) for the little code that has to know it, as a session cookie's `secure` default does; a choice you'd want reviewed is still a parameter. **Each profile lists its own**, with no shared block; a key a profile may leave out has a default in the type (`banner: string | null = null`). **`ProfileParameters` is `Json`**, since TOML's values are typed and nest: they take TOML's own types (text, numbers, booleans, literal unions, arrays, tables as records or `Map<string, …>`, a missing key as its field's default), and a test decodes one it wrote, `try Json.decode(Json, '{ "payments": "live" }')`. TOML's dates and times are refused for now (E0706): write an instant as RFC 3339 text with `Z` and read it into a `Timestamp`. **`skate check` checks every profile's table against the type** named at `ProfileParameters.decode`: a key the type needs and a profile leaves out (E0708, with a table to paste when the profile has none), a value of the wrong type (E0709), and a key nothing reads (E0711), so a profile that forgot `payments_url` fails on your machine, not at deploy time. A type that reaches `decode` through a program's own generic function isn't visible to the check, and the decoder still refuses at load. **Errors about a parameter show its value**, since the file is committed: `` `payments` should be `'sandbox' | 'live'`, but it's the string "test" ``. And `skate check` refuses a URL with a password in it (E0707).

### Packages

A project uses other people's code as **packages**: libraries listed in its `skate.toml` and fetched from git (a registry is **(later)**). A library is a project with a `[package]` table:

```toml
[package]
name = '@acme.billing'
version = '1.4.0'
exports = ['index', 'money']
capabilities = ['network']
```

- **Its name** is `@scope.name`; `@skate` is the standard library's. **Its version** is exact, `MAJOR.MINOR.PATCH`, and `0.x` is allowed: below `1.0` a minor change may break, above it only a major one may.
- **`exports`** lists the files dependents may import: `import @acme.billing [total];` reaches its `index.sk8`, `import @acme.billing.money [Money];` its `money.sk8`, and nothing else. An exported declaration can't show a type from a file that isn't exported (E0221). A package's own files import each other by their paths inside it.
- **`capabilities`** says what its code needs by itself, and `skate check` and `skate package` confirm it from the code: `environment` (reading environment variables, a profile's parameters or its name: `readProfileName()` lets code behave one way in production and another under `skate test`, so a package that does it needs `environment` and a project granting it sees that; a package that makes a `SessionStore` reads it for `secure`), `network` (making an HTTP client with `HttpClient.configure`) and `files` (opening a file with `FileReader.open` or `FileWriter.open`, or removing one with `File.remove`; opening a database with `Database.configure` needs both, since its URL decides which), `commands` (naming a program to run with `Command.configure`), `log`, `crypto`. Using a value the app hands it, such as a `Database` the app configured, needs nothing. Neither does writing to standard output or error (`print`, `stdout`, `stderr`), which reaches no file, network or secret. A package that needs none is **pure**. This is sound because only the standard library may declare a `native`: a package has no other way to reach the machine.

A project lists what it uses in `[dependencies]`, each with one exact version (the tag `v1.4.0`) or one full commit, and the capabilities granted:

```toml
[dependencies]
'@acme.billing' = { git = 'https://example.com/acme/billing.git', version = '1.4.0', allow = ['network'] }

[packages]
minimumReleaseAge = '7d'
```

- **A project imports only what it lists**, and a package only what its own `skate.toml` lists.
- **One version of each package** is chosen by minimal version selection: every requirement is a minimum, and each package gets the newest version anything requires. Two versions that aren't compatible are an error, never two copies.
- **A grant covers the dependency and everything it pulls in**: a package reached through it must need no more than it was allowed (through several dependencies, no more than each allows).
- **`skate.lock`** records exactly which code that is: each package's version, commit, tree hash and capabilities (`docs/packages.md`). It's JSON, since a program writes it rather than a person (Skate's files people write are TOML), laid out so the same lock is always the same bytes and a change is a small diff. It's committed, and written only by `skate package`. `skate check`, `test`, `serve` and `build` read packages from the per-user cache (`~/.skate/packages`, or `$SKATE_HOME/packages`), checking each against its hash, and never fetch.
- **No install scripts**: fetching a package only writes its files. Nothing it contains runs until the program does.

The commands:

- **`skate package add @acme.billing <git url> [1.4.0]`** adds a package or changes its version (the newest accepted version when none is given). It shows what the package needs, with the call that needs each capability, and asks to allow it; without a terminal, `--allow network,files` grants them.
- **`skate package remove @acme.billing`**.
- **`skate package fetch`** puts every locked package in the cache, writing the lock if it's missing.
- **`skate package upgrade`** reports newer versions and changes nothing; `--write` moves each dependency to its newest compatible version. A version that needs a capability it didn't is shown in a block that can't be missed, and isn't accepted until it's granted again.
- **`minimumReleaseAge`** refuses a version younger than it (7 days by default; `'0s'` turns it off), against releases hijacked and pulled within days. A git tag's date is set by its author, so every command says the age can't be trusted the way a registry's will. `skate package add … --skip-release-age` accepts one version early, for testing; the lock records it for that version only.
- **Checking a new version's exported API against its version number** (a breaking change needs a new major) is **(later)**.

## 8. Control flow

<!-- fragment: statements with no enclosing function -->
```sk8
if (user.active == false) {
    return response.setStatus(Status.forbidden);
} else if (user.locked) {
    return response.redirect('/unlock');
}
return response.setStatus(Status.notFound) if (post == null);    // postfix if
constant label = (count > 0) ? 'some' : 'none';                 // ternary
constant badge = match (status) {                               // match as an expression
    'paid' | 'refunded' => 'green',
    'pending' => 'amber',
    else => 'grey',
};
for (constant order in orders) {
    continue if (order.cancelled);
    total += order.amount;
}
```

- **No truthiness.** Logic uses `&&` and `||`; there's no `!`: write `x == false`.
- **Postfix `if`** guards a single `return`, `fail`, `continue`, `break` or call that never returns (such as `panic(…)`). It has no `else`, and can't guard an assignment.
- **Ternary:** the condition is in parentheses, and ternaries don't nest.
- **`match`** is exhaustive, with `else =>` as the catch-all and arms separated by commas. An arm can list alternatives with `|`; since literal types can form unions, `'paid' | 'refunded'` is simply the type holding either value. As a statement, its arms are blocks; as an expression, every arm is an expression, or a block that ends by leaving (`return`, `fail`, `break` or `continue`; E0520 otherwise), so an arm can log on its way out: `else => { context.log('warning', 'no user'); return response.setStatus(Status.notFound); },`. There's no `switch`.
- **`defer <statement>;`** runs the statement when its block ends, on every way out of it (its end, `return`, a failure passed on by `try`, `break`, `continue`), newest first: `defer db.rollback();`, `defer file.close();`. The whole statement runs then, seeing values as they are at that point, so a cleanup that should sometimes be skipped says so itself: `defer if (kept == false) { remove(path); }`; there's no cancelling a `defer`. It can't leave in turn (`return`, `fail`, `try`, `break` and `continue` in it are E0521, and a deferred `Result` is E0518, so a deferred cleanup can't fail), it can't be a declaration (E0522), and it doesn't run on a panic, which ends the request. Only inside a function body.
- **Loops:** `for (constant x in iterable)` (anything with an `@iterate` hook) and `while (condition)`. No C-style `for`, `do … while` or `loop`. Compound assignment `+=` `-=` `*=` `%=`; **no `/=`** (E0347), because `integer / integer` is a `decimal`, so it could never work on the commonest number type — write `x = x.divideWhole(2)` for a whole number, `x = x / 2` for a `decimal` or `float`. No `++` or `--`.

## 9. Errors

<!-- fragment: lines from different files, shown together -->
```sk8
type Id<$Entity> = { value: integer };                                    // a phantom parameter

export constant loadUser = (db: Database, id: Id<User>): Result<User, NotFound | DatabaseError> => {
    constant user = try db.fetchOneOrNull(User, sql`SELECT * FROM users WHERE id = {id}`);
    return ok(user ?? fail NotFound({ reason: `no user {id.value}` }));
};
constant user = try loadUser(db, id);                                     // pass the failure on
constant name = user.nickname ?? user.email;                              // fall back
constant config = loadConfig() ?? panic('config missing');                // a bug, not an error
fail InvalidId({ id }) if (id < 1);                                       // an expected failure
constant answered = route.handle(context).catch((error) => ok(response.answer(error)));
```

- **Errors are values** of type `Result<T, E>`; there are no exceptions (**provisional**). Error types extend the built-in abstract `Error`, which requires a `message` getter: `failed.message`. `@skate.errors` provides `SimpleError` for one-off errors, and the errors the language's own operations produce, such as `OutOfRange`. **A function names the errors its caller handles one by one**, as a union of concrete types (`Result<User, NotFound | Disabled>`), and **says `Error` where every failure is treated alike**, as a web handler's are when each becomes a status code: `Result<Response, Error>`. `try` passes on any error into an `Error`.
- `ok(value)` and `failure(error)` build `Result`s. Returning a bare value from a function that returns a `Result` is an error. **A `Result<void, E>` function may end without a `return`**, and that is success: `return ok();` is needed only to finish early. **`fail e`** is short for `return failure(e)`. **`panic`** is a standard function returning `never`. `Result<T, never>` is just `T`.
- **`try expr`** passes a failure on to the caller (its errors must fit the caller's error union). It applies only to the expression it prefixes: `(try loadUser(id)).email` (**provisional**).
- **`??`** (chainable): when the left side is `null` or a failed `Result`, the right side is used. It can be a value, a `never` expression, or `return`/`fail`/`panic`/`continue`/`break`. On a `Result`, only control flow is allowed; recover with `.catch`.
- **`.catch((error) => …)`** returns `ok(…)` to recover or `failure(…)` to fail differently.
- **`tryMap`** takes a callback returning a `Result`, and stops at the first failure (**provisional**). It has no siblings yet: a `try` version of every function would be a name per variation, so `tryFilter`, `tryReduce` and `tryFind` wait **(later)** for one mechanism that covers them all.
- **Error return traces:** the runtime records each step a failure takes (`try`, `fail`, `??`, `.catch`) and shows them in the development profile's error pages, logs and test failures. A failure made while handling another (`?? fail`, a `.catch` that fails) continues the handled one's trace, so the trace shows the whole path. `?? panic(…)` keeps the failure as the panic's cause, trace included; `?? continue` and `?? break` drop it.
- **Panics** stop the run with a stack trace: `panic(…)`, integer overflow (every sized type), division by zero, writing past an array's end, a failed write through `[ ]`, and running out of the run's time or memory.

## 10. Collections and lookup

- Arrays `$Item[]`, `Map<$Key, $Value>`, `Set<$Item>` and lazy `Iterator<$Item>`. There is no tuple type: positions are never typed separately, and two things come back as a record (`(): { profile: Profile, orders: Order[] }`). A map's entries iterate as a `{ key, value }` record (`for (constant { key, value } in prices)`), destructured with the record form. **Maps and sets keep insertion order, and that is a guarantee, not an implementation detail** — code may rely on it. Two things follow: `Map(record)` is ordered by field *name*, because a record value has no written order to keep (building one up with `set` keeps the order you gave); and `remove` is **linear**, since keeping the order means closing the gap. Both work with `for` and as lazy iterators. `map`, `filter`, `reduce((total, item) => …, initial)` and the rest are eager on arrays and lazy on iterators. Arrays grow with `push` and `insert`, shrink with `pop`, `shift` and `remove(index)` (`pop` and `shift` give `null` when empty), and copy a range with `slice(start, end)`. Searching: `find` and `findIndex` with a test; `has`, `indexOf` and `lastIndexOf` with a value (`has` is the same word on `Map`s and `Set`s; `indexOf` gives `null` when absent, never `-1`). Strings have `contains`, `indexOf` and `lastIndexOf` counting in characters, and `slice(start, end)` counting the same way (§5, *Primitives and numbers*). Emptiness is `length == 0`: there's no `isEmpty`.
- **`x[k]` is lenient** (it returns `$Value | null`); **`x.lookup(k)` is precise** (it returns a `Result`: `Result<$Value, IndexOutOfRange>` for an array, `Result<$Value, MissingKey>` for a map, and what its `@get` declares for your own type). `x[k] = v` needs `x` to be `mutable`; writing past an array's end panics, as does `x[k] += v` when there's no entry to update.
- Records use `.field`, or `['field']` with a literal key. Maps use `[key]` and `.lookup(key)`. A `Json` value uses `['key']` and `[0]`, giving `Json | null`.
- **Null-safe access** with `?.` and `?.[`: `data['user']?.['address']?.['city'] ?? 'n/a'`. `value?.f(…)` calls a `self` function only when `value` isn't `null` (the arguments aren't evaluated otherwise), and gives `null` when it is.
- **Maps are built by conversion**, not with a literal of their own: `Map({ apple: 1.20, pear: 0.80 })` turns a record whose fields share a type into a `Map<string, decimal>`. A record's fields have names, so that gives text keys; a map keyed by anything else starts empty — **`Map()`**, typed from where it goes, as `[]` is — and is filled with `set`. **`Set()`** is the same for a set, though `Set([])` also works, an empty array being a `never[]`. Braces always mean a record; `Map(…)` converts it. Skate arrays have no keys.
- **Sets are built the same way**, from an array or any other iterable: `Set([1, 2, 3])`, with duplicates dropped.
- `Map` keys and `Set` items must be comparable with `==`: nothing inside them is a function or an iterator. The same goes for `==` and `!=` themselves.
- **The built-in types' functions need no import:** `name.trim()`, `line.split(',')`, `items.map(…)`, `items.push(item)`, `counts.set(key, 1)`, `tags.union(other)`, `price.toFixed(2)` (on a `decimal` or a `float`). They're ordinary `self` functions declared in the standard library's file for each type (`@skate.string`, `@skate.bytes`, `@skate.array`, `@skate.map`, `@skate.set`, `@skate.number`, `@skate.iterator`), which are never imported. A function that changes its value (`push`, `sort`, `set`, `add`) needs a `mutable` binding. Text is read as a number on the number's type, as `Timestamp.parse` reads a time: `integer.parse('42')` and `decimal.parse('12.50')` return a `Result` that fails with `InvalidNumber`.
- **Sorting:** `items.sort()` sorts in place and is stable. Numbers and strings sort on their own; anything else takes a comparison answering an **`Ordering`** (the built-in name for `'less' | 'equal' | 'greater'`, what `@compare` returns too): `products.sort((a, b) => a.price.compare(b.price))`, with `a` and `b` swapped for the reverse order. `compare` is an ordinary function on numbers and strings (strings by code point).

## 11. Templates and embedded languages

- **Backtick literals** are templates. A bare `` `…` `` is a text template. `` html`…` ``, `` sql`…` ``, `` regex`…` `` and `` redis`…` `` are labelled with a language imported like any name (`import @skate.html [html];`), and libraries may add languages later. A label may be separated from the backtick by a space, which the formatter removes. The only escapes are `` \` ``, `\{` and `\\`; a `}` outside a hole is literal.
- **Holes** `{expr}` are filled immediately; **placeholders** `{$name}` are filled later with `.fill({ … })`, which gives values to some or all of them (a query runs only once every placeholder is filled: `db.fetchAll(Row, query.fill({ since }))`). A template's placeholders are part of its type: `Text<{ name: string }>`. A text template may use fewer placeholders than a type offers, never more: `` `{$day}/{$month}` `` and `'-'` both fit `Text<{ day: string, month: string, year: string }>` (`Html` and `Sql` need exactly the same placeholders). **`string` is `Text<{}>`** (**provisional**).
- **A text template's holes show** text as itself, numbers exactly (`2.50`), `boolean`s, `null` as nothing, a query as the SQL it will run with `?` for each bound value (never the values themselves — `db.preview(query)` writes those), a page as its markup, and record types through their `@toString`; arrays, maps and `Result`s are errors that say how to turn them into text (`{items.join(', ')}` for an array of text, `` {items.map((item) => `{item}`).join(', ')} `` for any other items). **A hole merges a template of its own language and shows every other.** A text template in a text hole is still being built, so its placeholders become the enclosing template's; a template of another language — a query, a page — is a finished thing being shown, so it must have no placeholders left, and it shows as its own text. One that still has them is refused with the `fill` that finishes it (for a query, on the query: its placeholders are values it will bind, not text to splice). A placeholder accepts anything a hole can show (`{ @toString }`) unless an annotation says more (`Text<{ count: integer }>`); **`fill`** gives values to placeholders by name and returns the template with the rest still open, so filling every one finishes it: a `string`, or a query or page with nothing left to fill (`` email.fill({ name }).fill({ readyDate }) ``). Whether it had to be finished is decided where it goes: a template with placeholders left where a finished one is needed is refused there, naming them (E0604). A name the template has no placeholder for is refused at the `fill` (E0602).
- **`fill` given a template of the template's own language merges it, as a hole does**: its open placeholders join the ones left open, so `` `my name is {$firstName}, my full name is {$fullName}`.fill({ fullName: `{$firstName} {$lastName}` }) `` is a `Text<{ firstName, lastName }>` with one `firstName`, shown in both places once it's filled. The value may even reuse the name it fills, which keeps that placeholder open for the next `fill` (`` page.fill({ head: html`<link …>{$head}` }) ``). A query given to a placeholder is spliced in with its values, finished or not, since a query is never a value to bind. A placeholder declared as a template type takes one with placeholders of its own: `Html<{ head: Html }>` takes any page, and what it brings stays open. **Placeholders merge by name wherever templates are put together** (`fill`, `+`, a hole): one with no annotation takes the other's type, and two declared as different types are refused (E0601), even when one fits inside the other (`integer` and `integer | null`), since keeping either would quietly change what the other declared.
- **A template can choose between variants**, by the values of some of its placeholders: a translated message's `.match` (*Translated messages*, §12). `fill` fills the variants too, and the template becomes its chosen variant once each placeholder it's chosen by has a value; until then it's open like any other. A template literal can't write one yet **(later)**.
- **What a hole does depends on the value's type:** a fragment of the same language is inserted as code or markup, and anything else is data, which is escaped or bound (**provisional**). Templates combine through holes, `+` and `join`.
- **SQL:** a value in a hole becomes a bound parameter (text, numbers, `decimal`, `boolean`, `null`), never part of the SQL text; a query (`Sql`) in a hole is spliced in with its own values. `"{x}"` becomes a quoted identifier (with `"` doubled); `'{x}'`, `${x}`, a hole in a comment and a `?` are errors. After an `ORDER BY` item a hole is a sort direction: `'ASC' | 'DESC'` is checked when compiling, a `string` when the query is built (anything else makes the query fail when it runs). Queries join with a query between them, `conditions.join(sql` AND `)`, never with text. A query's placeholders take any value SQL can bind and are given when it runs, or earlier with `fill`.
- **HTML is parsed**, with errors for broken structure (closing tags are required). Loops and conditions are ordinary expressions (`{users.map((user) => html`<li>{user.name}</li>`)}`). There are no components: reusable pieces are functions returning `Html`, called in a hole. `Html` alone has no open placeholders (`Html<{}>`), as `string` is `Text<{}>`; there is no conversion between `Html` and `string` either way.
- **Where an HTML hole sits matters:** element text and quoted attribute values are escaped (`& < > " '`). In a URL attribute (by the HTML standard's names: `href` and `src` on any element, `action` on `<form>`, `formaction` on `<button>` and `<input>`, `cite`, `poster` on `<video>`, `data` on `<object>`, and SVG's `xlink:href`; every other attribute, `data-*` ones included, is text), a hole that is the whole value has its scheme checked (only `http`, `https`, `mailto`, `tel` and relative URLs pass; anything else is replaced and logged), and a hole after a path or `?` is percent-encoded: `href="/search?q={query}"`. A browser decodes a `javascript:` URL before running it, so a hole after a fixed `javascript:` is an error in any attribute (`href="javascript:greet('{name}')"`), as is one after any other fixed scheme but those four in a URL attribute (`src="data:text/html,{body}"`, E0649) and one after a hole and a `:` that could make a scheme together (`href="{a}:{b}"`, E0643). A `boolean` or `null` hole as a whole attribute value includes or leaves out the attribute: `disabled="{isDisabled}"`, and `title="{nickname}"` is left out when `nickname` is `null`. Holes in unquoted attributes, tag or attribute names, comments, and (for now) in `<script>` and `<style>` (inside SVG and MathML too), `on…`, `style=` and a few attributes that change how content is interpreted are errors; pass data through `data-*` attributes instead, or as JSON (next). **A `<meta>` tag takes holes as any element does**, escaped as attribute values (`<meta property="og:title" content="{title}">`, `<meta name="csrf-token" content="{token}">`), except in `content` when the tag has `http-equiv`, which makes that `content` an instruction to the browser (`refresh` can send the visitor elsewhere), so it is fixed text (E0642). **In SVG, what an animation sets and the values it sets it to are fixed text** (E0642): a hole in `attributeName`, `to`, `from`, `by` or `values` on `<set>`, `<animate>`, `<animateMotion>` or `<animateTransform>` is refused, whole or in part, since `<set attributeName="href" to="{target}"/>` in an SVG `<a>` would set the link's `href` to a `javascript:` URL that escaping can't stop. Their timing (`dur`, `begin`, …) takes holes as any attribute does, and so does a `<set>` outside SVG, which is an unknown HTML element there.
- **A hole that is the whole body of a JSON `<script>` writes its value as JSON:** under `type="application/json"` or `type="application/ld+json"` (in any case, with nothing else in the `type`), the hole takes plain data, checked as `Json.encode` checks it (E0416), and is written as `Json.encode` writes it, with `<`, `>`, `&`, U+2028 and U+2029 as `<`, `>`, `&`, ` ` and ` `, so no value can end the script and the JSON still reads back as the value. JSON's whitespace may stand around the hole, so JSON-LD is written as usual, `` html`<script type="application/ld+json">{recipe}</script>` `` or with the hole on a line of its own between the tags. A hole in part of the body (`[{first}, 2]`), a placeholder there, and a hole in any other script type are errors (E0635): build the whole value in Skate and make it the body.
- **Client libraries that run attribute text are outside what escaping can fix.** Alpine's `x-on:*`, `@*`, `x-data`, `x-init`, `x-bind:*` and `:*`, htmx's `hx-on*`, and `hx-vals` starting `js:` are JavaScript to the library that reads them. Skate escapes a hole there as in any attribute, which keeps it in the attribute, but the browser decodes the attribute before the library runs it, so `x-on:click="greet('{name}')"` runs whatever the name says. Put the value in a `data-*` attribute and read it from the expression: `` html`<button data-name="{name}" x-on:click="greet($el.dataset.name)">Greet</button>` ``.
- **There is no raw-HTML escape:** no hole inserts a `string` as markup. Markup is `Html`, built by `html` templates, so a renderer builds its output with templates too, choosing each element in code, and is safe by construction. The one exception is the standard library's own: Markdown has a renderer, `renderMarkdown` (*Markdown*, below), which can't write raw HTML either.
- **Placeholders are escaped like holes** in the same place. One in element text also takes `Html` (its type is `Html | { @toString }`); anywhere else it takes text only: `layout.fill({ title: 'Home', body: html`<p>Welcome</p>` })`.
- **The HTML parse is strict:** it never repairs markup the way browsers do. Every element is closed, a bare `<` in text is written `&lt;`, tag names are lowercase, and comments are kept as written. A browser drops a newline straight after `<pre>`, `<listing>` and `<textarea>`, so before a hole there the template writes one of its own for it to drop, and a value that starts with a newline keeps it.
- **Regular expressions** (`import @skate.regex [regex, Regex];`) are checked when the program is checked: `` constant isoDate = regex`(?<year>\d\{4})-(?<month>\d\{2})-(?<day>\d\{2})`; ``. A pattern runs in time proportional to the text whatever it holds, so no input can make it hang; that rules out lookaround and backreferences, which are errors saying what to write instead (E0681, E0682). Skate's three template escapes apply first, so every other backslash is written as usual (`\d`, `\.`, `\b`), and **a counted repeat escapes its `{`**: `\d\{4}`, `\p\{L}` (E0169 fixes `\d{4}`). **`\d` is `[0-9]`** and `\D` its complement, so a pattern can't accept digits `integer.parse` refuses; a digit in any script is `\p\{Nd}`. `\w`, `\s`, `\b`, `.` and `(?i)` are Unicode. Flags are written in the pattern: `(?i)`, `(?m)`, `(?s)`, `(?x)`.
- **Named groups are typed:** `(?<year>…)` makes `isoDate` a `Regex<{ day: string, month: string, year: string }>`, and a group that may not take part (under `?` or `*`, or in one branch of `|`) is `string | null`. `(…)` only groups; there are no numbered groups. A group's name is a field name, and each names one group (E0684).
- **Matching:** `matchWhole(text)` gives a `Match` when the whole text fits, and `matchFirst(text)` the first one anywhere, or `null`; `matchAll(text, limit = null)` gives every one, and `matches(text)` says whether the whole text fits, which is what a rule wants (`matchFirst(text) != null` asks whether it occurs anywhere). A `Match` is `{ text, start, groups }`, `start` in characters. `replace(text, to, limit = null)` replaces each match with `to`, text whose `{$name}` placeholders are the groups (`` isoDate.replace(text, `{$day}/{$month}/{$year}`) ``, or `'-'`): nothing else in it is special, so `$` and `\` are themselves, and a group that didn't take part writes nothing. `split(text, limit = null)` gives the parts between matches. `string`'s own functions are unchanged.
- **A hole in a pattern** holding a `string` matches that text exactly, as one unit, never as pattern syntax, so text from a request can't change what a pattern does; one holding a `Regex` splices it in with its groups and its own flags. Anything else is an error (E0685), as are a hole inside `[…]` (E0686, for now) and a placeholder (E0687). `Regex.compile(text)`, for a pattern whose syntax arrives at run time, is **(later)**. A pattern that can match empty text gets a warning (L0010).
- **Common patterns** are associated constants on `Regex`, each matching what its standard says: `Regex.email` (what a browser's `<input type="email">` accepts, not RFC 5322), `hostname` (RFC 1123; the 253-character total is checked with `length`), `ipv4` (dotted decimal, no leading zeros), `ipv6` (every RFC 4291 text form, `::` and an embedded IPv4 included; no zone), `ipv4Cidr` and `ipv6Cidr` (an address and a prefix length; the shape only: the bits after the prefix aren't checked, so `10.0.0.1/8` matches; telling one address from another, or a private one, needs a parser, **(later)**), `uuid` (RFC 9562's shape, any version; a UUID parser reads the version **(later)**), `e164` (a phone number as stored, `+15555550123`, not as typed), `slug`, `hexColor` (CSS Color 4) and `semanticVersion` (semver.org's own pattern, with `major`, `minor`, `patch`, `prerelease` and `build` groups). URLs, dates, card and postal numbers aren't offered: a pattern can't tell (`Url.parse` is **(later)**).

### A whole page

```sk8
import @skate.html [Page];

// Once, for the whole site:
constant page = Page.create(favicon = '/icon.svg')
    .addStylesheet('/css/site.css')
    .addScript('/js/app.js')
    .addMeta('description', 'Recipes from our kitchen');

// In a route:
constant entryPage = (title: string): Html => page
    .addStylesheet('/css/entry.css')
    .finish({ title, body: html`<h1>{title}</h1>` });
```

- **`Page`** is `Html<{ title: string, body: Html, head: Html }>`, an `html` template of a whole document waiting for its title, its body and anything more its head needs. **`Page.create(language = 'en', favicon = null)`** makes one: the doctype, `<html lang>`, UTF-8, the viewport phones need, `<title>`, the favicon's `<link rel="icon">` when one is given, and the open `{$head}` and `{$body}`. It adds no heading of its own. It's written in Skate in `@skate.html`, as any function returning `Html` could be.
- **`addStylesheet(url)`, `addScript(url)` (loaded with `defer`), `addMeta(name, content)` (`<meta name="…" content="…">`, where `name` is an `AllowedMetaName`, `'description'`, `'author'` or `'keywords'`, and `content` is escaped) and `addToHead(markup)`** each fill `head` with their tag and a new `{$head}`, and give back a `Page`, so the head stays open and tags come out in the order they were added. The shared part is built once as a top-level constant and each route adds its own. URLs go through the same check as any `href`.
- **`finish({ title, body })`** gives the page its title and body and closes the head, giving back a finished `Html`. Leaving out `title` or `body` is an error at the call that names it (E0305), and a page sent without `finish` is refused where a finished one is needed (E0604), naming what's open, with `.finish({ … })` as the fix.

### Markdown

```sk8
import @skate.markdown [renderMarkdown];

constant packagePage = (name: string, readme: string): Html =>
    html`<h1>{name}</h1><article>{renderMarkdown(readme, topHeading = 2)}</article>`;
```

`@skate.markdown` turns text written in Markdown (a README, a comment, a help page) into `Html` for a page. It has one function so far.

- **`renderMarkdown(text, topHeading = 1)`** renders CommonMark, with GitHub's tables, strikethrough (`~~gone~~`) and task lists (`- [x] done`): one dialect, with no switches. The result is `Html`, so it goes into an `html` hole or a `Page`'s `body` as markup, and isn't escaped again; text in it is escaped once (`&` and `&amp;` both become `&amp;`).
- **`topHeading`** is the level a `#` becomes, so a README under a page's own `<h1>` starts at 2; every heading moves down by the same amount and stops at `<h6>`. Only 1 to 6 are levels, and anything else panics. Headings get no `id`, since a generated one could clash with the page's own.
- **Nothing in the text can write markup of its own.** HTML written in it, a block or a tag in a line (`<script>`, `<img src=x onerror=…>`), is shown as text, as in doc comments. A link's URL passes the check a URL hole applies (`http`, `https`, `mailto`, `tel` or relative, after entities are decoded, in any case), and a link that fails, `javascript:` or `data:` say, is shown as its text alone. `<name@example.com>` links to `mailto:name@example.com`. An image loads only from an `https` or relative URL, since one from elsewhere would tell its host who's reading in plain text; any other is shown as its description. Images have `loading="lazy"`. A link or image title is escaped as an attribute. A code block's language becomes `class="language-…"` when it's letters, digits, `+` and `-` (`rust`, `c++`), and is left out otherwise.
- **It needs no capability**: rendering is work on the text, and nothing in it is fetched.
- CommonMark's own examples run against it in `skate-std`'s tests; those it renders differently are listed with the reason (mostly raw HTML).
- **(later):** footnotes, heading anchors, syntax highlighting, a base URL for relative links (which in a README point into the package, not the page), `rel` on links, a plain-text excerpt, and rendering doc comments with it.

## 12. Web runtime model

```sk8
// src/index.sk8, the entrypoint
import @skate.http [Application, NotFound, Routes];

type Context = { db: Database };
type Entry = { id: integer, title: string };

// checked once, at startup; nothing connects until the first query
constant database = Database.configure('sqlite:./data.db') ?? panic('invalid database settings');

constant handleEntry = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> => {
    constant entry = try context.db.fetchOneOrNull(
        Entry,
        sql`SELECT id, title FROM entries WHERE id = {request.params.id}`,
    ) ??
        fail NotFound({ reason: `no entry {request.params.id}` });
    return ok(response.setText(entry.title));
};

constant pages = Routes.create(Context).add('GET', '/entries/:id', handleEntry);

// what the server serves: the context, built once, and the function it
// calls for each request
export constant app = Application.create(context = Context({ db: database }), onRequest = respond);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));
```

- **`skate serve [--profile <name>] [path/to/skate.toml]`.** The source root defaults to `src/` next to `skate.toml`, and the entrypoint to `index.sk8` there. **Only the files the entrypoint reaches are compiled**: its imports, and theirs, followed file by file into packages too. They're compiled at startup, the top-level values are computed, and the application's `onStart` runs; the server refuses to start if any of them fails, showing why. **A file nothing imports isn't part of the program**, so an error in it doesn't stop the server; `skate check` checks every file, and reports it (with N0200 saying nothing imports it). Test files are never imported, so a server never loads them.
- **`skate serve -d` runs the server in the background**, as an option: the foreground stays the default, and is what a supervisor wants. It needs two files named in the profile, `[profiles.production.daemon] pidFile = '/run/guestbook/guestbook.pid'` and `logFile = '/var/log/guestbook/guestbook.log'`, each absolute or relative to the profile's `workingDirectory`. They're optional in every profile, a declared one too; `-d` without them is refused with the lines to add (E0722). `skate serve -d` reads `skate.toml`, compiles the project and binds the address (so a busy one is reported in the terminal), then forks: the server leaves the terminal, changes to the working directory, and sends its standard output and error (the log, a panic, anything printed early) to `logFile`, adding to the end of a file it makes readable by its owner and group only; then it computes the top-level values, runs the application's `onStart` and starts serving. **The command returns only once the server is serving**, so a deploy script's next line can send it a request; a server that can't start (a compile error, a busy address, a top-level value or an `onStart` that fails) is reported as the foreground reports it, the command fails, and nothing is left running. **The pid file is written whenever the profile names one**, in the foreground too, and locked (`flock`) for as long as the server runs: a second server with the same file refuses, naming the first's process id; a file nobody holds was left by a server that stopped without removing it, and is replaced; the server removes it when it stops. Unix only: elsewhere, `-d` and the commands below refuse.
  - **Signals.** SIGTERM (or Ctrl-C) stops accepting connections, lets running and waiting requests finish, sends each WebSocket the server holds 1001 (going away) and runs its `onClose`, all within `shutdown_timeout`, and exits; a connection still open then is dropped, and the log counts them (`closing 12 connections still open after shutdown_timeout`). **The server accepts connections only once it handles signals**: until then, while it compiles and computes the top-level values, a connection is refused, so anything that waits for its port to accept one can then signal it safely. **SIGUSR1 opens `logFile` again**, nginx's and Gunicorn's convention, so log rotation moves the file away and then signals. **SIGHUP reloads** (below), in the foreground too, where a supervisor sends it to reload (systemd's `ExecReload`) rather than to say a terminal has gone.
  - **Reloading.** SIGHUP, or `skate serve reload`, reloads everything: the server reads `skate.toml` again (a `.sk8r` is read again from the disk, with the `skate.toml` built into it), compiles every file the entrypoint reaches, computes the top-level values and runs the new version's `onStart`, on a thread of its own while it goes on serving. **Requests that are running finish on the old version; new requests run on the new one once it has loaded; each request runs on one version from start to end**, its code, its constants and what its profile lets it open and connect to. The old version's top-level values and the connections its handles kept pooled (SQLite, Postgres, Redis) are let go once its last request has ended, and each worker drops its copies of the old constants then too, idle or not; the new version opens its own. **A reload that fails keeps the old version serving**, and the log says why in full: an error in the code or in `skate.toml`, a top-level value that fails (`try` on a parameter the new code wants and the profile doesn't give), constants over `[limits] shared` (E0720), or an `onStart` that fails. What the new `skate.toml` changes applies with the reload: the profile's `parameters`, `limits.memory` and `limits.shared`, `log.minimum_level` and `log.requests`, `[daemon]`'s `rotateLog` and `keepLogs` (from the next boundary), `[files]`, `[network] destinations` and `[http] trustedOrigins`. **A few settings are read only as the server starts**, and a `skate.toml` that changes one is refused, naming each with its old and new values, while the old version keeps serving: `server.address`, `server.workers`, `server.queue`, `server.shutdown_timeout`, `limits.time` and `limits.body` (the I/O threads apply those two before a request reaches a worker), `timers.maximum`, `[websockets]`'s five, `[eventStreams]`'s three, `workingDirectory`, and `[daemon]`'s `pidFile` and `logFile`. Restart the server to change those, or change them back to reload the rest. The old version's timers keep running while it's kept, and go with it (see *Timers and shared values*). **A WebSocket belongs to the version that accepted it**, its runs on that version's code, constants and grants, and a reload doesn't move it: after a reload that serves, new handshakes go to the new version at once, and **the old version's connections are closed with 1012** (service restart, which a client takes as "reconnect"), **spread evenly over 10 seconds**, or over `shutdown_timeout` if that's shorter: of 10,000 connections, one every millisecond, since every client reconnects at once and 10,000 handshakes in one instant would overflow the queue into 503s. Each is closed once the event it's running has ended, so what that event sends still arrives, and its `onClose` runs on the old version, which is let go of only once the last has gone (and its last request has ended). A reload that fails closes nothing. The log says each step, at `info` unless it's an error:

    ```
    reloading (SIGHUP): reading /srv/guestbook/skate.toml and compiling the project
    shared memory: 3.1MB per worker × 8 workers + 0B of bytes kept once = 25MB of 256MB
    reloaded: version 2 (code 4e1f09a2c7b3) serves new requests, and requests already running finish on version 1; closing 3,412 connections of version 1 over 10s (code 1012); changed: the code, parameters
    version 1 has finished its last request: its top-level values and connections are released
    ```

    (the `closing` part only when the old version holds WebSockets; the last line comes after the last one's `onClose`)

    or `reload failed, so version 1 keeps serving: the project has errors` with the errors on the lines after it, or `reload refused, so version 1 keeps serving: … changes a setting the server reads only as it starts, …` with each setting (`server.address: 127.0.0.1:8080 → 127.0.0.1:9090`). The startup line names the first version's code too (`listening on http://127.0.0.1:8080 (8 workers, production; version 1, code 0b44e1d97a2c)`): the code is a short hash of the compiled program, so a reload says whether the code changed. **A SIGHUP while a reload is loading starts one more reload once it has finished**, never two at once, however many come: the files may have changed again since the first began, and the server ends up on them as they were at the last signal. Under the development profile the server also reloads itself whenever a file changes (*Development mode*, below).
  - **`skate serve reload` checks first.** It reads `skate.toml` and compiles the project exactly as the server would, with the same `--profile` and project, and compares the settings read only at start with the ones the server started with, which it records beside its pid file (`<pidFile>.settings`, removed when it stops). Any error, or a setting that needs a restart, is shown in the terminal and nothing is sent, exiting with 1; a clean project gets SIGHUP, and the command says so and that the log says when the new version serves. What can't be checked without running the project, a top-level value that fails or constants over `[limits] shared`, only the log reports. It exits with 3 when there's no server to reload. Reporting the outcome back to the command, through a control socket, is **(later)**.
  - **`skate serve stop`** sends SIGTERM and waits until the server has gone (up to `shutdown_timeout` and ten seconds), and succeeds when none was running. **`skate serve status`** says whether it's running, its process id, since when (the time it wrote the pid file), the profile and the address `skate.toml` gives, then **what the server is doing**, and with `--format json` writes the same as a `server` object beside the empty `diagnostics`; it exits with 0 when the server is running and 3 when it isn't, as LSB init scripts do, and 1 when it can't tell. The command can't ask the server anything, so **the server writes its counts beside the pid file every 5 seconds**, as `<pidFile>.status` (under another name first, then renamed over the last, so a reader never finds half of one; removed when it stops), and `status` prints the last:

    ```
    running        process 4127, since 2026-11-16T09:12:44Z
    profile        production
    address        127.0.0.1:8080
    pid file       /run/chat/chat.pid
    workers        8 (3 busy), 0 requests waiting
    connections    3412 open of 10000 (3398 WebSocket, 14 event streams)
    groups         212 (3398 members), 9 connections closed for falling behind since start
    timers         14 waiting
    subscriptions  2
    counted        3s ago, at 2026-11-16T09:13:04Z
    ```

    The workers running and busy, and the requests (with the connections', timers' and channels' runs) waiting for one; the WebSockets and event streams open, each counted, of `websockets.maximum` and `eventStreams.maximum` together; the groups with members across every `ConnectionGroups`, their members (a connection in two groups counts in each), and the connections closed since the server started for falling more than their buffer (`websockets.buffer`, `eventStreams.buffer`) behind; the timers waiting and the subscriptions. While a reload's old version is being let go of, a line says what it still holds (`version 1      being let go of, with 2 WebSockets, 1 event stream, 1 timer and 0 subscriptions`). In the JSON they're the `server` object's `counts` (`connections`, with `webSockets` and `eventStreams`, `groups`, `timers`, `subscriptions`, and the same `versions` one by one), or `null` when the server isn't running or hasn't counted yet: an addition to the document, which still has `schemaVersion` 1. **Whether the server runs is still the pid file's lock**: a server that was killed leaves its last counts behind, and `status` says it isn't running and shows none of them. A control socket that answers live **(later)** would serve the same counts. **`skate serve reload`** checks the project and sends SIGHUP (above). Each finds the server through the profile's `pidFile`, so it takes the same `--profile` and project as the `skate serve` that started it (`skate serve stop --profile qa path/to/skate.toml`); a profile with no `pidFile` is refused with the line to add. The names are reserved: a project in a folder called `stop` is served as `skate serve ./stop`, and a bare `skate serve stop` in a folder holding one is refused as ambiguous.
  - **Rotating the log.** A server started with `-d` rotates `logFile` itself when the profile says how often: `[profiles.production.daemon] rotateLog = '1d'` and `keepLogs = 14`. `rotateLog` is a number of hours that divides a day, `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'` or `'12h'`, or a whole number of days (`'1d'`, `'7d'`); anything else is refused, listing those (E0723), and whole days written in hours (`'48h'`) are moved to days by the fix. **Boundaries are counted in UTC**, never from when the server started: hours from midnight, so `'6h'` rotates at 00:00, 06:00, 12:00 and 18:00 UTC every day, and days from 1 January 1970, so `'1d'` rotates at midnight UTC and `'7d'` every seven days at midnight UTC, counted from that date (on Thursdays). At a boundary the server renames the file for the period it holds, `guestbook.log.2026-11-16`, with the hour for an interval in hours, `guestbook.log.2026-11-16T09`, both in UTC; opens a new `logFile`, as SIGUSR1 does, and says so as its first line; then compresses the renamed file to `guestbook.log.2026-11-16.gz` with gzip on a thread of its own, readable by its owner and group as the log was, and removes it. **`keepLogs` is required with `rotateLog`**, and refused without it, with the line to add (E0724): after each rotation the compressed logs beyond the newest `keepLogs` are deleted. Only names the rotation writes (the log's name, a dot, a date, optionally the hour, a number and `.gz`) are counted or deleted; anything else in the folder is left alone. `keepLogs` without `rotateLog`, and `rotateLog` without a `logFile`, are refused too (E0724). As the server starts, a renamed file a stopped server left uncompressed is compressed, and a `logFile` an earlier run left with entries from an earlier period is renamed for that period first, so each file holds its own. Should a rename find its name taken (a reload changed the interval), a number is added, `guestbook.log.2026-11-16T09.1`. A reload applies a changed `rotateLog` or `keepLogs` from the next boundary (the file being written keeps the start of its period for its name); `logFile` needs a restart. **The foreground doesn't rotate**: it logs to standard error, for the supervisor to keep, and a profile with `rotateLog` run in the foreground says as it starts that it isn't rotating, rather than being refused, since one profile may run either way. Rotation is by time only, never by size. **Use the built-in rotation or logrotate, not both**: each would move the file the other expects.
  - **Rotating the log with logrotate** instead: leave `rotateLog` out, and have logrotate move the file, then send SIGUSR1, which still opens `logFile` again. With logrotate (`delaycompress` leaves the moved file alone until the next rotation, by which time the server has let it go):

    ```
    /var/log/guestbook/guestbook.log {
        daily
        rotate 14
        compress
        delaycompress
        missingok
        notifempty
        postrotate
            kill -USR1 "$(cat /run/guestbook/guestbook.pid)" 2>/dev/null || true
        endscript
    }
    ```

  - **Restarting after a crash is a supervisor's job, not the daemon's.** Under systemd, run the server in the foreground: systemd restarts it, sends SIGTERM to stop it and SIGHUP to reload it (`systemctl reload guestbook`), and keeps its log from standard error (`journalctl -u guestbook`):

    ```
    [Unit]
    Description=Guestbook
    After=network.target

    [Service]
    User=guestbook
    ExecStart=/usr/local/bin/skate serve /srv/guestbook/guestbook.sk8r
    ExecReload=/bin/kill -HUP $MAINPID
    Restart=on-failure
    # Longer than the profile's shutdown_timeout, so requests can finish.
    TimeoutStopSec=40

    [Install]
    WantedBy=multi-user.target
    ```

- **`skate build [path/to/project | app.sk8r] [--emit <what>] [-o <path>] [--only <name>]`** compiles the project into a **`.sk8r`**, which holds **only the files the entrypoint and the declared scripts reach** (§15): their imports, and theirs, followed file by file, a package's files included only when reached and a package nothing imports not at all. A file nothing imports, a test file among them, isn't compiled or shipped, so an error in it doesn't stop the build (`skate check` reports it). **`skate serve app.sk8r`** runs it without the source. **A `.sk8r` carries the project's `skate.toml`**, checked when it's built (a setting with an error stops the build) and verified against its hash when it's read, and runs under that file's profiles only: a built program is the code and its reviewed settings, and a deployment adds environment variables and `--profile`. A `skate.toml` beside the `.sk8r` isn't read; one that differs from the one built in is named in a warning when the server starts, so a new build copied over an old folder never runs under the old settings. Changing a setting means building again; naming another file at startup (`--config`) is **(later)**, if it proves needed. The server's first line names the settings it runs under and its working directory. `--emit` chooses what to write: `bytecode` (the default), `listing` (the bytecode as text, a `.sk8listing`) or `intermediate` (the typed form the checker hands the compiler, a `.sk8intermediate`); `native` **(later)**. **Every form is written to a file**, `<project>.<extension>` beside `skate.toml` and named after the directory holding it, unless `-o` names another; `-o -` writes to standard output, and a `.sk8r` is never written to a terminal. **The text forms show what the program can reach**: its own functions, and the standard library's that they call, followed to the end (keeping every function a requirement or hook call could pick, and `Error`'s `message`, which the runtime calls). `--only index.respond` narrows a text form to one function, named by file and name as the listing names it, and shows any function, reached or not. The `.sk8r` itself holds the whole standard library; trimming it the same way is **(later)**, when its size or load time matters. Building goes **forward** through the pipeline (source, the intermediate form, bytecode) **or sideways** between bytecode's two forms (a `.sk8r` to its listing), **never back**: a `.sk8r` has no types left to make the intermediate form from. A `.sk8r` starts with a fingerprint of the bytecode format, and one written by another build of Skate is refused, naming the version that wrote it. Loading one verifies it and checks this Skate has every native function it calls. **`skate check app.sk8r`** checks it the same way and says what it is, then **reports what it may do**: the Skate that built it, what it runs, the source files it holds (`Source`, `sources` in the JSON), the files every profile may read and write, where it may connect, its packages and their capabilities, its embedded files, and each profile (the default first) with its address, working directory, limits, `[daemon]` files, log rotation, log and the entries it adds; then the `skate.toml` built into it (with `--format json`, all of it in a `program` object beside the diagnostics). What the code itself can do, the databases it names and the environment variables it reads are **(later)**: a `.sk8r` doesn't record them yet. The check covers the bytecode's structure, not yet its types (a typed verifier **(later)**). Reading a listing back in **(later)**.
- **`skate keys encryption | signing`** prints a new key for `@skate.crypto`: 32 random bytes in base64 for `EncryptionKey.parse`, or an ML-DSA-87 pair as PEM (the private key, then the public one) for `SigningKey.parse` and `VerifyingKey.parse`. A key is printed, never written to a file: it belongs in the deployment's environment or secret store.
- **`skate.toml` names the Skate it's written for: `[project] skate = '0.3'`**, the oldest version that runs the project, as `MAJOR.MINOR` (a patch release adds nothing a project can depend on). It's required (E0718), and the fix, which `skate check --write` applies, adds the running version. **Every command stops on it before reading any code** (`check`, `serve`, `test`, `build`, `package`), since an older Skate would otherwise fail somewhere in the middle on code it can't read: a Skate older than the version named refuses the project, saying which version to install (E0717), with no override and no download. A newer Skate runs a project written for an older one within the same major version, a promise that starts at 1.0; before 1.0 each minor version may change the language, so a project runs only on the minor version it names, and the same error's fix moves it to the running one (`skate check --write`, which says on a line of its own that it moved the project and to read that version's entry in `CHANGELOG.md`, then reports any code that has to change). The error, and `--write`'s line, also say what each version moved past changed that the move doesn't do by hand: **Skate 0.2 made `[files]` strict**, so a 0.1 project that opens files lists them (§12, `[files]`; E0719 gives the lines for a database file written in the code). There's one per project, never per profile: the code is the same in every one. A package names its Skate the same way, and the lock records it; a package this Skate wouldn't run as a project is refused when the program loads. Checking a project's minimum against its dependencies' is **(later)**: before 1.0 they can only name the same minor version anyway. From 1.0, using standard-library API newer than the project's minimum will be an error **(later)**.
- **`skate.toml` says what the program is at the top, and how it runs per profile.** `[project] skate`, `source` and `entrypoint` are the same everywhere. Everything else belongs to a profile, one per deployment: `[profiles.production.server] address` (`'127.0.0.1:8080'` by default, or a Unix socket `'unix:/run/app.sock'`), `workers` (a number, or `{ minimum, maximum }`; by default the CPU cores), `queue = { capacity = 256, wait = '10s' }`, `shutdown_timeout = '30s'`; `[profiles.production.limits] time = '30s'`, `memory = '128MB'`, `shared = '256MB'`, `body = '8MB'`; `[profiles.production.log] minimum_level = 'info'`, `requests = false`; `[profiles.production.timers] maximum = 100000`. `[profiles.production.daemon] pidFile` and `logFile` name the files of a server in the background, and `rotateLog` and `keepLogs` rotate its log (see `skate serve -d`, optional in every profile). **`[profiles.production] workingDirectory`** names the folder that relative paths the program opens while it runs start from (the file in `'sqlite:guestbook.sqlite'`): absolute, or relative to the default, which is the folder holding `skate.toml`, or the `.sk8r` when running one, and never the directory the server was started in. It's optional in every profile, a `~` is refused (nothing expands it), a folder that isn't there stops `skate serve` and `skate test` from starting, and `embedFile` doesn't use it (it reads when the program is compiled, from the folder holding `skate.toml`). **`[files] read = […]` and `write = […]` list every file the program may open while it runs**, and with no `[files]` it opens none: an entry is one file (`'guestbook.sqlite'`), or a folder ending in `/` (`'uploads/'`) that covers everything in it by whole names (`'uploads/'` never covers `uploads2/`); `write` includes reading, creating, changing and deleting, and a database's entry covers SQLite's own files beside it. Relative entries start at the profile's `workingDirectory`, which isn't granted by being it. A profile adds its own under `[profiles.<name>.files]`, never removes. Refused (E0703): an empty entry, `~`, `..`, `./` at the start, `\`, a `*` or `?` (a folder covers what a pattern would; a narrower `*` is possible later), `/proc`, `/sys` and `/dev`, the same entry twice, and **`'/'` and `'./'`**, the whole disk and the whole working directory, which would make the list say nothing. A path written in `skate.toml` as a setting (the server's socket, `workingDirectory`, the `[daemon]` files) needs no entry: the setting is the declaration. `skate check` reads a database file written in the code, and a path written in a `FileReader.open`, `FileWriter.open` or `File.remove` (§15, *Files*), against every profile's list (E0719): reading needs `read` or `write`, writing and removing need `write`. Its fix adds the line, but needs review, so `skate check --write` never grants a file. Under `skate test`, relative entries and paths start at the running test's own folder (§14). Every path a native opens goes through one gate in the runtime, and the standard library can't build with a way round it. **`[network] destinations`** lists everywhere the program may connect, HTTP and databases alike (`'https://api.stripe.com'`, `'postgres://db.internal'`), with a profile's own under `[profiles.<name>.network]`; it was `[http] destinations`, which is now an error whose fix moves the line, and `[http]` keeps `trustedOrigins`. **`[profiles.<name>.http] trustedProxies` and `forwardedHeader`** say which proxies may name the client, and in which header (*The client's address*). Durations and sizes are text with a unit. **`development` and `production` are built in**, with those defaults (development's log keeps `'debug'` and up, and an entry for every request), so a `skate.toml` holding only `[project] skate` works and a built-in profile writes only what it changes; nothing is shared between profiles, so a setting both should have is written in both. **A profile you declare (`[profiles.qa.server]`) must set every setting** (E0705), so each is a decision its author made; `[daemon]` is the exception, since running in the background is a choice a profile makes by writing it. A `[server]`, `[limits]` or `[log]` at the top is refused (E0704), since it would belong to no profile in particular. `skate serve --profile <name>` picks one, and **`production` is the default**, so a forgotten flag can't put the development error pages in front of the public: only the built-in `development` profile shows them, whatever a declared profile sets. `skate explain config` prints the annotated file, and `skate check` reports unknown or misspelt settings. A setting that is a length of time (`'30s'`, `'14d'`, `'PT1H'`) is read in the same two forms as a `Duration` (§5, *Spans*), and must be more than zero.
- **`[profiles.<name>.websockets]` limits the WebSocket connections the server holds**, which it keeps on its own threads between messages, with no worker waiting on them: `maximum = 1024` open at once (one more handshake is answered 503), `message = '64KB'` the largest message a client may send, its fragments joined (checked as each fragment arrives, so an oversize message is never held whole: over it, the connection is closed with 1009), `state = '16KB'` the largest state a handler may keep between messages (over it: 1011), `buffer = '256KB'` what may wait to be sent to one client that reads slowly (past it, the connection is closed with 1013 rather than messages dropped), and `ping = '30s'`, how long a connection may be silent before the server pings it; silent for as long again, it's closed. The server speaks the protocol itself: it answers pings, closes with 1002 for a frame the protocol forbids and 1007 for text that isn't UTF-8, offers no compression (`permessage-deflate`), and on shutdown sends every connection 1001 and waits for the clients' replies within `shutdown_timeout`. All five are read only as the server starts, like `server.address`, and a declared profile sets them as it sets the rest. **Each connection is an open file**, so the server checks as it starts that the process may open enough for `maximum`, the requests waiting and running, and the workers' own files: it raises its own limit as far as the system allows (logged), and refuses to start (E0735) if that's still too few, naming both numbers and the `ulimit -n` or systemd `LimitNOFILE=` line that fixes it. The startup log gives the most they could take, `websockets: up to 1024, at most 278MB (6MB when idle)`: `maximum` × (about 6KB + `state` + `buffer`). Accepting a connection and handling its messages is *WebSockets*, below.
- **The entrypoint exports `app`, an `Application`** from `@skate.http`, and that's what the server serves: `export constant app = Application.create(context = context, onRequest = respond, onStart = prepare);`. It's a plain record, built by `Application.create`; only the server's reading of it is native. **The context** is built once, as the program loads, held by the app and handed first to every function the server calls. **`onRequest(context, request, response)`** is called once per request and **returns the response to send**. **`onStart(context)`** returns a `Result<void, Error>` and runs once per version of the program, in each process: after the top-level values are computed and `[limits] shared` is checked, before the version's first request (under `skate serve -d`, before the command returns), as a run under the request limits, `[limits] time` and `memory`, whose locks and connections go back as it ends. It's for what a version needs done once: creating a table, `try db.connect()` to refuse to start without a database, warming a value. Left out, it does nothing. **A failure in it (an error or a panic) fails the load**, as a top-level `try` does: the server doesn't start, and a reload keeps the old version serving; either way the log gives the error, and where it failed, after "the application's `onStart` failed". `skate serve reload`'s check can't see it, as it can't see a top-level value that fails. **The server reads the entrypoint's exported constant named exactly `app`** and nothing else: another file may hold applications under any name. Settings stay in `skate.toml`: the app holds no address, worker count or limit. Requests share nothing, and web mode is fully synchronous.
- **The response is handed to `onRequest` and returned by it.** The seed response carries the project's defaults, among them **`X-Content-Type-Options: nosniff`**, so a browser takes the `content-type` it's given rather than guessing one from the body (a handler can remove it like any header; the server's own answers, a 413 or a 500, carry it too), and the helpers derive a new one from the one held: **`response.setHtml(page)`**, **`response.setJson(Type, value)`** (written as `Type`, *Records*), **`response.setText(content)`**, **`response.setBody(data, contentType)`** (binary content, `bytes`, with the type given: `setBody(thumbnail.toJpeg(), 'image/jpeg')`), **`response.setStatus(code)`** and **`response.redirect(url[, status])`** (303 See Other by default, the right answer to a form). Headers derive the same way: `setHeader`, `addHeader`, `removeHeader`. Each gives back the type it was called on, so they chain. There is no `send`: returning the response is what makes **exactly one response per request** a matter of the type rather than of the paths through the code. **`onRequest` returns a `Response`, never a `Result`**: the functions it calls can return a `Result`, and it answers the failure (`respond(context, request, response).catch((error) => ok(response.answer(error)))`).
- **`Request` and `Response` share a `Message`**, `{ headers: Headers, body: bytes }`, so reading a body is declared once and a function that needs no more than those two takes a `Message` and is given either. A `Request` adds `method` (a **`Method`**: `'GET' | 'HEAD' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'OPTIONS' | 'QUERY'`; the server answers any other method with 501 without calling `onRequest`, and `request.method == 'POTS'` is a compile error) **`url`** (a `Url`: `scheme`, `host`, `port`, `path` *decoded*, `rawPath` as it arrived, `query`, `rawQuery`, and a `@toString` that writes it back) and **`clientAddress`**, who sent it (an `IpAddress | null`; see *The client's address*, below). A `Response` adds `status`.
- **`Headers` and `Query` are read-only multi-maps**, read with `get` (the first value), `getAll` (every one), `has` and `keys`, because a header may repeat and `set-cookie` must. There is no `[ ]`: indexing would quietly give the first of several. Header names fold to lowercase and are matched without case; query names are case-sensitive, and a trailing `[]` is stripped from one, so `?filter[]=a&filter=b` reads under one name. Both are written from a record, as a `Map` is: `Headers({ 'content-type': 'application/json' })`.
- **A body is `bytes`**, so a generated image or PDF is as expressible as a page, and text is read from it with `string(message.body)`, which returns a `Result` because bytes needn't be UTF-8. **`request.decodeJson(Order)`** decodes a JSON body as `Json.decode` does, and **`request.decodeForm(Signing)`** a form, urlencoded or `multipart/form-data` (which a form with a file input sends), reading each value into its field's type the way `Json.decode` reads text into one; a name given more than once fills an array field. Either fails with **`UnsupportedMediaType`** (an `HttpError`, 415) unless the request says which it is, or when it was sent compressed (a `content-encoding` other than `identity`, named in the error's `contentEncoding`): a reader takes the body as it arrived and never decompresses it out of sight, since a few kilobytes can decompress to gigabytes, so an app that accepts compressed bodies calls `decompress` by name with its own limit (see *Compression*); a form's body that can't be read as its content type says is an **`InvalidForm`** (400), its `reason` saying which: a torn `%` escape, a multipart type with no boundary, a body cut short before its closing boundary, more than 1,000 parts; as text that isn't JSON is an **`InvalidJsonBody`** (400); and a body that is read but doesn't fit the type is an **`InvalidBody`** (422): a `DecodeError` and an `HttpError` at once, with every issue at JSON Pointers into the body, forms included (`/name`). A plain `DecodeError` or `InvalidJson` carries no status, because the same text in a database row, a file or another service's reply is the server's to explain, not the client's: `answer` sends a bare 500 for it. These readers are on `Request` only, since their failures are the client's mistakes.
- **A file sent in a form is a `FormFile`**, `{ clientName: string, clientType: string, contents: bytes }`, a field of the type `decodeForm` reads: `FormFile`, `FormFile | null = null` for an input that may be left empty (which reads as its default, `null`, never as a file of no bytes; a required one left empty is an issue saying to choose a file), or `FormFile[]` for `<input multiple>`, in the order sent. **It's held in memory, within the profile's `limits.body`**, which the server enforces before the app runs (413). Its size is a rule like any other (`.require('/picture', (form) => form.picture.contents.length <= 2_000_000, 'is over 2 MB')`). `clientName` and `clientType` are what the visitor's browser said, so they arrive as sent (a `../../etc/passwd` included; `%22`, `%0D` and `%0A`, a browser's escapes for `"` and line breaks, are turned back): **store an upload under a name the app makes, and learn what it is from its `contents`**. The same field sent urlencoded, by a `<form>` without `enctype="multipart/form-data"`, is an `InvalidBody` issue saying to add it; a file sent for a text field, and text for a file field, each say which was sent. `setForm` writes `multipart/form-data` when its record holds a `FormFile`, so a test builds an upload with `Request.create('POST', '/avatar').setForm(NewAvatar, NewAvatar({ caption: 'x', picture: FormFile({ … }) }))`. Streaming a big upload to disk, with a body limit per route, is **(later)**.

  <!-- fragment: `request` is the handler's, and the function returns a `Result` -->
  ```sk8
  type NewAvatar = { caption: string, picture: FormFile };

  constant form = try request.decodeForm(NewAvatar);
  // Never trust `clientName` or `clientType`: the bytes say what it is.
  constant image = try Image.parse(form.picture.contents);
  // A name the app makes, which `'create'` refuses to write over.
  constant name = `{bytes.generateRandom(16).toHex()}.png`;
  constant file = try FileWriter.open(`uploads/{name}`, 'create');
  defer file.close();
  try file.write(image.toPng());
  try file.flush();
  ```

- **Rules beyond the type are a `Validator`**, written against the type so they can live in a file of their own: `constant entryRules = Validator.create(NewEntry).require('/name', (entry) => entry.name.trim().length > 0, "can't be empty");`. Each `require(path, rule, reason)` gives back a new validator, so they chain and can be a top-level constant. **A decoder takes them,** `request.decodeJson(NewEntry, rules = entryRules)`, and checks them once the body fits its type: every broken rule is an issue of the same `InvalidBody`. Elsewhere, `try entryRules.check(value, DecodeError)` fails with the error type named (one whose only fields are `issues` and `truncated`). Rules run only on a value that fits, so a shape mismatch and a broken rule aren't reported together. Every decoder takes `rules` and `maxIssues`, except a database read's, whose row has only so many columns.
- **Refusals named after their status:** `BadRequest` (400), `Forbidden` (403), `NotFound` (404) and `Conflict` (409), each with one field, `reason`, which is its message: ``fail NotFound({ reason: `no entry {id}` })``. Extending one keeps its status and its message (`type MissingEntry extends NotFound = { id: integer }`); an error with a message of its own extends `HttpError`. Status codes have names as associated constants on **`Status`**: `response.setStatus(Status.notImplemented)`; they're plain `integer`s (every standard code, named after its RFC 9110 reason phrase).
- **`skate check` refuses what the server couldn't serve**, so a clean check isn't followed by a refusal when the server loads the program: an `app` that isn't an `Application`, or an `onRequest` that returns a `Result` (E0710); an exported `main(request, response)` and no `app`, the shape the server used to call (E0725, with the line that serves it); an `Application` in the entrypoint under another name or not exported (E0726). A function given to `Application.create` that takes another context than the app's is refused there, naming the hook and both types; a record written out as the context (`context = { db }`) is a record of its own type, so it's written `Context({ db })`. An entrypoint with no trace of an application isn't judged, since a library's or a script's has none: `skate serve` and `skate build` refuse it (E0727), with the line to add built from what the file has.
- **The context is a type the app declares.** Standard-library features take explicit arguments, never a particular context.
- **Service handles are configured, then connect lazily.** `Type.configure(settings)` builds a handle without any I/O (it fails only on bad settings; a database URL's scheme picks the driver), and the connection is made on first use. `handle.connect()` connects now, for a route that wants every resource checked before it starts: `try parallel([() => context.db.connect(), () => context.mailer.connect()]);`. Sessions read nothing until `sessions.read` or `sessions.lock` is called. **A handle equals only itself**, wherever it's held: a second `configure` makes another handle, even with the same settings, and handles of two kinds are never equal, as values of one union (`Database | Redis`) or as a `Map`'s keys.
- **Workers:** a pool of OS threads, a bounded queue (503 when full), and per-request limits on time and memory. A query waits only as long as the run has left: SQLite's wait for a locked database ends then, and a Postgres query is cancelled on the server, so a slow query doesn't outlive the request that sent it. The cancel is sent from a thread of its own, so the request's answer doesn't wait for it, and it has 5 seconds to reach the server; one that doesn't is a warning in the log, saying the query may still be running and how to have Postgres stop such queries itself (a `statement_timeout` on the app's role). The limits belong to a *run*, not to HTTP: the same ones bound a request, a test and computing the top-level constants at load. **The memory limit counts live Skate data** (the values the run has made and still holds), not the process's memory: a database's own memory and the server's buffers aren't in it, nor are the top-level constants a request reads, which each worker thread makes once, on the first request there to read one, and every later request shares uncopied (an embedded file's bytes once for every thread); a copy a request makes of one, to change it, counts. **`[limits] shared` caps what the top-level constants take across the workers** instead, checked once per load, as `skate serve` starts and on each reload: each worker's copy of every constant (a long-running server's workers each come to read them all) times the most workers the profile allows, plus the `bytes` they hold once, measured as the memory limit measures values. Over it the server doesn't start, or a reload keeps the version already serving (E0720, naming the largest constants and the fixes: a higher `shared`, fewer workers, or making the value inside the function that needs it); within it, the startup log says the figure (`shared memory: 3.1MB per worker × 8 workers + 1.2MB of bytes kept once = 26MB of 256MB`). `skate check` doesn't report it, since it doesn't compute the constants. **Calls nest at most 10,000 deep**, a fixed limit rather than a setting: a function that calls itself with no way out stops within a fraction of a second, with a trace that shows the call once and counts the repeats (`… the same call 9997 more times`), instead of holding its worker until the time limit. A loop that never ends is stopped by the time limit, which is checked every thousand or so calls and backward jumps. **A standard-library function that does its work natively runs to its end once called**, so one large image resize or `'smallest'` compression can finish after the time limit has passed; each is bounded by its own input limit (`maxPixels`, `maxBytes`, `limits.body`), so it can't run forever, and the run stops as soon as it returns.
- **Production by default; `--profile development` opts in** to development behaviour (`--dev`, its old spelling, is refused with that fix). SIGHUP and `skate serve reload` reload the program and `skate.toml` under any profile (see *Reloading*, above).
- **Development mode: the server watches the project and rebuilds on every change.** Under the built-in `development` profile, and only there (no setting, no flag; production never watches), `skate serve` watches `skate.toml`, the folders under the source root (a new file is part of the program as soon as something the entrypoint reaches imports it, so a new import needs no restart, and a save to a file nothing imports rebuilds nothing), every file `embedFile` names and every message catalog `addMessages` reads, and **every pattern they were found by**: an `embedFile` pattern (`assets/app.*.css`) and an `addMessages('i18n/site')` prefix (as `i18n/site.*.mf2`) are watched for what they match, not only the file the last build read, so a frontend build's new hashed file, or a catalog added for a new language, is picked up with no restart. A build that fails keeps the last one's patterns, so when a new hashed file arrives beside the old, the error page shows the several-matches error (E0767) until the old one is removed, which rebuilds. All of it is watched in the foreground and with `-d` alike, and says so as it starts (`watching 12 files for changes`). A `.sk8r` has no source to watch, and the server says that instead. Once the files have been quiet for 150 ms the server compares what they hold with what the last build read, and if anything differs reloads exactly as SIGHUP does (*Reloading*, above): compiled off the request path, running requests finish on the old version, WebSockets closed with 1012, a setting read only at start refused. A burst of saves is one rebuild, a save that changes nothing none, and an editor that saves by writing a temporary file and renaming it, or by deleting the file and writing it again, is seen all the same. The set is worked out again after each build, so a newly embedded file is watched and one no longer embedded isn't. A rebuild logs one line, what changed and how long it took:

    ```
    reloaded in 84ms after src/index.sk8 changed: version 2 (code 4e1f09a2c7b3) serves new requests
    ```

  **While the latest build fails, every request gets the error page**, whatever its path, until a later save fixes it: for a browser (an `Accept` naming `text/html`) a page showing the diagnostics as `skate check` prints them, for anything else JSON in `skate check --format json`'s shape with `error`, `problem` and `request` beside `diagnostics`, both with status 500. A failure the checker didn't find (a top-level value that stops) shows its trace instead. A `skate.toml` change to a setting read only at start gets a page titled *Restart the server* naming each setting (`server.workers: 2 → 3`, and as `restart` in the JSON); changing it back serves again. The log says it once (`rebuild failed after src/index.sk8 changed, so every request gets the error page until a save fixes it: the project has errors`, the errors on the lines after it). The page doesn't refresh itself: load it again after saving. A project with errors as the server starts still refuses to start.
- **Errors to responses:** the standard abstract **`HttpError`** extends `Error` and requires a `status`, so an error with a status of its own is declared `type NoEntry extends HttpError = { … };`. **`response.answer(failed, format = 'text')`** answers any failure: an `HttpError` with its status and its message, since the client caused it and the message is written for them; anything else with a bare 500, its message logged under the request's reference (at the line that called `answer`), since it may say more than a stranger should read. **`'json'` sends RFC 9457 problem details** (`application/problem+json`): `{"title":"Not Found","status":404,"detail":"no entry 7"}`, a `DecodeError`'s issues as `"errors":[{"pointer":"/name","detail":"can't be empty"}]`, and a 500 as `{"title":"Internal Server Error","status":500}`. The format is a parameter, not read from `Accept` (curl and fetch send `*/*`): an app that chooses writes the condition, `response.answer(error, (request.bodyFormat == 'json') ? 'json' : 'text')`. It takes no status: a domain error that should be a 404 is declared an `HttpError`. Showing the details and the error return trace in the body under the development profile is **(later)**; so is an `'html'` format.
- **When a request goes wrong** (a panic, a failure passed to `panic`, or a limit), the log gets the whole story under the request's reference, and the client a 500. In production the 500 says only `Internal Server Error (ref 7f3a9c04e1b2)`; under the development profile it shows the details: an HTML page for a browser (the message, the code around it, the stack and the error return trace) and JSON for anything else. An HTML template's blocked URL is a warning in the log.
- **Profile parameters and `skate test --profile`.** A profile's `parameters` table is the app's own (see *The environment*). `skate serve` gives the program the parameters of the profile it runs under; **`skate test` runs under `development`** unless `--profile <name>` names another, so tests never pick up production's parameters by omission.
- **The log.** The server writes its own lines in the format below, at the profile's `log.minimum_level`, with an entry for every request when `log.requests` is on, and the app's own entries beside them. `import @skate.log [log, Log];` gives one function, `log(level, message)`, with `Level` being `'debug' | 'info' | 'warning' | 'error'` and the message a `string`: `` log('debug', `read {entries.length} entries`) ``. Its type `Log` is an ordinary function type, so by convention it's passed down in the app's context like the database (`type Context = { db: Database, log: Log }`, then `context.log(…)`), though nothing stops a file importing it. Each profile's `log.minimum_level` drops the entries below it (`'debug'` and up in development, `'info'` and up in production), and entries go to standard error, the app's and the server's alike, one entry per line:

  ```
  2026-11-09T14:02:59.004Z info    -            listening on 127.0.0.1:8080 (4 workers, production)
  2026-11-09T14:03:00.123Z debug   7f3a9c04e1b2 read 3 entries (src/index.sk8:98)
  2026-11-09T14:03:00.124Z info    7f3a9c04e1b2 GET /entries 200 3ms
  2026-11-09T14:03:05.310Z error   0b44e1d97a2c POST /sign 500 41ms: `json.decode` failed: …
  2026-11-09T14:03:05.310Z error   0b44e1d97a2c   at src/index.sk8:40 in respond
  ```

  The columns are fixed, so the message always starts at column 47 (`cut -c47-`). The time is RFC 3339, always UTC (`Z`) to the millisecond. The level is padded to seven characters. The reference is the request's (`-` outside one), made when the request starts, so every entry of a request carries it and `grep 7f3a9c04e1b2` gives its whole story. An app's entry ends with where it was written. The server writes one entry as each request finishes, with its method, path, status and duration (no query string): at `info` if the profile's `log.requests` is on (by default in development, off in production, where a proxy usually keeps the access log), and always, at `error`, for a status of 500 or above. Every line of a trace carries the full prefix, so `grep` and `cut` never lose one. (journald files every line at `info`, so `journalctl -p` can't filter by Skate's levels; filter with `grep` or `skate logs` **(later)**.)

  **A message is escaped**, so one entry is always one line and a logged value can't forge an entry or hide one: a newline, carriage return and tab are written `\n`, `\r` and `\t`; other control characters (including the ESC that starts a terminal colour code) and the bidirectional overrides that can reorder how a line displays are written `\u{…}`; and a backslash is doubled, so a `\n` the app wrote can't be mistaken for an escaped newline. Everything else, including text in any script, is written as it is. The rules follow Apache httpd's.

  **What the server answers itself is always logged**, whatever `log.requests` says, because the app never sees those requests: a body over `limits.body` (413), one slower than `limits.time` to arrive (408) or one that can't be read (400) is a `warning`, and a full queue or a request that waited longer than `server.queue.wait` (503) is an `error`, each naming the setting behind it: `POST /upload 413 12ms: the body is over limits.body (8MB)`. A request the server couldn't read at all (a malformed request line or headers, answered 400, 414 or 431) and headers that didn't arrive within 10 seconds (the connection is closed) get a `warning` too. A client closing its connection isn't logged.

  **A WebSocket has one reference**, its handshake's, written on every entry any of its runs makes, so `grep` on it gives the connection's whole story, as a request's does. With `log.requests` on, the server writes two lines of its own for it: the handshake, as any request's, `GET /chat/lobby 101 2ms`, and its end, with the code it closed with, how long it was open and how many messages went each way (never their text, and no line per message: `debug` from the app is the tool for that): `GET /chat/lobby closed 1000 after 12m31s: 48 received, 310 sent`. A close the server chose for a reason the app can't see is always logged, whatever `log.requests` says, as it's made, naming the setting or the reason: `GET /chat/lobby closed 1009 after 4s: a message was over websockets.message (64KB)`, at `warning` (1002, 1003, 1007, 1009, 1013) or `error` (1011, and 1013 for a full queue); so is a handshake refused because `websockets.maximum` are open (503, `error`).
- **Routing.** A **`Routes`** table, `Routes.create(Context).add('GET', '/entries/:id', handleEntry)…`, holds a method, a pattern and a handler per route, and `pages.dispatch(context, request, response)` runs the handler of the route that takes the request. **Patterns are URL Pattern syntax**, for the path: `:id`, `:id(\\d+)` (a constraint, a regular expression with `\d` as `[0-9]`), `*`, `{/:slug}?`, `:tag+`, `:tag*`. **The parameters' type is the handler's**: `handleEntry`'s `request: Request<{ id: integer }>` makes `:id` an `integer`, read into `request.params`. A request no route has matched is plain **`Request`**, a `Request<{}>`. **The most specific route wins, whatever order they were added in**: a literal segment beats a parameter, a parameter beats a wildcard, and a route whose values don't fit its types (`/entries/abc`, or `042`, since a path's integers have one spelling) doesn't take the request, so a less specific one may. Two routes for one method that a path could match with neither more specific **conflict**, two parameters of different kinds at one position included: a table the checker can read (a chain of `add`, `addFile`, `addStep` and `addRoutes` from `Routes.create`, each group written in place or a top-level constant, here or imported, with literal patterns and prefixes) is checked when the program is (E0692), and one built another way refuses the route as the program loads. Patterns and their names against the handler's type are checked when the program is too (E0690, E0691); a repeated parameter fills an array, an optional one that matches nothing is left out, so its field needs a default (`slug: string | null = null`, or `page: integer = 1`). Matching splits the raw path into segments before decoding each, so `%2F` stays inside its segment. **`dispatch` fails with `NotFound`**, or with **`MethodNotAllowed`** (405) when a route has the path for other methods, whose `allow` header `answer` sets, and **refuses a cross-origin request that changes something** once a route has taken it (`Forbidden`, 403; see *Cross-origin requests*); a `GET` route answers `HEAD`, and the server sends `HEAD` no body. **`Route.create('/entries/:id', type { id: integer })`** makes a route on its own: `entryRoute.fill({ id: 7 })` builds `/entries/7`, each value percent-encoded, and `entryRoute.match(request)` gives a `Request<{ id: integer }> | null`, for an app that dispatches by hand. A helper that takes any matched request takes a `Message` (headers and body) or is generic, `Request<$Params>`. **`Handler<$Context>`** names a handler's type, an alias for `(context: $Context, request: Request, response: Response) => Result<Response, Error>`, so a function that takes the handler it hands on writes `next: Handler<UserContext>`, and any function of that shape is one.
- **Steps.** Code that runs around handlers (signing in, timing, catching a failure) is a **step**: a handler with a fourth parameter, `next`, the handler it hands on. `(context: Context, request: Request, response: Response, next: Handler<UserContext>): Result<Response, Error>`. It **stops the request** by returning or failing without calling `next`, **runs code after the handler** after the call, and **catches its failure** with `.catch` on what `next` returned. It's a plain function, tested by calling it with a `next` of its own; the standard library exports no type for it. **`routes.addStep(requireUser)` runs the step around the routes added after it, and only those**, steps in the order they're written: in `Routes.create(Context).add('GET', '/', handleHome).addStep(timed).addStep(requireUser).add('GET', '/account', handleAccount)`, `/` runs no step, and `/account` runs `timed`, then `requireUser`, then the handler. Each route keeps the steps above it, composed once, as the table is built, so a step costs a call per request and nothing more. **A step changes the context by building one the app declares**: `type UserContext extends Context = { user: User };`, then `next(UserContext({ ...context, user }), request, response)`; with `extends`, a handler written for a `Context` still takes one. A check that adds no field still makes a type of its own (`type AdminContext extends UserContext = {};`, `next(AdminContext({ ...context }), …)`), and since records are nominal only that step makes one. The table carries both contexts, **`Routes<$Given, $Inner>`**: what `dispatch` is given, and what a route added now receives. `Routes.create(Context)` is a `Routes<Context, Context>` (`Routes<Context>` for short, since `$Inner` defaults to `$Given`), `addStep` turns `$Inner` into the context the step's `next` takes, and `add` checks each handler against `$Inner`. So **a handler that takes a `UserContext` can only be added below the step that makes one**: anywhere else is E0728, which names the steps in scope that make it, in the order to add them; the same goes for a step given a context it doesn't take. Nothing requires steps to come before routes; a step that keeps its type (`timed`) written below some routes simply doesn't cover them. A step generic in its context, `(context: $Context, …, next: Handler<$Context>)`, hands on whatever it's given; one written for a `Context` hands on a `Context`, and E0728 says so below it. **The handler's `params` are its route's**, matched before any step ran, whatever request a step hands on. **A request no route takes runs no step**: it goes straight to `NotFound` or `MethodNotAllowed`, so a 404 costs no session read. Code for every request, matched or not (security headers on a 404, timing, rate limits, a CORS preflight), goes in `onRequest` around `dispatch`. **WebSocket and event-stream routes are `GET` routes**, so their steps run around the handshake and the handler passes the context they made to `upgrade` or `setEventStream`; steps don't run for a connection's events, and `guard` is still the handler's to call.
- **Groups.** **`routes.addRoutes(group, prefix = '/admin')`** adds every route of another table, each inside the group's own steps and then the steps above `addRoutes`, at its pattern under the prefix: `/users` is `/admin/users`, and the group's `/` is `/admin` itself. The routes are **flattened into the one table**, so the most specific still wins and two that conflict are refused (E0692) across groups as within one. `group` is made for exactly the context the steps above `addRoutes` hand on (E0728 otherwise). **The prefix is fixed segments**, starting with `/` and not ending with one; leave it out for a group that shares steps but no path. A parameter, a wildcard or a group in a prefix is E0765, since a route's parameters are checked where it's added: write `:org` in each route's own pattern instead. Groups nest, their prefixes joining. **A group's routes keep its `checkOrigin`**, so `Routes.create(Context, checkOrigin = false)` for webhooks stays unchecked inside a table that checks. The checker reads a table's routes with their steps, the way the conflict check does, for a listing of each route and its steps (`GET /account  requireUser → handleAccount`); the `skate routes` command that prints it is **(later)**.
- **A query decodes into a type**: `request.url.query.decode(type { page: integer })`, as a form's body does, with every parameter that doesn't fit reported at once in an **`InvalidQuery`** (400), whose issues name the parameters (`answer`'s JSON lists them as `{ "parameter": "page", … }`).

### Cookies, locks and sessions

- **Cookies** are in `@skate.http`. `request.cookies` is a `Map<string, string>`, values percent-decoded; the first of a repeated name is kept and a value with a broken escape is left out. `response.setCookie(name, value, maxAge = null, path = '/', domain = null, secure = true, httpOnly = true, sameSite = 'Lax')` adds a `Set-Cookie` header, value percent-encoded, replacing one set already under the same name, path and domain; `maxAge` is a `Duration`, and `null` makes a cookie that ends with the browser. `response.removeCookie(name, path, domain)` sends it expired. **The defaults are the secure ones and are switched off by name**, and a combination browsers drop without a word panics with the rule: a name of anything but letters, digits, `-`, `_` and `.`, a path not starting with `/` or a path or domain holding `;`, `SameSite=None` without `secure`, a `__Host-` cookie without `secure` and `path = '/'` or with a `domain`, a `__Secure-` one without `secure`. Both are written in Skate over `headers` and `addHeader`. `Url.encodeComponent(text)` and `Url.decodeComponent(text)` are the percent-encoding they use: every byte but the unreserved `A–Z a–z 0–9 - . _ ~` is `%XX`, and decoding gives `null` for a broken escape or bytes that aren't UTF-8.
- **`@skate.lock`** is a lock by key across the runs of one process: `try Lock.acquire(`orders/{id}`, Duration.fromSeconds(5))` waits until no other run holds `orders/{id}`, then holds it until `lock.release()` or the run's end. Waiters are served in the order they came; the wait ends at its limit or the run's deadline, whichever is first, and at most `queue` (4) runs wait for one key, so a busy key refuses at once rather than piling up workers. Either way the result is `LockBusy`, with how long it waited. A lock is a lease: a run held past its deadline (plus five seconds) loses it to the next waiter. Waiting for a key the run already holds panics, since it would wait for itself; with no wait (`Duration.fromSeconds(0)`, "only if it's free") it's `LockBusy`, as a key another run holds is. **It holds across one process only**: two servers behind a balancer each have their own. For a lock among them, take it on the Redis server they share, `cache.lock(key, wait)` (*Redis*, below), which gives the same `Lock`. `lock.held` says whether it still holds.
- **`@skate.session`** keeps a typed value per visitor on the server, under a random identifier in a cookie. It is plain Skate with no natives (a test checks), so a scheme of one's own is built from the same parts, and it is opted into in code:

```sk8
import @skate.session [SessionStore];

type Visitor = { name: string };

// Kept in `sessions.sqlite`, which `[files] write` must list.
constant sessions = try SessionStore.create(Visitor);

// A page that reads: never waits, `null` when there's no session.
constant greet = (request: Request, response: Response): Result<Response, Error> => {
    constant visitor = try sessions.read(request);
    return ok(response.setText(`Hello, {visitor?.name ?? 'stranger'}`));
};

// A handler that writes, in one call.
constant remember = (request: Request, response: Response, name: string): Result<Response, Error> =>
    sessions.update(request, response, (current) => Visitor({ name }));

// At sign-in, with `lock` and `save`, which `update` is made of.
constant signIn = (request: Request, response: Response, name: string): Result<Response, Error> => {
    constant session = try sessions.lock(request);
    return session.save(response, Visitor({ name }), renew = true);
};
```

- **`SessionStore.create($Data, backend = null, …)`** keeps sessions in `sessions.sqlite` in the working directory by default; `backend` may instead be a `Database` (another file: `try Database.configure('sqlite:visitors.sqlite')`, or Postgres), a `Redis`, or a `SessionBackend` of your own. **Making a store does no I/O**, as `Database.configure` does none: the file is opened, and its table created, by the first request that reads or saves a session, so loading the program (`skate serve`, `skate test`) touches no file, and a file that can't be opened fails that request with a `ConnectError` saying why. It returns a `Result` for the settings (a file `skate.toml` doesn't list), and is meant for the top level with `try`.
- **`sessions.update(request, response, change)`** waits for the session's lock, reads it, stores what `change` makes of its data (`null` when there's none yet), and lets the next request in: the usual way to write. `lock`, `save` and `release`, below, are for changes around slow work.
- `sessions.read(request, waitForWriter = false)` gives the visitor's data or `null`. By default it reads what's stored and never waits; `waitForWriter = true` waits for a write in flight to finish first (the page after "add to cart") and can fail with `SessionBusy` (429). **Only another request holding the session is `SessionBusy`**, which tells the client to try again; a backend that can't be reached fails with its own error (a `ConnectError`, say), a 500, since trying again won't help. `sessions.lock(request)` takes the session's lock (`lockWait`, 5 s) and gives a `Session` whose `data` is the value or `null`; `session.save(response, data, renew = false)` stores it, and `session.remove(response)` ends it and expires the cookie. The lock is let go at the run's end. **A `Session` is saved, removed or released once:** each gives the lock back, and saving or removing a session whose lock is gone stops the run, since another request may have changed the session since; `lock` it again, which waits and reads it fresh. **`session.release()`** gives the lock back without writing, before something slow, so other requests can change the session meanwhile (releasing twice does nothing more). A request can lock, save, work, then lock and save again: the second `lock` sees what other requests saved in between. A new session (no cookie yet) holds a lock of its own, so it can't be saved twice either. **`renew = true` at sign-in** moves the session to a new identifier and removes the old one, so an identifier planted before sign-in is worthless.
- The identifier is 32 random bytes, base64url. **The store keeps only its SHA-512**, so a copy of the store opens no session, and an identifier the store never issued reads as no session; saving then issues a new one rather than adopting it. A session ends `lifetime` (14 days) after it began, however active, and `idle` (1 day) after its last use, a read included; either may be `null`. Use is recorded at most every tenth of `idle`, so pages that only read rarely write. **A read records it under the session's lock, taken only if it's free**, and reads the session again first, so it never puts back what a request changing the session meanwhile replaced; when the lock is busy (another request, or this one, holds it) the use is skipped, and the next read records it.
- The cookie is `__Host-session; Path=/; Secure; HttpOnly; SameSite=Lax`, set only when a session is created or renewed, and those responses get `cache-control: no-store`. **`secure` follows the profile:** on in every profile but `development`, which runs on plain HTTP on localhost, where the cookie has no `Secure` and no `__Host-` prefix, which needs it. `secure = true` or `false` says so whatever the profile. `readProfileName()` in `@skate.process` names the profile the program runs under.
- **Data that no longer fits `$Data`** (the type changed since it was saved) reads as no session, with a warning naming the paths that didn't fit; the row is kept. Saved data over 64 KB fails with `SessionTooLarge`.
- **`DatabaseBackend({ db })`** keeps sessions in the table `skate_sessions`, created by the first query that finds it missing (two first requests at once both succeed); a database of its own is best, so sessions don't contend with the app's writes. Expired sessions are removed whenever one is created. In tests, `SessionStore.create(Visitor, Database.configure('sqlite::memory:') ?? panic(…))` is empty per test; there is no in-memory store, since one would lose every session on deploy and split them across workers. **Its lock is the process's own** (`Lock.acquire`): two `skate serve` processes on one Postgres can each change a session at once, and the later save wins. A lock in the database itself, so that it holds across machines, is **(later)**; until then, sessions shared by several processes belong in Redis.
- **`RedisBackend({ redis })`**, or a `Redis` passed as `backend`, keeps each session in one key, `skate:session:{key}`, set to expire when the session does (`SET … PXAT`), so Redis removes it by itself and `removeExpired` has nothing to do. Its lock is the server's, `cache.lock` on `skate:session-lock:{key}`, so requests in every process using the server wait for each other. **Keep sessions on a server configured to keep what it's given** (`maxmemory-policy noeviction`), not on one used as a cache, which drops keys when its memory is full, and with them the visitors' sessions. Two apps on one server share the key names: give each its own database number in the URL (`redis://cache.internal/2`).
- **A backend of your own** is a `SessionBackend`: `load`, `save`, `remove`, `removeExpired` and `lock`, which gives the `Lock` that keeps two requests from changing one session at once, among every process sharing the backend, and fails with `LockBusy` when another request still holds it after the wait. `Lock.acquire(`session/{key}`, wait)` will do for a backend only one process uses.
- A form another site posts can't ride the session cookie: `SameSite=Lax` keeps it off, and the cross-origin check refuses the request anyway (*Cross-origin requests*, below). **(later):** encryption at rest, a cookie store, and ending every session of a user are not provided: the last is the app's, with a `userId` column in a store of its own.
- **On a WebSocket**, a session is read as in a request, from the handshake's request: **`context.sessions.read(socket.request)`**, in any of the connection's runs, gives the session as it is now, so a name changed in another tab is the name the next message sees; nothing about the visitor is copied into the connection's state. After the session has ended there's nothing to read, so what a goodbye in `onClose` needs, it keeps in the state on purpose.
- **`sessions.updateExisting(request, change)`** changes a session that exists, where no cookie can be sent, such as an event given `socket.request`: it waits for the session's lock as `update` does, gives `change` the data (never `null`), stores what it returns, and returns `Result<void, Error>`. With no session, or one that has ended, it fails with **`SessionEnded`** and `change` isn't called: starting, renewing and removing a session need a `Set-Cookie`, which only a request's response carries, so signing in and out stay requests. In an event, a `SessionBusy` passed on with `try` closes the connection with 1011, so catch it there; a session holds who the visitor is, and what changes with every message belongs in the state or the database. It works in a request handler too.
- **`sessions.guard(handler)`** wraps a `WebSocketHandler` so each connection lasts only as long as the session its handshake carried, and keeps that session from going idle while it's open. It's used where the connection is accepted, and is plain Skate over `ConnectionGroups`, `Timers` and a `Channel`, so a scheme of one's own can do the same:

<!-- fragment: the handler's functions are the WebSockets section's, and the context holds the store -->
```sk8
constant chat = WebSocketHandler.create(onTextMessage = say, onClose = leave);

constant join = (context: Context, request: Request, response: Response): Result<Response, Error> => {
    // Strangers are refused here; a handshake with no session cookie isn't watched.
    try context.sessions.read(request) ?? fail Forbidden({ reason: 'sign in first' });
    return response.upgrade(request, context.sessions.guard(chat), context);
};
```

- **Ending the session closes its connections with 3000** (`CloseCode.unauthorized`), reason `session ended`, and `onClose` runs as for any close, with `Closed({ code: 3000, reason: 'session ended' })`; an event already running finishes first. `session.remove(response)` (sign-out) and `save(…, renew = true)` (sign-in) close the old session's connections in this process at once and announce the end on the store's `endedChannel`, which closes them in every process listening; the `lifetime` running out closes them at that moment; a session that goes from the backend some other way (an administrator's `DELETE`, a `$Data` that no longer fits) is found at the connection's next check, within the hour. A page treats 3000 as "don't come back". Events aren't checked one by one: a handler that mustn't act for a visitor who has just signed out reads the session.
- **An open guarded connection keeps its session from going idle**, whether anything is said on it or not: each connection is checked at the soonest of a tenth of `idle` from then, the end of `lifetime`, and an hour, and a check records a use as a read does (under the lock, only if it's free). **`lifetime` is never extended.** A check that can't reach the backend keeps the connection, tries again in 30 seconds, and logs one warning until a check reaches it again. A backend that can't be reached as a connection opens fails its `onOpen`, closing it 1011, and the client tries again. Closing the connection cancels its check.
- **A handshake with no session cookie isn't watched**: the connection is anonymous, and `read(socket.request)` is `null`. A cookie for a session that has already ended gets as far as `onOpen`, where the first check closes it with 3000 before the handler's own `onOpen` runs (which still runs, and whose sends then fail); an app that reads the session in the route, as most do to learn who is connecting, refuses it there.
- **`SessionStore.create(…, endedChannel = null)`** names the `Channel` an ended session is announced on, so the other processes' connections close at once. **A `Redis` backend announces on that server, on `skate:session-ended`, with nothing written.** Any other backend announces nowhere until given one: on Postgres, `endedChannel = try Channel.configure(db, 'session_ended')`; a SQLite file is served by one process, which needs none. The store listens in a process once it first watches a connection there, and a process that never holds one never listens. Without a channel, other processes' connections close at their next check, within the hour, and the store logs once, as it first watches a connection: `sessions: connections are closed when a session ends in this process only (give SessionStore.create an endedChannel to reach the others)`. An announcement that can't be sent doesn't fail the sign-out: this process's connections still close, and a warning says the others close at their next check. When announcements may have been lost (the channel's `onMissed`), every guarded connection in the process closes with 1013, reconnects, and reads its session afresh at the handshake. Under `skate test`, a sign-out on a store with a channel publishes to it, so the test calls `interceptChannels()` first, as for any channel.
- **`sessions.guardStream(handler)`** does the same for an event stream's `EventStreamHandler` (*Event streams*, below), at the one place it's answered: `response.setEventStream(request, context.sessions.guardStream(feed), context)`. Two names, because the two handlers are two types and Skate has no overloading. A stream has no close code, so ending the session ends it, `onClose` running; the page's `EventSource` reconnects, and its new request is refused, or unwatched, like any other. An open stream keeps its session from going idle as a connection does, never past its `lifetime`.
- **(later):** saving, locking or removing a session from an event (a save with no response), ending every session of one user, and a lint for a route that reads a session and upgrades with an unguarded handler.
- **A JWT** (HS256) is `computeHmac` over two `Json.fromData(…)` parts in base64url, checked with `isEqualInConstantTime`: a few dozen lines of Skate, in the conformance corpus as `jwt`.

### Timers and shared values

A run shares nothing with the next, and Skate code never waits: there's no `sleep`, and nothing in a run is called back later. **When something should happen later, the program asks the runtime, which waits on its own threads and then starts a short, ordinary run of its own**, calling a function with the context it was given, under the same limits as a request. Both primitives here are in `@skate.process`, and both are memory of this one process: nothing is durable, and each process has its own.

- **`Timers`** are keyed: `constant reminders = Timers.create();` at the top level makes a namespace, so two libraries can't collide on a key and a test's timers are its own. **`reminders.set(key, at, context, run)`** calls `run(context)` at `at` (at once if that has passed), once, as a run of its own on a worker, about on time (later when every worker is busy). `run` returns `Result<void, Error>`, and `context` is kept as it is when `set` is called: a record changed afterwards isn't what `run` gets, and one holding a `Lock` the setting run holds panics, naming where it is (`context.guards[0]`), since the lock is given back as that run ends. **Setting a key again replaces its timer**, and **`reminders.cancel(key)`** forgets one (a key that isn't set is nothing to cancel). A key is the timer's name because a later run can't hold a handle to it: to move a timer, set it again; to stop one, cancel it. Timers of different keys run side by side, and **one key never runs twice at once**: a `set` made while its function runs takes effect when it ends. A function that fails is logged at `error` with its key (``the timer `reminder:17` failed: …``) under a reference of its own, and nothing is set again: a timer that must keep going sets itself again first, as the sweep below does. `[profiles.<name>.timers] maximum` (100,000) is how many may wait at once across every `Timers` value; one more panics in the run that sets it, naming the setting. A timer costs its key and its context, a few hundred bytes.
- **A `Shared` value is one value the process keeps between runs**: settings, flags or a lookup table that any run can replace. `constant flags = Shared.create(Flags({ beta: false }));` at the top level; **`flags.get()`** gives the value now and **`flags.set(value)`** replaces it, whole, for every run that reads it next, on every worker. It holds `Data` (a function or a `Database` is refused, E0416). A run that changes the copy it got changes its own: values are copied when they're changed while shared, so only `set` reaches anyone else. Two runs that `set` at once leave one value or the other, never a mix; a change that reads the value first (adding to a list) takes a `Lock` around the read and the `set`. `set` freezes the value, and each worker makes its own copy again the first time it reads after a change, so `get` costs nothing until then, and a value that changes many times a second is the wrong use: a keyed cache is a design of its own, **(later)**. Each worker's copy counts under **`[limits] shared`** beside the top-level constants: the server's check before it serves counts the initial values, and a `set` that would take more panics, naming the setting.
- **A timer and a `Shared` value belong to the version of the program that made them.** After a reload both versions' timers run until the old one is released (its last request has ended), so a timer whose function has an effect outside the process may run twice, once per version, for those seconds; then the old version's timers are dropped. The new version starts its `Shared` values from `initial`. **What a version always wants, its `onStart` sets**: what `onStart` registers takes effect when it returns `ok`, and a failed `onStart` leaves nothing behind. At shutdown nothing more runs. When a version is released, and at shutdown, the log names what it dropped, after the release line:

  ```
  version 1 has finished its last request: its top-level values and connections are released
  version 1: 2 timers that hadn't fired were dropped (reminder:17, reminder:18)
  ```

  Keys are listed soonest first, ten at most and then how many more; a version that dropped nothing logs no second line. A version's channel subscriptions are counted and named in the same line, after the keys and a semicolon (*Channels*).
- **A timer set from a request is memory, and a row is the truth.** A restart forgets every timer, and a reload drops the old version's, so a timer a request set for one reminder would be lost with them. Two rules make it come back: **write the row first, then touch the timer**, so a process that dies between the two still has the row; and **keep one timer that sweeps the table, set in `onStart`, rather than one timer per row**. After a restart, `onStart` sweeps and finds every row still to do; after a reload the new version's does, and a request still running on the old version that adds a row afterwards is caught by the new version's next sweep. A request that adds a row due now sets the sweep's key to now, so it's prompt. A program built this way logs, at a release, only the sweep's own key, which its new version has set again; one that set a timer per reminder sees each one named. The worked example, `examples/reminders` (its `index.test.sk8` moves a test's clock with `advanceTime` to test the sweep):

<!-- example: examples/reminders/src/index.sk8 -->
```sk8
// Reminders: `POST /reminders` with a JSON `message` and when it's `due`
// (`2026-11-20T09:00:00Z`) adds one, and each is sent once it's due. A
// row is the truth and the timer is memory: the request writes the row
// first, and one timer sweeps the table, set by `onStart`, so a restart
// or a reload finds every reminder still to send.

import @skate.http [Application, Request, Response, Routes, Status];
import @skate.log [log, Log];
import @skate.process [Timers];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

constant db = try Database.configure('sqlite:reminders.sqlite');

export type Context = { db: Database, log: Log };

type Reminder = { id: integer, message: string };
type NewReminder = { message: string, due: Timestamp };

constant timers = Timers.create();

// Sends what's due, then looks again in a minute. It sets its next look
// first, so a failure below doesn't end the sweeping.
constant sweep = (context: Context): Result<void, Error> => {
    timers.set('sweep', Timestamp.now() + Duration.fromMinutes(1), context, sweep);
    constant due = try context.db.fetchAll(
        Reminder,
        sql`SELECT id, message FROM reminders WHERE sent IS NULL AND due <= {Timestamp.now()}`,
    );
    for (constant reminder in due) {
        context.log('info', `reminder: {reminder.message}`);
        try context.db.execute(
            sql`UPDATE reminders SET sent = {Timestamp.now()} WHERE id = {reminder.id}`,
        );
    }
    return ok();
};

// Before the first request: the table, then the first sweep, which
// sends what fell due while no version was running.
constant prepare = (context: Context): Result<void, Error> => {
    try context.db.execute(
        sql`CREATE TABLE IF NOT EXISTS reminders (
            id INTEGER PRIMARY KEY,
            message TEXT NOT NULL,
            due TEXT NOT NULL,
            sent TEXT
        )`,
    );
    return sweep(context);
};

// `POST /reminders`: the row first, then the sweep's key set to now, so
// one due already goes at once rather than at the next look.
constant handleAdd = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    constant reminder = try request.decodeJson(NewReminder);
    try context.db.execute(
        sql`INSERT INTO reminders (message, due) VALUES ({reminder.message}, {reminder.due})`,
    );
    timers.set('sweep', Timestamp.now(), context, sweep);
    return ok(response.setStatus(Status.created).setText('added\n'));
};

constant pages = Routes.create(Context).add('POST', '/reminders', handleAdd);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({ db, log }),
    onRequest = respond,
    onStart = prepare,
);
```

- **Testing them:** `advanceTime(by)` from `@skate.test` moves the test's clock forward, running every timer that comes due on the way, in order, each as a run of its own at its own time, so a timer that sets itself again every 10 seconds runs three times in `advanceTime(Duration.fromSeconds(30))`. `Timestamp.now()` follows the test's clock once it has moved; a test that never calls `advanceTime` sees the real time, and nothing it sets runs. Each test starts with no timers. A test fills its own `Shared` values and sets its timers by calling `app.onStart(context)` with a context of its own, as the server does before the first request.

### WebSockets

**A WebSocket is accepted by an ordinary `GET` handler, and then held by the server on its own threads, with no worker waiting on it.** Each thing that happens to the connection (it opened, a message arrived, it closed) is a short, ordinary run of its own, under the request limits, calling one of its handler's functions with the context and the state the connection keeps. The state a function returns is the one the next is given. Everything here is in `@skate.http`.

```sk8
import @skate.http [Application, Closed, Routes, WebSocket, WebSocketHandler];
import @skate.log [log];

type Context = { greeting: string };

// What this connection remembers between its messages.
type Count = { seen: integer };

constant answer = (
    context: Context,
    socket: WebSocket,
    state: Count,
    text: string,
): Result<Count, Error> => {
    constant seen = state.seen + 1;
    try socket.sendText(`{context.greeting}, message {seen}: {text}`);
    return ok(Count({ seen }));
};

constant goodbye = (
    context: Context,
    socket: WebSocket,
    state: Count,
    closed: Closed,
): Result<void, Error> => {
    log('info', `closed {closed.code} after {state.seen} messages`);
    return ok();
};

constant counter = WebSocketHandler.create(onTextMessage = answer, onClose = goodbye);

constant handleSocket = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => response.upgrade(request, counter, context, Count({ seen: 0 }));

constant pages = Routes.create(Context).add('GET', '/socket', handleSocket);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(context = Context({ greeting: 'hello' }), onRequest = respond);
```

- **`response.upgrade(request, handler, context, state = {}, protocols = [])`** returns the 101 that hands the connection to `handler` once it's sent; the handler returns it like any response, so authentication, the route's values and the first state come from the request, and refusing is the handler failing (`fail Forbidden(…)`). It fails with **`UpgradeRequired`** (426, which `answer` sends with the `upgrade` and `sec-websocket-version` headers a handshake needs) when the request isn't a WebSocket handshake, and with `Forbidden` (403) when another site's page sent it: **the `Origin` is always checked**, since a handshake is a `GET` carrying the visitor's cookies and `checkOrigin` passes every `GET`. An `Origin` in `[http] trustedOrigins` passes; otherwise its host must be the request's `host` (without case); a request with no `Origin` isn't from a browser, and passes. A refusal is logged as a warning: `refused a cross-origin WebSocket: GET /socket (origin: https://elsewhere.example)`. `protocols` lists the subprotocols the server speaks, best first: the first the client offered is chosen and named in the 101, and `socket.protocol` gives it (`null` when none was); a client that offered only others is refused with `UpgradeRequired`. There's no `Routes.addWebSocket`: the route is an ordinary `GET`.
- **The handler is a plain record of functions**, built by **`WebSocketHandler.create(onOpen, onTextMessage, onBinaryMessage, onClose)`**, each optional and `null` by default, so a connection the server only pushes to needs only `onOpen`, and a library can wrap one handler's functions in its own. Each takes the context, the `WebSocket` and the state: `onOpen` runs once the client has its 101, before the first message; `onTextMessage` runs for each text message, given its text, already checked to be UTF-8 (text that isn't closes the connection with 1007), so there's no `Result` to unwrap, and decoding stays explicit (`Json.decode`); **`onBinaryMessage`** runs for each binary message, given its `bytes` as they came (joined into one when the client sent it in pieces, and never checked as text); `onClose` runs once for every connection whose `onOpen` ran, however it ended, with the last state a function returned and a **`Closed { code, reason }`**, and returns `Result<void, Error>`. It doesn't run if the process is killed, so what it tidies (a row saying who's online) must also expire on its own. **A connection isn't all text or all binary**: a protocol can mix them (a text control channel beside binary media), each message going to its own kind's function in the order they arrived, with the state passed from one to the next. **A message of a kind the handler has no function for closes the connection with 1003** (unsupported data): a text message with no `onTextMessage`, a binary message with no `onBinaryMessage`; the warning names the function to add, and messages of the other kind had worked until then. A function of the wrong shape is a type error at `create` (one taking a `string` given as `onBinaryMessage` is pointed to `onTextMessage`, and the other way round), and a state that isn't the handler's at `upgrade`.
- **One connection's runs happen one at a time, in order**: `onOpen`, each message as it arrived, then `onClose`. Different connections' run side by side, on any worker.
- **The state is the connection's own memory**: which room it's in, a counter, how far a protocol has got. It's any `Data` (a function or a `Database` is refused, E0416; handles belong in the context), `{}` when `upgrade` is given none, frozen between runs, and gone when the connection ends. It's never the visitor, which is the session, read live in any run with `context.sessions.read(socket.request)`. **A state over `websockets.state`** (16KB by default, counted as a `Shared` value's copy is) fails the run that returned it.
- **`context`, `state` and the request are kept with the connection, frozen**, as a timer's context is: a context holding something only the accepting run can use, such as a `Lock` it holds, panics in `upgrade`, naming where it is (`context.guard`).
- **`socket.sendText(text)`**, **`socket.sendJson(Type, value)`** (written as `setJson` writes a body, sent as text) and **`socket.sendBytes(data)`** (a binary message, byte for byte) queue a message and return at once: sending never waits for the client, and messages of both kinds arrive in the order they were sent. Each returns `Result<void, WebSocketClosed>`, failing only once the connection is closed or closing (in `onClose` too). A client that falls more than `websockets.buffer` behind is closed with 1013 rather than sent less. **One verb per kind**, as `setText` and `setBody` are, since a function can't take `string | bytes`: there's no bare `send`, and `bytes` given to `sendText` (or text to `sendBytes`) is a type error that suggests the other. There's no `bufferedAmount`, and no `binaryType`: Skate has one `bytes`. **`websockets.message` applies to binary messages as to text** (over it: 1009, checked as the pieces arrive), and a message of either kind counts against its run's `[limits] memory`, as a value the run made would. A group sends text only (`groups.sendText`, `groups.sendJson`): a binary message goes to one socket.
- **`socket.close(code = CloseCode.normal, reason = '')`** returns `void`, so it can be deferred: the messages already sent go first, then the close, and the client has 5 seconds to answer it; a second call does nothing. **`CloseCode`** is an `integer` with names, as `Status` is: `normal` (1000), `goingAway` (1001), `unsupportedData` (1003), `policyViolation` (1008), `messageTooBig` (1009), `internalError` (1011), `serviceRestart` (1012), `tryAgainLater` (1013), `unauthorized` (3000), and `noStatus` (1005) and `abnormal` (1006), which `onClose` reads and nothing sends. A program's own codes go from 4000 to 4999. **A code that can't be sent (1004, 1005, 1006, 1015, 1016 to 2999, or outside 1000 to 4999) is an error when it's written in the code (E0433)**, and so is a reason over 123 bytes of UTF-8 (E0434), the most a close frame holds; built while the program runs, either panics.
- **`socket.request`** is the handshake's request, as the `GET` handler saw it (method, URL, headers, cookies), and **`socket.id`** is text unique among the process's open connections and the same in each of one connection's runs: what a timer or a presence record is keyed by. It means nothing to a client.
- **A connection that lasts as long as its session** is the handler wrapped by `sessions.guard(handler)`, where the connection is accepted: ending the session closes it with 3000 (`CloseCode.unauthorized`), and while it's open the session doesn't go idle (*Cookies, locks and sessions*, above). An event changes the session with `sessions.updateExisting(socket.request, change)`.
- **A function that fails** (returns an error, panics, runs out of time or memory) or returns a state over `websockets.state` is logged at `error` with its trace, under the handshake's reference, and the connection is closed with 1011 (internal error); `onClose` still runs, with the last state that was returned. The server logs each close it chose itself, with the reason: `GET /socket closed 1011 after 4s: an event's run failed`.
- **A reload closes the old version's connections with 1012, a shutdown every connection with 1001**, each after its run in flight, and `onClose` runs either way, on the version that accepted the connection (see *Reloading* in *Web runtime model*): a client reconnects on either, to the version serving then. Nothing moves a connection to the new version. A connection's log lines all carry its handshake's reference (see *The log*).
- **Testing one:** `connectWebSocket(app, request)` from `@skate.test` sends `request` to the app as a handshake, adding the handshake's headers (give it `origin` and `host` to test the check), and returns a **`WebSocketClient`**: `client.response` is what the app answered (the 101, or the refusal), and if it upgraded, the connection is open and `onOpen` has run. **`client.sendText(text)`** runs `onTextMessage` there and then, as a run of its own, so **`client.received`**, every text message the server sent so far, has its answer on the next line; **`client.sendBytes(data)`** runs `onBinaryMessage` the same way, and **`client.receivedBytes`** is every binary message, as `bytes` (two lists, since one of text and bytes together can't be typed); **`client.close(code, reason)`** closes from the client's side, running `onClose`; **`client.closed`** is how it ended, by either side, or `null`. There's no network, no server and no waiting. The profile's `[websockets]` limits apply with the server's codes (1009 for a message over `message`, 1011 for a state over `state`, 1013 past `buffer`), and a failure is logged as the server logs it, for `readLog()` to read. A handler's functions are also just functions, which a test can call with a context of its own.

### Groups of connections

**`ConnectionGroups` sends one message to many connections, with no run per connection.** A group is a name and the open connections in it: a group per user (`user:{id}`) is how one user's tabs are reached, a group per page how everyone watching it is. Sending to a group appends the message to each member's queue on the sending run's thread, and the server's own threads write it, so sending to ten thousand connections is ten thousand appends, not ten thousand runs. Everything here is in `@skate.http`.

```sk8
import @skate.http [Application, ConnectionGroups, Routes, WebSocket, WebSocketHandler];

type Context = { groups: ConnectionGroups };

// Which order a page is watching.
type Watching = { order: integer };

// Puts the page's connection in its order's group as it opens.
constant follow = (context: Context, socket: WebSocket, state: Watching): Result<Watching, Error> => {
    context.groups.add(socket, `order:{state.order}`);
    return ok(state);
};

constant watcher = WebSocketHandler.create(onOpen = follow);

constant watch = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> =>
    response.upgrade(request, watcher, context, Watching({ order: request.params.id }));

// An ordinary request, with no connection of its own: every page
// watching the order hears that it shipped.
constant ship = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> => {
    context.groups.sendJson(`order:{request.params.id}`, type { status: string }, { status: 'shipped' });
    return ok(response.setText('shipped'));
};

constant pages = Routes.create(Context)
    .add('GET', '/orders/:id/watch', watch)
    .add('POST', '/orders/:id/ship', ship);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({ groups: ConnectionGroups.create() }),
    onRequest = respond,
);
```

- **`ConnectionGroups.create()`** makes a set of groups, kept in this process's memory: no I/O, so nothing here can fail or returns a `Result`, and nothing is shared with another process (the browsers connected to other processes are reached through a channel, by a `Broadcast`: *Broadcasting*). **Make it at the top level and pass it in the context**, so a request's handler, a timer and a connection's own functions all reach the same groups; one made inside a run goes when the run ends, and using it after panics. Two `ConnectionGroups` share no names, so two libraries can't collide on one and a test's are its own. **Each version of the program has its own**, as it has its own top-level values: after a reload, the new version's code sends to the new version's groups, and the connections the old version accepted stay in the old one's.
- **`groups.add(connection, name)`** puts a `WebSocket` or an `EventStream` in the group `name` until it closes or **`groups.remove(connection, name)`** takes it out; adding it again does nothing, so it gets each message once. A connection can be in any number of groups. **A name is any text up to 255 bytes** of UTF-8 (spaces and newlines included; a longer one panics), built while the program runs. **Only the server's code adds a connection to a group**: a client can't name a group and listen; it asks, and a handler decides.
- **`groups.sendText(name, text)`** and **`groups.sendJson(name, Type, value)`** (written once, as `setJson` writes a body) send to every connection in the group as `socket.sendText` would, and return at once. **Every member sees one order**, and a sender that's a member gets its own message. **A member more than `websockets.buffer` behind is closed with 1013** (try again later), and the others still get the message. Sending to a group with no one in it does nothing. A handler that adds its connection, then reads the current state and sends it, may send an update the state already holds, but can't miss one.
- **`groups.close(name, code = CloseCode.policyViolation, reason = '')`** closes every connection in the group as `socket.close` would, after what was already sent to it, and each one's `onClose` runs; **`groups.closeAll(code, reason = '')`** closes every connection in any of the groups. Their codes and reasons are checked as `socket.close`'s are (E0433, E0434; a panic when built while the program runs).
- **A connection leaves every group it's in when it closes**, however it closed, so a group holds only open connections and a send after a member closed reaches the others. **`groups.count(name)`** is how many of this process's open connections are in the group, each once however often it was added: a library listens for something only while someone's there, or sees that a group has emptied. A count across processes is the program's to keep, in a store.
- **Testing:** a `WebSocketClient` reads what was sent to it, by its own connection's functions or by a group, when the test next uses it (`received`, `closed`, `sendText`, `close`), and a close a group sent closes it then, running `onClose`. So a client the test doesn't use isn't reading, and falls behind as a slow one would. The test's own code can send to a group, and call `app.onRequest(…)` to send from a request.
- **An event stream is a member like a WebSocket** (see *Event streams*): `add` and `remove` take either, one group may hold both, a send reaches both with no run, and `close` and `closeAll` end a stream (a stream has no code, so the code and reason are a WebSocket's only).

### Event streams

**An event stream (server-sent events) is a WebSocket with nothing coming in**: a `text/event-stream` response the server keeps open on its own threads, with no worker waiting on it, sending what the program sends to it. A browser reads one with `new EventSource(url)` and nothing else, reconnecting by itself when the stream ends, so it's the simplest way to push to a page: a progress bar, a feed, a count. Its handler hears that it opened and that it closed, each a short run of its own, and a group feeds it as it feeds a WebSocket. Everything here is in `@skate.http`.

```sk8
import @skate.http [Application, ConnectionGroups, EventStream, EventStreamHandler, Routes];

type Context = { groups: ConnectionGroups };

type Progress = { done: integer, total: integer };

// Where the import has got to, then whatever the group sends after it.
constant watch = (context: Context, stream: EventStream, importId: integer): Result<integer, Error> => {
    context.groups.add(stream, `import:{importId}`);
    try stream.sendJson(Progress, Progress({ done: 0, total: 100 }));
    return ok(importId);
};

constant progressFeed = EventStreamHandler.create(onOpen = watch);

// `GET /imports/:id/progress`: an ordinary request that returns.
constant handleProgress = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> =>
    ok(response.setEventStream(request, progressFeed, context, request.params.id));

// Wherever the import gets on, with no run per page watching it.
constant reportProgress = (context: Context, importId: integer, done: integer): void =>
    context.groups.sendJson(`import:{importId}`, Progress, Progress({ done, total: 100 }));

constant pages = Routes.create(Context).add('GET', '/imports/:id/progress', handleProgress);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({ groups: ConnectionGroups.create() }),
    onRequest = respond,
);
```

```js
new EventSource('/imports/7/progress').onmessage = (event) => {
    const { done, total } = JSON.parse(event.data);
    document.querySelector('progress').value = done / total;
};
```

- **`response.setEventStream(request, handler, context, state = {})`** returns a 200 with `content-type: text/event-stream`, `cache-control: no-store` and `x-accel-buffering: no` (so nginx sends each message as it comes), and the server keeps the connection open once the head is sent. The route's handler is an ordinary request that returns, so no worker is held and `[limits] time` needs no exception. Refusing is the handler failing, as anywhere. A response whose body is set again afterwards (`setText`) is an ordinary response. One stream more than `eventStreams.maximum` is answered 503.
- **The handler is a plain record of two functions**, built by **`EventStreamHandler.create(onOpen, onClose)`**, both optional and `null` by default. Each takes the context, the **`EventStream`** and the state: `onOpen` runs once the head is sent and returns the state to keep, and what it sends arrives before anything sent after it, so it's where a page gets the current state before the live messages; `onClose` runs once for every stream whose `onOpen` ran, however it ended, with the state `onOpen` returned, and returns `Result<void, Error>`. A `WebSocketHandler` is another type, refused at `setEventStream`.
- **The state** is any `Data`, `{}` when `setEventStream` is given none, kept frozen with the context and the request, and held to **`websockets.state`**, the same cap as a WebSocket's (a function or a `Database` in it is refused, E0416; a context holding a held `Lock` panics, naming where it is).
- **`stream.sendText(text)`** and **`stream.sendJson(Type, value)`** queue one message and return at once, `Result<void, EventStreamClosed>`, failing only once the stream is closed or closing. The server writes each as one event: a `data:` line for each line of the text and a blank line, so the browser's `onmessage` gets the text whole, line breaks and all (each written as `\n`, an empty last line kept). **`stream.close()`** ends the stream once what was sent has gone, and `onClose` runs; a second call does nothing. **`stream.request`** is the request that opened it, and **`stream.id`** text unique among the process's open connections, WebSockets included.
- **The server does the rest of the format**: first a `retry:` of one to five seconds, different for each stream, so that browsers reconnecting after a reload don't all come back in the same instant; and when nothing has been written for `eventStreams.ping` (30 seconds), a comment line, which the browser ignores, so a proxy doesn't close the stream as idle, and a client that went quietly is found. **No `id:` and no replay**: nothing is stored, so a browser's `Last-Event-ID` would have nothing to resume from; an app that sends a catch-up does it in `onOpen`, reading what it needs from `stream.request`. An `id` on `sendText` is **(later)**.
- **A browser reconnects to a stream that ended**, after the `retry:`: a page that's finished with one closes its `EventSource`.
- **A client that falls more than `eventStreams.buffer` behind** (256KB) has its stream ended rather than sent less, and so does one that reads nothing for `eventStreams.ping`: its connection is dropped, and its `EventSource` reconnects and reads the current state. A function that fails, or a state over `websockets.state`, is logged at `error` with its trace and the stream is ended; `onClose` still runs. The server logs each end it chose itself: `GET /imports/7/progress closed after 4s: the client fell more than eventStreams.buffer (256KB) behind`. With `log.requests`, a stream has a line as it opens (`GET /imports/7/progress 200 2ms`) and one as it ends (`GET /imports/7/progress closed after 12m31s: 310 sent`).
- **A reload ends the old version's streams, and a shutdown every stream**, as it closes WebSockets: spread evenly over 10 seconds after a reload, each after its run in flight, `onClose` running on the version that accepted it, and the browser reconnecting to the version serving then.
- **Settings:** `[profiles.<name>.eventStreams]` has `maximum = 1024`, `buffer = '256KB'` and `ping = '30s'`, each read once as the server starts (a reload that changes one is refused). **The open-file check at start counts both tables**: `websockets.maximum` and `eventStreams.maximum` together, with the requests and the workers, against the process's limit (E0735, naming each number and the `ulimit -n` or `LimitNOFILE=` line). The startup log gives the worst case and the idle figure: `event streams: up to 1024, at most 278MB (6MB when idle)`.
- **Origin** needs nothing: a page on another site can't read the stream without CORS headers the app would have to add.
- **Testing one:** `connectEventStream(app, request)` from `@skate.test` sends `request` to the app and returns an **`EventStreamClient`**: `client.response` is what the app answered, and if it answered with a stream, `onOpen` has run. **`client.received`** is the data of every message so far, written in the stream's format and read back as a browser reads it; **`client.close()`** goes, as a closed tab does, running `onClose`; **`client.closed`** says whether the stream has ended, from either side. As for a `WebSocketClient`, what a group sends is read when the test next uses the client, and `[eventStreams] buffer` applies.

### Cross-origin requests

**A `GET` must never change anything.** A browser sends a site's cookies, the `SameSite=Lax` session cookie included, with a link from any other site, so a `GET` that deletes, buys or signs out can be triggered by a page elsewhere (cross-site request forgery). What changes something is a `POST`, `PUT`, `PATCH` or `DELETE`, and those are checked.

- **`Routes`'s `dispatch` checks every request a route takes, before its handler runs**, and fails with **`Forbidden`** (403) for one another site's page sent. The route is found first, so a path no route has is `NotFound` and one with no route for its method `MethodNotAllowed`, as for any request. There is no token to put in forms: the check reads the headers browsers send, as Go's `CrossOriginProtection` and Rails do. In order: a `GET`, `HEAD` or `OPTIONS` passes; an `Origin` listed in `[http] trustedOrigins` passes; a request with **`Sec-Fetch-Site`** passes only if it says `same-origin` or `none` (the address bar or a bookmark); one with neither header passes, since it didn't come from a browser (a webhook, `curl`); otherwise **`Origin`'s host and port must be the request's `host`**. A refusal is logged as a `warning` with the method, path and the header that failed: `refused a cross-origin request: POST /entries (sec-fetch-site: cross-site)`.
- **`[http] trustedOrigins = ['https://admin.example.com']`** in `skate.toml` lists other sites whose pages may send such requests, each a scheme, host and port as a browser writes it in `Origin` (no wildcards, no path); a profile's `[profiles.development.http] trustedOrigins = ['http://localhost:5173']` adds to the list, as its `destinations` do. "Origin" is the web's word here: who may call you, where a destination is where you may call.
- **`Routes.create(Context, checkOrigin = false)`** turns the check off for a whole table, for an API called with a token rather than cookies. There is no switch per route: a caller that isn't a browser already passes.
- **`request.checkOrigin()`** is the check itself, a `Result<void, Forbidden>`, for an app that dispatches by hand: `try request.checkOrigin();`. It's written in Skate over the request's headers.

### The client's address

```toml
# skate.toml: nginx on this machine, and load balancers on the private network
[profiles.production.http]
trustedProxies = ['127.0.0.1', '10.0.0.0/8']
forwardedHeader = 'x-forwarded-for'
```

**`request.clientAddress`** is who sent the request, an `IpAddress` (see *IP addresses*), for a rate limit, a lockout or a "signed in from" line. Behind a reverse proxy the peer that connected is the proxy, and the client is in a header the proxy adds; but a client can write that header too, and reading it unchecked (the leftmost `X-Forwarded-For`) lets anyone choose their own address. So **no header is read unless `skate.toml` names the proxies**:

- **By default the client is the peer**, and `X-Forwarded-For`, `Forwarded` and `X-Forwarded-Proto` are ignored, whoever sends them. The first one the server ignores is logged once per start, at `warning`, naming the peer and the lines that would trust it: ``ignored `x-forwarded-for` from 127.0.0.1, which isn't a trusted proxy, so the client is 127.0.0.1; if that's your proxy, write `trustedProxies = ['127.0.0.1']` and `forwardedHeader = 'x-forwarded-for'` under `[profiles.production.http]` (said once)``. It's how you find out why every visitor is `127.0.0.1`.
- **`[profiles.<name>.http] trustedProxies`** lists the proxies: addresses (`'127.0.0.1'`), ranges (`'10.0.0.0/8'`, `'fd00::/8'`), and `'unix'` for whatever connects to the server's own Unix socket. **`forwardedHeader`** names the one header they set, `'x-forwarded-for'` or `'forwarded'` (RFC 7239's `for=`), and is required with it, with no default: only that header is read, since trusting both would let a client send the one the proxy doesn't overwrite. They're per profile only, because the proxies in front of a server are a deployment's (written under the top-level `[http]`, each is refused with E0704), and a reload applies a change to either.
- **From a trusted peer, the header is read from the right**: each proxy appends the address it saw, so the server skips every address that is itself a trusted proxy and takes the first that isn't. With `trustedProxies = ['127.0.0.1', '10.0.0.0/8']`, `x-forwarded-for: 6.6.6.6, 203.0.113.9, 10.1.2.3` from nginx on loopback is `203.0.113.9`; `6.6.6.6` is whatever the client wrote. Repeated header lines are one list, in order. An entry that isn't a bare address (`for=` may be quoted, bracketed and carry a port: `for="[2001:db8::17]:4711"`), `unknown`, or a header that isn't there leaves the peer; when every entry is a proxy, the leftmost is the client. A peer that isn't in the list gets nothing read, whatever it sends.
- **The scheme comes with it.** The server speaks plain HTTP (a proxy terminates TLS), so `request.url.scheme` is `'http'` unless a trusted proxy says otherwise: `x-forwarded-proto: https` (its last value, which the connecting proxy wrote) or the client's element's `proto=https` with `forwardedHeader = 'forwarded'` make it `'https'`, and the port `host` leaves out is then 443. The same header from anyone else changes nothing. A `Secure` cookie or a link in a mail can then rely on `url`.
- **A Unix socket has no address**, so over one `clientAddress` is `null` unless `'unix'` is trusted and the proxy names a client; it's `null` too when that trusted proxy sends no header. It's never a made-up address such as `127.0.0.1`: one that looks real would be counted as a real client, every visitor as one.
- **A mapped peer is read as IPv4**: a dual-stack socket (`address = '[::]:8080'`) reports an IPv4 client as `::ffff:192.0.2.1`, and the server unmaps it to `192.0.2.1`, for `clientAddress` and for matching `trustedProxies`, as it does an address in the header. An `IpAddress` you parse stays as written (*IP addresses*).
- **`skate.toml` refuses**, with the entry to write instead, anything that isn't an address, a range or `'unix'` (`localhost`, a port, brackets, `10.1.2.3/8` with bits past its length, `::ffff:10.0.0.1`), and **`0.0.0.0/0` and `::/0`**, which would let anyone name the client (E0703); and either setting without the other (E0768), with the line to add.
- **In a test**, `Request.create('GET', '/', clientAddress = IpAddress.parse('203.0.113.9') ?? panic('an address'))` gives the request the address the server would have worked out; by default it's `null`, and a forwarding header in the request is only a header. A WebSocket's `socket.request` and an event stream's request carry it, as the handshake's did.
- **Not in the request log**: the address is personal data, and a proxy in front logs it where it means something.

### Calling other services

<!-- fragment: lines from different places in an app -->
```sk8
import @skate.http [Headers, HttpClient, Request, StatusError];

constant stripe = HttpClient.configure(
    'https://api.stripe.com',
    Headers({ authorization: `Bearer {secrets.stripeKey}` }),
) ?? panic('the Stripe client');

constant reply = try stripe.send(Request.create('POST', '/v1/charges').setForm(Charge, charge));
constant made = try reply.decodeJson(Charge);
```

```toml
[network]
destinations = ['https://api.stripe.com']
```

- **A client is for one destination**: a scheme, a host and a port, with no path. `HttpClient.configure(destination, headers, timeout, retries, redirects, maxResponseBytes)` holds what belongs to that service, its key included, so the key can only go there whatever a request's path says. Configuring does no I/O; connections are made by the first `send` and kept for the next.
- **`skate.toml` lists every destination** the program may reach, in `[network] destinations`, and a profile may add its own under `[profiles.<name>.network]`. An entry is `scheme://host[:port]`; `*.example.com` allows its subdomains (not `example.com` itself), and `https://*` any public HTTPS host, never a loopback or private address, for webhooks to addresses users give. **With no list, the program sends nothing.** A client for a destination that isn't listed is a `ConfigurationError` that names the line to add. `skate check` reads a destination written in the code against every profile's list and offers the line to add (E0716).
- **A request to send is a `Request`**, built as a test builds one: `Request.create(method, path, query, headers, body, params)`. **The path is a URL Pattern, as a route's is, filled from `params`** with each value escaped for its segment: `Request.create('POST', '/v1/payment_intents/:id/capture', params = { id: intent.id })`; a literal path's names are checked against `params` by `skate check` (E0691), and a query after `?` passes through. It comes with `setJson`, `setText` and `setForm` (a record as a urlencoded form, nested records as `name[field]`, or as `multipart/form-data` when it holds a `FormFile`) for its body. Its `host` and `cookie` headers are never sent, so a handler's own request passed to `send` can't leak the visitor's cookies; passing it on at all is warned about (L0011), since its other headers and its body are the visitor's too.
- **`client.send(request)` gives a `Result<Response, SendError>`.** A reply from 200 to 299 is the result. Any other is a **`StatusError`**, holding the reply, so its body can still be read (`failed.response.decodeJson(StripeError)`). Couldn't connect, including a certificate that isn't trusted, is a `ConnectError`, and an exchange that broke after connecting (a timeout, a dropped connection, a reply too large) a **`TransferError`**. None of them carries an HTTP status: `answer` gives each a bare 500, since the service that failed isn't the visitor's.
- **`response.decodeJson(Type)`** reads a reply's body as JSON whatever content type it came with, failing with a plain `DecodeError` or `InvalidJson`: the other service's mistakes, not the visitor's 400.
- **Timeouts are a `Duration`, 10 seconds by default**, for the whole exchange, and never past the request's own deadline: an outbound call can't outlive the request it serves.
- **Retries and redirects are off by default.** `retries` tries again after a failed connection, and after a timeout or a 429, 502, 503 or 504 when the method can be repeated safely (`GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS`) or the request has an `idempotency-key` header. `redirects` follows that many within the destination; one that leads elsewhere is a `StatusError`.
- **A reply over `maxResponseBytes`** (8MB, 8,388,608 bytes, by default, counted after decompression, as `limits.body` counts) is a `TransferError`.
- **The client asks for gzip and undoes it**, the other half of its own request: a decoded reply has no `content-encoding` or `content-length`, so the `Response` describes the body it holds, and a damaged one is a `TransferError`. A reply in a coding it doesn't decode (it doesn't ask for any other) arrives as sent, header included, for `decompress` in `@skate.compression`.
- **TLS is always verified**, against the operating system's trust store, with no way to turn it off. Proxies aren't used, whatever the environment says.
- **Every exchange is logged** with its method, destination, status and duration (`POST https://api.stripe.com 200 312ms`): at `debug` for a 2xx, at `warning` otherwise.
- **Tests never reach the network.** `intercept(client, handler)` from `@skate.test` answers a client's requests with a handler of the test's own, `(request, response) => response`, for the rest of that test, and `readRequests()` lists what was sent, as it was sent: the client's headers added, the URL its destination. Under `skate test` a client that isn't intercepted refuses to send.

### Running programs

```sk8
import @skate.command [Command];
import @skate.timestamp [Duration];

constant git = Command.configure(
    'git',
    environment = Map({ GIT_TERMINAL_PROMPT: '0', GIT_CONFIG_NOSYSTEM: '1' }),
    timeout = Duration.fromMinutes(2),
) ?? panic('git');

constant listed = try git.run(['for-each-ref', '--format=%(refname:short)', 'refs/tags/'], directory = 'mirrors/app.git');
constant tags = (try string(listed.output)).split('\n');
```

```toml
[commands]
run = ['git']

[profiles.production.commands]
maximum = 2
```

- **A program, once started, is outside every check Skate makes**: it reads any file its user can and connects anywhere. `skate.toml` governs *which* program runs, never what it does, so this is the largest grant a project can make, and the docs, `skate check`'s message and `skate check app.sk8r`'s report all say so.
- **`skate.toml` lists every program the project may run**, in `[commands] run`; a profile adds its own under `[profiles.<name>.commands]`, and a declared script under `[scripts.<name>.commands]`, for that script only. **With no list, nothing runs.** An entry is one exact program: a bare name (`'git'`) or an absolute path (`'/usr/bin/convert'`), never a pattern, a relative path, `~` or `..` (E0703). `Command.configure(program)` must be given exactly an entry (`'/usr/bin/git'` isn't `'git'`); otherwise it's a `ConfigurationError` naming the line to add, and the profile that lacks it when another lists it. `skate check` reads a program written in the code against every profile's list (E0769). `skate check --write` never adds a grant. **Listing a program grants whatever it does with any arguments.** A shell or an interpreter (`sh`, `env`, `python`) runs whatever it's told to, and so does `git` with `-c core.sshCommand=…` or `--upload-pack`, `tar` with `--to-command` and `ssh` with `-o ProxyCommand`. So `skate check` doesn't sort programs into safe and dangerous: list only a program you'd trust with whatever this process can reach.
- **A bare name is found on `PATH` once, as the server or script starts**, and never looked up again, so a later change to `PATH` or a file dropped in a folder on it changes nothing. A server logs what it found (`commands: git is /usr/bin/git`), and a listed program that isn't there refuses the start.
- **Arguments are a list, each handed to the program as written.** There's no shell: nothing is split, and `*`, `$`, `;` and `~` are only characters, so there is nothing to inject into. There's no way to run a command line given as one string. An argument holding a NUL is a `StartError`. **What a program makes of its arguments is its own business:** a value starting with `-` is an option to most programs, and git reads a URL such as `ext::…` as a program to run. Put `--` before values from outside, and check a URL's scheme before handing it over.
- **`fixedArguments` start every run's arguments**, and `run`'s follow: `Command.configure('git', fixedArguments = ['fetch', '--no-tags', '--'])` runs `git fetch --no-tags -- origin` for `run(['origin'])`. With `--` last, whoever runs the command gives values, never options, and the app's own code can't forget the `--`. The whole list is what the program gets, so it's what a NUL's `StartError` counts in, what the `debug` log shows and what an `interceptCommand` handler is given. A fixed argument holding a NUL is a `ConfigurationError` at `configure`.
- **Nothing is inherited.** The program gets exactly the `environment` given to `configure`, with no `PATH`, `HOME` or `LANG` unless it's given them, so a secret reaches it only through that map, where `reveal()` marks the spot. **A variable starting with `LD_` or `DYLD_` is a `ConfigurationError`**: it makes the program load a library of the setter's choosing before its own code. A program that really needs one can be listed as a wrapper script that sets it. Other variables can name a program too (`GIT_SSH_COMMAND`, `PAGER`), so an environment is as much a part of the grant as the program.
- **`directory` is where it starts**: a folder `[files]` lists, for reading or writing, or one inside it, relative to the working directory as every path is; any other is a `StartError` naming the line to add. **Left out, the program starts in an empty folder of its own that it can't write to**, so "the current directory" is never an accident. It governs where the program starts, not what it can open.
- **A `directory` given to `configure` fixes the folder**: a run that names none starts there, and one that names its own must name that folder or one inside it. Folders are compared a part at a time, so `mirrors2` isn't inside `mirrors`, and again once links are followed, so a link inside it can't lead out. One outside is a `StartError` naming the command's folder. `configure` checks the folder against `[files]`, a `ConfigurationError` naming the line to add, but not against the disk: a server configures its commands as it starts, perhaps before the folder is made. Each run checks that it exists and that no link leads out of it.
- **Limits.** `timeout` (10 seconds by default) bounds each run, never past the run's own deadline; a script has no time limit of its own. Standard output and error together may be `maxOutputBytes` (8MB by default); one byte more stops it. One more than `[profiles.<name>.commands] maximum` (4 by default) running at once is a `StartError` at once. The program's own memory isn't limited **(later)**: for a whole service, systemd's `MemoryMax=` does it.
- **`input` is written to its standard input, which is then closed, and both outputs are collected as `bytes`**, `string(output)` for text. Reading and writing a program a piece at a time, for output larger than memory, is **(later)**.
- **`command.run(arguments, input, directory)` gives a `Result<CommandOutput, RunError>`.** A status of 0 is the `CommandOutput` (`output`, `errorOutput`, `duration`). Any other status is an **`ExitError`** holding it and both outputs, so a program whose status is an answer (`git diff --quiet`, `grep`) is read with a `match` on `status`. One that never ran is a **`StartError`**; one that was stopped, by its time, by writing too much or by a signal from elsewhere, is a **`StopError`** whose `reason` is `'time'`, `'output'` or `'signal'`.
- **No program outlives the run that started it.** `run` returns only once the program has ended. At its time it's sent `SIGTERM`, then `SIGKILL` two seconds later; it leads a process group of its own, and the signal goes to the group, so what it started is stopped with it. When it ends, whatever it left running in its group is stopped too, and a server or script that's ending stops every program still running the same way, `SIGTERM` and then `SIGKILL` two seconds later, so a program can tidy up (git removes its lock files); a second Ctrl-C to `skate run` kills them at once. There is no way to start a program and leave it running: a daemon is `skate serve -d`'s job.
- **Every run is logged** with its program, status and duration (`git exit 0 412ms`), at `debug` for 0 and at `warning` otherwise; its arguments only at `debug`, since they can hold a token.
- **Under `skate test` no program is ever started.** `configure` still checks the list, but no listed program is looked for, so none needs to be installed. **`interceptCommand(command, handler)`** from `@skate.test` answers the command's runs with a handler of the test's own, `(arguments, input, directory) => …`, for the rest of that test, as `intercept` does for a client. It's given the arguments the program would get, the command's `fixedArguments` and then the run's, and the folder it would start in, the command's own `directory` when the run names none. The handler returns what `run` returns, so it can answer with an `ExitError` (`failure(ExitError({ program: 'git', status: 128, output: bytes(''), errorOutput: bytes('fatal: not a git repository') }))`) as well as a `CommandOutput`. A run is checked first as it would be anywhere: an argument holding a NUL, or a `directory` `[files]` doesn't grant, is the `StartError`, and the handler isn't called. A command that isn't intercepted stops the test saying why, and `interceptCommand` outside a test stops the program, so only a test can stand in for a program.
- **A package that names a program needs the `commands` capability**, and a project grants it as any other (`allow = ['commands']`); the project's `[commands]` still says which programs. Running a `Command` the app configured and handed in needs nothing, which is why what's handed in matters (below).
- Not on Windows.

**A `Command` runs its program with any arguments, and for many programs an argument can name another program to run.** git runs one for `-c core.sshCommand=…`, for `--upload-pack=…` and for an `ext::` URL. So hand a package a function that runs the one thing it needs, or a `Command` whose `fixedArguments` end in `--` and whose `directory` is fixed. A `Command` passed to a package whole is that package running the program as it likes, under the app's grant.

Here is git, configured so that whoever runs it gives only a remote and a mirror:

```sk8
import @skate.command [Command, CommandOutput, RunError];

// No prompt, no configuration but the repository's own, HTTPS only,
// and every option fixed here.
constant git = Command.configure(
    'git',
    environment = Map({
        GIT_TERMINAL_PROMPT: '0',
        GIT_CONFIG_NOSYSTEM: '1',
        GIT_CONFIG_GLOBAL: '/dev/null',
        GIT_ALLOW_PROTOCOL: 'https',
    }),
    fixedArguments = ['fetch', '--no-tags', '--prune', '--'],
    directory = 'mirrors',
) ??
    panic('git');

type NotHttps extends Error = {
    remote: string,
    getter message: string = (self) => `{self.remote} isn't an https:// URL`,
};

// Runs `git fetch --no-tags --prune -- <remote>` in `mirrors/<name>`,
// and nothing else: hand a package this, not `git`.
export constant fetchMirror = (
    name: string,
    remote: string,
): Result<CommandOutput, RunError | NotHttps> => {
    fail NotHttps({ remote }) if (remote.startsWith('https://') == false);
    return ok(try git.run([remote], directory = `mirrors/{name}`));
};
```

```toml
[commands]
run = ['git']

[files]
write = ['mirrors/']
```

The scheme check comes first because git reads meaning into a remote, and `GIT_ALLOW_PROTOCOL` refuses `ext::` again should the check be wrong. **What this doesn't do:** it can't make safe a program that reads meaning into a value itself (a URL's scheme, a file name ImageMagick reads as a script), so check such values before they're handed over; and it does nothing about what the program does once it has started, which is still the largest grant a project can make.

### Redis

```sk8
import @skate.redis [redis, Redis, RedisCommand, RedisError];
import @skate.timestamp [Duration];

// The password comes from the environment, as a `Secret<string>`.
constant cacheAt = (password: Secret<string>): Redis =>
    Redis.configure('rediss://cache.example.com', password = password) ?? panic('the cache');

// A page kept five minutes: the path joined into the key, the body one argument whatever it holds.
constant keep = (path: string, body: bytes, ttl: Duration): RedisCommand =>
    redis`SET page:{path} {body} EX {ttl.toSeconds()}`;

// A hash read as a record: each field from the entry of its name, its text read as the field's type.
type Profile = { name: string, visits: integer };

constant profileOf = (cache: Redis, id: string): Result<Profile, RedisError | DecodeError> =>
    cache.call(Profile, redis`HGETALL profile:{id}`);

// A rate limit in one round trip: this visit counted, and how long the window has left.
type Window = { count: integer, remaining: integer };

constant visit = (cache: Redis, visitor: string): Result<Window, RedisError | DecodeError> =>
    cache.sendPipeline(
        Window,
        { count: redis`INCR rate:{visitor}`, remaining: redis`PTTL rate:{visitor}` },
        atomic = true,
    );
```

```toml
[network]
destinations = ['rediss://cache.example.com']
```

`@skate.redis` writes commands for a Redis server as templates, sends them, one at a time or several together, and reads each reply into the type the call names. `cache.lock(key, wait)` takes a lock every process using the server sees, and sessions can be kept there (`RedisBackend`, in *Cookies, locks and sessions*).

- **A command is a `redis` template**, a `RedisCommand`, in Redis's own words: `` redis`SET page:{path} {body} EX 300` `` is the line on `SET`'s page in Redis's documentation. Words are split at spaces and line breaks. There is one entry for every command, and no function per command.
- **A hole on its own is one argument, whatever it holds**, so a value with a space or a line break in it can't become two arguments or a second command, and `bytes` go as they are. It takes text, `bytes`, any integer, `float` or `decimal` (written as a text template writes them), or a `Secret` of one; **an array is one argument per item** (`` redis`DEL {keys}` ``, none for an empty one); **a `RedisCommand` is spliced in**, its words following as arguments of their own.
- **A hole inside a word joins it**: `page:{path}`, `rate:{visitor}:{minute}`, text and whole numbers only (E0698). **Quotes make one argument of literal text with spaces**, `"hello there"` or `'it is'`: a quote starts a word and its closing quote ends it, and a hole inside quotes is an error with the quotes taken away as its fix (E0695).
- **Refused in a hole, each with the conversion to write (E0698):** a `boolean` (Redis says yes or no with `1` and `0`, or a word such as `NX`), `null` (every argument is sent: write the command without it), a `Duration` or `Timestamp` (the word before it gives the unit: `{ttl.toSeconds()}` after `EX`, `{at.toMilliseconds()}` after `PXAT`), and records and maps (field by field: `name {profile.name} visits {profile.visits}`). A placeholder is an error (E0699).
- **The command's name is written out** (E0697), so a command that would change the connection for the other requests sharing it is refused when the program is checked, saying what to write instead (E0696): subscribing, `MULTI`, `EXEC`, `DISCARD`, `WATCH`, `SELECT` (the database is in the URL), `AUTH` and `HELLO` (they're `configure`'s), `RESET`, `QUIT`, `MONITOR`, `SYNC`, `PSYNC`, and `CLIENT REPLY`, `CLIENT TRACKING` and `CLIENT CACHING`. A command the server doesn't know, or a misspelt option, is the server's to find, as a query's mistakes are the database's.
- **In a text template a command shows its words with `?` for each value**, one per argument: `SET page:? ? EX 300`, `DEL ? ? ?` for an array of three. That is what a log line or an error carries, never a key or a value.
- **`Redis.configure(url, password = null, rootCertificate = null, timeout = Duration.fromSeconds(5), maxReplyBytes = 8_388_608)`** does no I/O and fails with a `ConfigurationError`. The URL is `redis://[user@]host[:port][/database]`, `rediss://` for TLS, port 6379 and database 0 when they aren't written, or **`unix:///path/to/redis.sock?db=2`** for a socket on the same machine (the form most clients read). Every other key after `?` is refused by name. `valkey://` is refused with `redis://` as the scheme to write, and `redis+unix://` and `redis-socket://` with `unix://`.
- **The password is best given as `password`**, a `Secret<string>` from the environment, so the URL can be a literal `skate check` reads against `skate.toml`; one inside the URL (`redis://app:…@cache.internal`) is accepted too, and both at once is a `ConfigurationError`. A handle shows where it connects (`<Redis redis://app@cache.internal/2>`), never the password.
- **The server must be listed:** a host in `[network] destinations` (`'redis://cache.internal'`, `'rediss://cache.example.com:6380'`), a socket in `[files] write` (connecting to one writes to it); `https://*` never covers one. Plain `redis://` to a host that isn't on this machine is allowed when it's listed, since the scheme and the entry both say it. `redis://` and `rediss://` are two destinations: listing one doesn't allow the other. A literal URL not listed under every profile is found by `skate check` (E0716), which offers the line to add. `rootCertificate` names a PEM file under `[files] read`, for a server whose certificate a private authority signed, and is only for `rediss://`. TLS is always verified, against the operating system's trust store, or only `rootCertificate`'s authority when it's given; the file is read when a connection opens. A certificate refused is a `ConnectError` saying why in plain words and what to do: it isn't signed by an authority this machine trusts (name yours with `rootCertificate`), or not by the one `rootCertificate` names, or it's for another name, or out of its dates; a port that doesn't answer the handshake within `timeout` is most often one that doesn't speak TLS, and the error says to check it. Configuring needs the `network` and `files` capabilities, as `Database.configure` does; `connect`, `call`, `pipeline` and `lock` need none, since they use a handle the program made.
- **`cache.call(Type, command)` sends one command and reads the reply as `Type`**, giving a `Result<Type, RedisError | DecodeError>`. Text reads as a `string` (UTF-8, or a `DecodeError` naming the first byte that isn't, with `bytes` as the fix) or as `bytes`, as sent; a number as an integer type (out of range is an issue, never wrapped), `float` or `decimal` (`1.50` keeps its places; `inf` isn't one); `T | null` for a reply that may be null, as `GET` of a missing key is; `T[]` or `Set<T>` from an array or a set; `Map<K, V>` from a map, its keys read as `K`; a literal type such as `'OK'` from text equal to it; a `Secret<T>` as `T`, never shown in an issue. **Three conversions, each stated:** a bulk string is text read into the declared type, since Redis stores and sends numbers as strings (`GET counter` is an `integer`; `"42a"` isn't one); the integers 0 and 1 read as a `boolean`, which is how Redis answers yes or no (`SISMEMBER`, `EXISTS`); and **a record reads from a map by its fields' names** (an extra entry is ignored, a missing field takes its default and is an issue when it has none) **or from an array of exactly one item per field, by position**, which is how pairs such as `ZRANGE … WITHSCORES` get names (`type Scored = { member: string, score: float }`). **This is the one place in Skate where a record's field order matters**, and only for an array reply: Redis fixes the order of the pair's parts, and Skate has no tuples to name them by. A pipeline doesn't do it: `sendPipeline` matches its replies to a record's fields by name. A reply that doesn't fit is a `DecodeError` with every issue's path into the reply (`/0/score`). A literal or generic type is named before it's passed, as any generic type is (`type Done = 'OK';`, `type Tags = Set<string>;`). `HGETALL` of a key that isn't there is an empty map, not `null`, so a record reads as its defaults, or as its missing fields. Attributes are read and dropped, a push the server sends unasked is skipped, and an error inside an array (as a script can give) fails the call as one at the top does.
- **`cache.sendPipeline(Type, commands, atomic = false)` sends every command in one write** and reads their replies as `Type`, **in the shape the commands went in**. An array of commands (written in the call or built while the program runs) is read as an array type, `integer[]`, each reply as its item type. **Commands named in a record written in the call are read as a record type by name**: each reply goes to the field with its command's name, whatever order the type declares its fields in (`` cache.sendPipeline(Window, { count: redis`INCR rate:{visitor}`, remaining: redis`PTTL rate:{visitor}` }) `` for `type Window = { remaining: integer, count: integer }`). They're sent in the order they're written, so the record has to be written in the call: one held in a constant, or spread in, is an error (E0762), since a stored record keeps its fields by name and that order is gone. A command named for no field, or a field no command is named for, is an error when the program is checked (E0721), and so are an array of commands for a record, or named commands for an array (E0761, whose fix names an array's commands after the record's fields). A record type a generic function passes on, with an array of commands, fails with a `DecodeError` before anything is sent. Each reply is read as `call` reads one. Without `atomic`, other clients' commands may run between the pipeline's. **`atomic = true` is isolated, not rolled back**: the commands go between `MULTI` and `EXEC`, in the same write, so no other client's command runs between them, but when one fails the others still run, and what they did stays done; it isn't a database transaction. **Any error reply fails the whole call** with that command's `CommandError`, whose `reason` says which command it was (`it was the 2nd of 3 commands`) and that the others ran, or, for a command Redis refused as an atomic pipeline was queued (an unknown command, the wrong number of arguments), that none of them did. **An empty `commands` panics**: there's nothing to send. `timeout`, `maxReplyBytes` and the request's memory limit apply to the replies together, as to one call's; a pipeline that fails without the server's answer is a `CommandError` with no `code`, naming all its commands, which may have run.
- **Not read as a reply, when the program is checked (E0416):** a `Timestamp` or a `Duration`, alone or as a field, since the reply holds only the number and the command says its unit (read an `integer` and convert it, as `Duration.fromMilliseconds` reads `PTTL`'s), and `Json`, since a value stored as JSON is text (read a `string` and pass it to `Json.decode`).
- **`RedisError = ConnectError | CommandError`.** A `ConnectError` means nothing was sent. A **`CommandError`** has `code`, Redis's word for the error (`'WRONGTYPE'`, `'NOSCRIPT'`, `'ERR'` when the reply has none), `reason`, and `command`, the command's text form with `?` for each value; the arguments Redis repeats after an unknown command are left out, so neither holds a key or a value. **`code` is `null` when the failure isn't the server's answer**: no reply within `timeout`, the connection dropped, or a reply too large or unreadable; then the command may have run. No HTTP status: `response.answer` gives a bare 500.
- **Connections belong to the request**, as a database's do: the first command checks one out (`cache.connect()` does it sooner, and again does nothing), and the request's end gives it back. At most 16 wait for each set of settings, so a `Redis` configured again with the same ones (in every request, say) takes the connections the last one gave back; one idle for over a minute is pinged before it's used, and one idle for over ten is closed. **A connection whose call failed is closed, never reused, and no command is sent twice**: a command that failed partway may have run.
- **Connecting** sends `HELLO 3` (with `AUTH` and the user, `default` when the URL names none, and `SETNAME skate`), the library's name and version (`CLIENT SETINFO`, whose errors are ignored), and `SELECT` when the database isn't 0, in one round trip. **Only RESP3 is spoken**, so a server older than Redis 6 is a `ConnectError` that says so, as are `NOPROTO`, a wrong password (`WRONGPASS`), a password the server needs and didn't get (`NOAUTH`), a database the server doesn't have, a Cluster node and a Sentinel. A user named without a password is sent with an empty one, which a `nopass` user accepts. A server with no password accepts any, so a successful connection doesn't prove the server checks passwords.
- **`timeout`** (5 seconds by default) bounds connecting and each call, and never runs past the request's own deadline, which stops the request with its own timeout. A blocking command waits no longer: `BLPOP jobs 0` ends at `timeout` as a failed call. **`maxReplyBytes`** (8MB, 8,388,608 bytes, by default) bounds one reply, counted as it arrives: one longer is a `CommandError`, refused before the rest is read. A reply also counts against the request's memory limit as it arrives.
- **Every command is logged** with its name, the server and how long it took, never a key or a value (`GET redis://cache.internal 1ms`): at `debug` for a reply, at `warning` for an error reply (with its code) or a failed call. A pipeline is one line, its commands' names joined by commas (`INCR,PTTL`), between `MULTI` and `EXEC` when it's atomic.
- **`cache.lock(key, wait, queue = 4)` takes a lock on `key` among every process that uses the server**, giving a `Result<Lock, LockBusy | RedisError>`: the same `Lock` as `Lock.acquire`'s (*Cookies, locks and sessions*), given back by `lock.release()` or when the request ends, however it ends. The run takes the key in its own process first, so runs there wait in the order they came, at most `queue` of them, and then sets a Redis key holding 20 random bytes only if it isn't set (`SET key token NX PX lease`), asking again every 10 to 50 ms until `wait` or the request's deadline; between processes there's no order. The lease is the request's remaining time plus five seconds, so Redis frees the key by itself if the process dies, but never while the request still runs. Giving it back deletes the key only if it still holds this request's token, by a script, so a request whose lease ran out can't delete the next holder's. `Duration.fromSeconds(0)` takes it only if it's free. The key is a Redis key: start it with what it's for (`` `lock:payment/{id}` ``). **It holds while that one server stays up and keeps its clock:** after a failover to a replica that hadn't received the key, or a restart without persistence, two requests may each hold it, so a change that must never happen twice should also be conditional in Redis itself. Spreading one lock over several servers (Redlock) isn't offered.
- **Under `skate test`, a `Redis` connects**, as a `Database` does: it is the app's own store, and the profile's `[network] destinations` still apply.
- **Other servers:** Skate is tested against Redis 8.10. Servers that speak Redis's protocol, such as Valkey, are expected to work with `redis://`, but nothing is promised for them. Redis is a registered trademark of Redis Ltd. Any rights therein are reserved to Redis Ltd. Any use by Skate is for referential purposes only and does not indicate any sponsorship, endorsement or affiliation between Redis and Skate.

### Channels

```sk8
import @skate.channel [Channel, ChannelMessage];
import @skate.process [Shared];
import @skate.redis [Redis];

type Price = { sku: string, cents: integer };

// Every process keeps the price list in memory, and drops it when any
// process changes a price.
type Prices = { db: Database, cache: Redis, list: Shared<Price[]> };

constant noPrices: Price[] = [];

// Reads the list again: what a message and a loss both call for.
constant reload = (prices: Prices): Result<void, Error> => {
    prices.list.set(try prices.db.fetchAll(Price, sql`SELECT sku, cents FROM prices`));
    return ok();
};

constant changed = (prices: Prices, message: ChannelMessage): Result<void, Error> => reload(prices);

// Some changes may not have reached this process: read from the source.
constant missed = (prices: Prices, channel: string): Result<void, Error> => reload(prices);

// In the app's `onStart`: listen, then fill the list.
constant listen = (prices: Prices): Result<void, Error> => {
    constant pricesChanged = try Channel.configure(prices.cache, 'prices_changed');
    pricesChanged.subscribe(prices, changed, missed);
    return reload(prices);
};

// Wherever a price changes: the row first, then the news, with the sku.
constant setPrice = (prices: Prices, price: Price): Result<void, Error> => {
    try prices.db.execute(sql`UPDATE prices SET cents = {price.cents} WHERE sku = {price.sku}`);
    constant pricesChanged = try Channel.configure(prices.cache, 'prices_changed');
    return pricesChanged.publish(price.sku);
};
```

A channel carries a line of text from whoever publishes to every process listening, and runs a function for each message in each of them. `@skate.channel` holds channels on Redis and on Postgres (`LISTEN`/`NOTIFY`, *On Postgres* below); the runtime keeps the connection that listens, **and each message starts a short, ordinary run**, as a request does, calling the function the program subscribed with, the context first. Nothing in a run waits for a message: there is no `next()` to call, and Skate code never waits for anything.

- **`Channel.configure(server, name, pattern = false)` describes a channel**, as `Redis.configure` describes a server: it does no I/O and fails only with a `ConfigurationError`, for an empty name (a literal `''` is refused when the program is checked, E0688), a SQLite `Database` (nothing else can listen to one), or on Postgres a pattern or a name over 63 bytes. A `Channel` can be made anywhere, so its name can be computed: ``Channel.configure(cache, `inbox:{user}`)``. Two configured alike are one channel: on Postgres, the same database URL and the same name. Refusing `pattern = true` on a `Database` when the program is checked, where the server's type is known, comes later **(later)**.
- **`channel.subscribe(context, onMessage, onMissed)`** makes this process run `onMessage(context, message)` for each message on the channel from now on, **one at a time, in the order they arrived**; messages on different channels run side by side. The message is a **`ChannelMessage { channel, text }`**: the text as published, and the channel it came on, so one function can serve several channels with a `match` on `message.channel`. `context` is kept as it is when `subscribe` is called, as a timer's is, and one holding a `Lock` the subscribing run holds panics, naming where it is. Both functions return `Result<void, Error>`. Subscribing again replaces this version's subscription to the channel; **`channel.unsubscribe()`** stops it, and what was waiting in its lane with it; **`channel.subscribed`** says whether this version is subscribed in this process. `subscribe` returns nothing and can't fail: it asks the server and waits for its answer (at most the `Redis`'s `timeout`, or as long as connecting to the database may take), and when the server can't be reached it goes on trying, and `onMissed` runs once it is.
- **`onMissed(context, channel)` is required.** It runs whenever messages may have been lost, and means "anything before now may not have reached you: put yourself right from the source": a cache reloads, a page is told to fetch again. It runs when the connection was lost and is back, when this process fell behind (below), when a message was too large or not UTF-8 text, and when a subscription that wasn't live as `subscribe` returned becomes live. A subscriber that truly loses nothing says so where a reader can see it: `(context, channel) => ok()`. Leaving it out is E0401, with that line as the fix.
- **Delivery is at most once, and every subscribed process runs the handler**: four servers and one publish are four runs, and a message published while nobody listens reaches nobody. So **a subscription handler does what every process must each do; work that must happen once is a job**: drop this process's cached copy, reload its settings, tell its own connections, never send the welcome email. A `publish` that a job is waiting is a wake-up; the table it's in decides who takes it, and a poll is its `onMissed`. A process's own publish reaches it too, in order with everyone else's.
- **A handler that fails** (an error, a panic, time or memory) is logged at `error` with its channel, under a reference of its own, with the trace: ``(`onMessage` for the channel `prices_changed` failed: …)``. The next message still runs, and nothing is tried again. A handler runs under `[limits] time` as a request does, and holds up every message after it on its channel, so it returns quickly.
- **`channel.publish(text)`** sends the text to every process subscribed now, with `PUBLISH` (or Postgres's `pg_notify`) on the run's own connection to the server, within its time. It fails with a **`PublishError { channel, reason }`** when the server can't be reached; nothing is delivered in its place. A raw `` cache.call(integer, redis`PUBLISH orders {payload}`) `` still works, and gives the number of subscribers that `publish` drops; `SUBSCRIBE` through `call` is refused (E0696), since its connection would be another request's next.
- **`pattern = true`** subscribes to every channel whose name matches `name` as a Redis glob (`orders.*`, `__keyspace@0__:cart:*`), and `message.channel` is the one that matched, which is usually the information: a keyspace event's key is in its channel's name. Redis compares every message published on the server, by anyone, with every pattern anyone holds, so keep patterns few. A pattern can be subscribed to, not published to (a `PublishError`), and a channel that one of your patterns also matches delivers each message twice. Redis's own events need its `notify-keyspace-events` setting, and `__keyevent@0__:expired` is a plain channel whose message is the key that expired.
- **Underneath, each process holds one connection per Redis server (or Postgres database) for its channels**, opened from the `Redis`'s own settings (URL, TLS, password, `[network] destinations`) and never one of the pooled connections, and **always reads it**, so Redis never sees a slow reader. A channel two versions both want is subscribed once. When the connection is lost, a warning says so (`the subscriber connection to redis://cache.internal was lost: …`, or `the listening connection to postgres://…` on Postgres), the server reconnects after 100 ms, doubling to 5 s, and subscribes again, and each channel's `onMissed` runs once the server has it. Redis Cluster and Sentinel aren't supported, as for `call`.
- **Falling behind:** each channel's messages wait their turn in a lane held to **`[profiles.<name>.subscriptions] buffer`** (1MB of text). A message that would take it past that drops everything waiting, itself too, puts `onMissed` next, and is logged with the count; messages after it queue as usual. A message over **`message`** (64KB) isn't delivered, and runs `onMissed`; publish an id and let the handler read the rest. **`maximum`** (10,000) is how many channels a process may subscribe to at once, so a loop that subscribes per user and never unsubscribes fails loudly, with a panic naming the setting. All three are read as the server starts, and a declared profile sets them as it sets every setting.
- **A subscription belongs to the version of the program that made it**, as a timer does (*Timers and shared values*): one made in `onStart` (or by the top level) waits until `onStart` returns `ok`, so a handler never runs before it has, and a failed `onStart` leaves nothing behind. During a reload both versions' handlers run for each message, until the old one is released; then its subscriptions are dropped, named after its timers in the release line (`version 1: 1 subscription was dropped (prices_changed)`). A subscription made from a request is memory: a restart forgets it, and a reload drops it with the old version, so `onStart` makes again, from the rows, what the program always wants. At shutdown the connections close first, nothing more runs, and the messages still waiting are counted in one line.
- **Testing them:** **`interceptChannels()`** from `@skate.test` keeps a test's channels in the test: for the rest of it, a publish runs this test's subscribers to that channel at once, before `publish` returns, each as a run of its own, and nothing reaches a Redis. **On Postgres the publish still goes through the database**, as `pg_notify` on the test's own connection, so that the database decides when it's heard, as it does under a server: at once outside a transaction, when `db.commit()` returns inside one, never if it rolls back, and once for the same text twice in one transaction. Such a test needs the database to be there, as a test of the queries beside the publish does already, and it hears its own publishes only, even when another test publishes to the same database at once. Without it, `subscribe` and `publish` panic, so a test never reaches a real server by accident. **`loseMessages(channel)`** runs the `onMissed` of this test's subscription to `channel`, as a lost connection would, since the function that matters most on a bad day is otherwise the one no test runs. A test subscribes as the program does, by calling `app.onStart(context)` with a context of its own, and each test starts with none.

#### On Postgres

An app already on Postgres gets channels with no other service to run: `Channel.configure(db, 'jobs')` on a Postgres `Database` is a `LISTEN`/`NOTIFY` channel, and the database itself can publish to it, from a trigger, a migration or a hand-typed `NOTIFY`.

```sql
-- Tells every listener when the flags change: the app's own writes, a
-- migration and a hand-typed UPDATE all count.
CREATE FUNCTION tell_flags_changed() RETURNS trigger AS $$
BEGIN PERFORM pg_notify('flags_changed', ''); RETURN NULL; END $$ LANGUAGE plpgsql;
CREATE TRIGGER flags_changed AFTER INSERT OR UPDATE OR DELETE ON flags
    FOR EACH STATEMENT EXECUTE FUNCTION tell_flags_changed();
```

- **The name is taken as written**: each process runs `LISTEN "flags_changed"` with the name quoted, so `Jobs` and `jobs` are two channels, and a trigger's `pg_notify('Jobs', …)` reaches `Channel.configure(db, 'Jobs')`. SQL's own `NOTIFY Jobs` folds an unquoted name to `jobs`, as Postgres folds every identifier; `pg_notify` takes it as written. A name is at most 63 bytes, Postgres's longest identifier, and there are no patterns: a program names each channel it listens to.
- **`publish` is `SELECT pg_notify(name, text)` on the run's own connection to the `Database`**, so inside `db.beginTransaction()` the notification is sent when the transaction commits, and not at all if it rolls back: a row and the news of it go together or not at all. Two identical publishes (the same channel and text) in one transaction arrive once, Postgres's rule; different ones arrive in the order published, and transactions in the order they committed. The name and the text together may be 7,900 bytes at most (Postgres takes under 8,000), and more is a `PublishError` before anything is sent: publish an id, and let the handler read the rest from the database.
- **Each process listens on one connection of its own per database** (per URL), opened as any connection from that `Database` is (its TLS rules, `[network] destinations`, `[files]` for a socket) and never one of the pooled ones. It's always read, since a listener that stops holds back the notification queue of the whole Postgres server, and it never opens a transaction, inside which a session hears nothing. **It must reach Postgres itself**: through PgBouncer in transaction mode it hears nothing, and says nothing either; session mode works, as does a direct connection beside the pooled ones. And since a listener must always be read, a query that runs `LISTEN` (or `UNLISTEN`) itself is a `QueryError`: the run's connection goes back to the pool when it ends, where nothing reads it. `NOTIFY` in SQL is a query like any other.
- **What it costs**: a commit that sent a notification takes a lock that serialises such commits across the whole server, so throughput is bounded by commits. Delivery is at most once, as on Redis: a notification sent while nobody listens reaches nobody. So the table is the truth: `onMissed` covers a dropped connection, and a timer that polls covers a notification sent while nobody listened.

| | Redis | Postgres |
|---|---|---|
| Another service to run | Yes | No, for an app already on Postgres |
| Message size | `subscriptions.message` (64KB) | Name and text 7,900 bytes |
| Throughput | Hundreds of thousands a second | Bounded by commits: a server-wide lock on each that notified |
| With the app's transaction | No: sent at once | Yes: sent at commit, dropped on rollback |
| Sent by the database itself (a trigger) | No | Yes |
| Patterns | Yes | No |
| Behind a pooler | Fine | Needs a direct or session-mode connection |
| Connections per process | One more per Redis server | One more per database |

A back office on Postgres, served by every process: feature flags each process keeps in memory, read again whenever the trigger above says the table changed, and a queue of jobs worked as soon as one is queued, with a sweep every minute for any whose news was lost. A job is told to every process, and the table's `SKIP LOCKED` decides which one works it; that's the line between the two kinds of work: a subscription handler does what every process must each do, and a job is done once. It's tested on a real Postgres, its channels intercepted, by `src/index.test.sk8` beside it, and served two processes at once by `skate serve`'s own tests.

<!-- example: examples/backoffice/src/index.sk8 -->
```sk8
// A back office on Postgres, with no other service to run: feature
// flags every process keeps in memory, read again whenever a trigger
// says the table changed, and a queue of jobs worked as soon as one is
// queued, with a sweep every minute for any whose news was lost
// (`docs/language.md`, *Channels*). Its tables are `schema.sql`.
//
// `skate-test`'s Postgres test runs `index.test.sk8` on a throwaway
// database that `DATABASE_URL` names, and `skate-serve`'s
// `postgres_channels.rs` serves it, two processes at once.

import @skate.channel [Channel, ChannelMessage];
import @skate.http [Application, Request, Response, Status];
import @skate.log [log];
import @skate.process [Environment, Shared, Timers];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

export type Flags = { newCheckout: boolean, banner: string | null };

export type Context = {
    db: Database,
    // The flags as this process last read them: every run in the
    // process reads them without a query.
    flags: Shared<Flags>,
    timers: Timers,
    // Two Postgres channels: a trigger publishes on the first, a request
    // that queues a job on the second.
    flagsChanged: Channel,
    jobQueued: Channel,
};

type Settings = { DATABASE_URL: string };

constant settings = Environment.decode(Settings, Environment.read()) ?? panic('set DATABASE_URL');

export constant db = Database.configure(settings.DATABASE_URL) ?? panic('a Postgres URL');

// A context on `db`, its flags not read yet. Naming a channel does no
// I/O.
export constant contextOn = (database: Database): Context => Context({
    db: database,
    flags: Shared.create(Flags({ newCheckout: false, banner: null })),
    timers: Timers.create(),
    flagsChanged: Channel.configure(database, 'flags_changed') ?? panic('a channel'),
    jobQueued: Channel.configure(database, 'job_queued') ?? panic('a channel'),
});

// Reads the flags into this process's copy.
constant loadFlags = (context: Context): Result<void, Error> => {
    constant read = try context.db.fetchOne(
        Flags,
        sql`SELECT new_checkout AS "newCheckout", banner FROM flags`,
    );
    context.flags.set(read);
    return ok();
};

type Job = { id: integer, kind: string, orderId: integer };

constant perform = (context: Context, job: Job): Result<void, Error> => {
    log('info', `worked job {job.id}: {job.kind} for order {job.orderId}`);
    return ok();
};

// Takes one queued job, if there is one, and does it. `SKIP LOCKED`
// keeps two processes from taking the same one, so every process can be
// told about every job.
constant workOne = (context: Context): Result<boolean, Error> => {
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant job = try context.db.fetchOneOrNull(
        Job,
        sql`DELETE FROM jobs
            WHERE id = (SELECT id FROM jobs ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 1)
            RETURNING id, kind, order_id AS "orderId"`,
    ) ??
        return ok(false);
    try perform(context, job);
    try context.db.commit();
    return ok(true);
};

// Works the queue, up to ten jobs a run. It runs when a job is queued,
// when news of one may have been lost, and every minute regardless: a
// notification reaches whoever is listening at most once, so the table
// is the truth, and this timer is what makes sure it's read.
export constant sweep = (context: Context): Result<void, Error> => {
    // Set first, so a failure below doesn't end the sweeping.
    context.timers.set('sweep-jobs', Timestamp.now() + Duration.fromMinutes(1), context, sweep);
    mutable done = 0;
    mutable more = true;
    while (more && done < 10) {
        more = try workOne(context);
        done += 1;
    }
    if (more) {
        context.timers.set('sweep-jobs', Timestamp.now(), context, sweep);
    }
    return ok();
};

// On every notification, and whenever one may have been missed (the
// connection dropped; this process fell behind), read the flags again,
// or work the queue.
constant onFlagsChanged = (context: Context, message: ChannelMessage): Result<void, Error> =>
    loadFlags(context);

constant onFlagsMissed = (context: Context, channel: string): Result<void, Error> =>
    loadFlags(context);

constant onJobQueued = (context: Context, message: ChannelMessage): Result<void, Error> =>
    sweep(context);

constant onJobsMissed = (context: Context, channel: string): Result<void, Error> => sweep(context);

// Subscribes first, then reads: a change made in between is a message
// waiting for `onStart` to return, never one missed.
constant start = (context: Context): Result<void, Error> => {
    context.flagsChanged.subscribe(context, onFlagsChanged, onFlagsMissed);
    context.jobQueued.subscribe(context, onJobQueued, onJobsMissed);
    try loadFlags(context);
    // Whatever was queued while nobody was listening.
    return sweep(context);
};

type NewOrder = { item: string };

// Reads the flags from memory, and queues a job by a row and a
// notification in one transaction: Postgres sends the notification when
// the transaction commits, and not at all if it rolls back.
constant placeOrder = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    constant order = try request.decodeJson(NewOrder);
    constant checkout = (context.flags.get().newCheckout) ? 'new' : 'classic';
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant placed = try context.db.fetchOne(
        type { id: integer },
        sql`INSERT INTO orders (item, checkout) VALUES ({order.item}, {checkout}) RETURNING id`,
    );
    try context.db.execute(sql`INSERT INTO jobs (kind, order_id) VALUES ('receipt', {placed.id})`);
    try context.jobQueued.publish('');
    try context.db.commit();
    return ok(response.setStatus(Status.created).setJson(type { id: integer }, placed));
};

constant respond = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    if (request.url.path == '/orders') {
        return placeOrder(context, request, response);
    }
    return ok(response.setJson(Flags, context.flags.get()));
};

export constant app = Application.create(
    context = contextOn(db),
    onRequest = (context: Context, request: Request, response: Response) =>
        respond(context, request, response) ?? panic('the request failed'),
    onStart = start,
);
```


### Broadcasting

**A `Broadcast` is groups of connections that reach every process on a channel**: what `ConnectionGroups` does in one process, joined to every other process's through a `Channel`, so a send on one server reaches the pages connected to all of them. It's in `@skate.broadcast`, and it's plain Skate with no `native` in it (a test keeps it so), built from `ConnectionGroups` and `Channel` as any program could build it. Here it is, whole:

<!-- example: packages/skate/broadcast.sk8 -->
```sk8
// Broadcasting: groups of open connections that reach every process on
// a channel, or only this one when given none.
// `import @skate.broadcast [Broadcast];`
//
// This file is plain Skate, with no `native` in it: everything it does
// uses `ConnectionGroups` from `@skate.http` and `Channel` from
// `@skate.channel`, which any program can call. Each policy in it is a
// line a program may want otherwise: one channel for every group; the
// JSON envelope; sending through the channel even to this process's own
// connections; listening from the first `add` and staying subscribed;
// closing everyone on a gap. A program that wants another copies the
// file and changes the line, or builds from the same parts.
//
// Make one at the top level and pass it in the context, as a
// `ConnectionGroups` is:
//
//     constant watchers = Broadcast.create(try Channel.configure(cache, 'progress'));
//
// - `watchers.add(connection, group)` in a connection's `onOpen`, and the
//   first one in this process starts it listening to the channel.
// - `try watchers.sendJson(group, Progress, value)` from anywhere, on any server:
//   one publish, and one short run per process to forward it, however
//   many connections are in the group.

import @skate.channel [Channel, ChannelMessage, PublishError];
import @skate.http [CloseCode, ConnectionGroups, EventStream, WebSocket];
import @skate.json [Json];

// Groups of this process's open connections, joined to every other
// process's that made a `Broadcast` on the same channel.
export type Broadcast = { private groups: ConnectionGroups, private channel: Channel | null };

// Groups of this process's connections. With a `channel`, what is sent
// to a group reaches its connections in every process that made a
// `Broadcast` on the same channel; with none, only this process's, which
// is all there is when one `skate serve` serves the site. One channel
// carries every group, so give each `Broadcast` a channel of its own: a
// program listens to a channel once, and a second `Broadcast` on the
// same one would find it listened to already, and hear nothing.
export constant Broadcast.create = (channel: Channel | null = null): Broadcast =>
    Broadcast({ groups: ConnectionGroups.create(), channel });

// What travels on the channel: the group, and the text for it.
type Carried = { group: string, text: string };

// From now on `connection` receives what is sent to `group`, until it
// closes or is removed. The first connection in this process starts it
// listening to the channel, and it listens from then on.
export constant add = (
    self: Broadcast,
    connection: WebSocket | EventStream,
    group: string,
): void => {
    self.groups.add(connection, group);
    constant channel = self.channel;
    if (channel != null && channel.subscribed == false) {
        channel.subscribe(self, forward, resynchronise);
    }
};

// Takes `connection` out of `group`, if it's in it.
export constant remove = (
    self: Broadcast,
    connection: WebSocket | EventStream,
    group: string,
): void => self.groups.remove(connection, group);

// Sends `text` to every connection in `group`. With a channel it's
// published, and every process forwards it to its own members, this one
// included, so every process sees one order; it fails only when the
// publish does, and then reaches nobody. With none it's sent here at
// once, and can't fail.
export constant sendText = (
    self: Broadcast,
    group: string,
    text: string,
): Result<void, PublishError> => {
    constant channel = self.channel;
    if (channel == null) {
        self.groups.sendText(group, text);
        return ok();
    }
    try channel.publish(Json.encode(Carried, Carried({ group, text })));
};

// `value` written once as JSON, and sent as `sendText` sends.
export constant sendJson = (
    self: Broadcast,
    group: string,
    $Value: type extends Data,
    value: $Value,
): Result<void, PublishError> => self.sendText(group, Json.encode($Value, value));

// How many of this process's open connections are in `group`. A number
// across processes is the program's to keep, in a store.
export constant count = (self: Broadcast, group: string): integer => self.groups.count(group);

// A message arrived on the channel: one run in this process, however
// many connections are in its group.
constant forward = (broadcast: Broadcast, message: ChannelMessage): Result<void, Error> => {
    constant carried = try Json.decode(Carried, message.text);
    broadcast.groups.sendText(carried.group, carried.text);
    return ok();
};

// Messages may have been lost. Every connection here is closed with
// "try again later", so each client reconnects and reads where things
// stand.
constant resynchronise = (broadcast: Broadcast, channel: string): Result<void, Error> => {
    broadcast.groups.closeAll(CloseCode.tryAgainLater, 'missed messages');
    return ok();
};
```

- **`Broadcast.create(channel = null)`** makes one. With a `Channel`, on Redis or on a Postgres `Database`, a send reaches the group's connections in every process that made a `Broadcast` on the same channel; with none, only this process's. **Make it at the top level and pass it in the context**, as a `ConnectionGroups` is: it holds one, and one made inside a run ends with the run. **Give each `Broadcast` a channel of its own**: one channel carries all its groups, a program listens to a channel once, and a second `Broadcast` on the same channel would find it listened to already, and hear nothing.
- **`add(connection, group)` and `remove(connection, group)`** are the groups' own, for a `WebSocket` or an `EventStream`. **The first `add` in a process starts it listening** to the channel, and it listens from then on: nothing is wired in `onStart`, and a process that never holds a connection never listens. After a reload the new version listens from its own first connection, while the old version's `Broadcast` goes on forwarding to the old connections until they've closed.
- **`sendText(group, text)` and `sendJson(group, Type, value)` return `Result<void, PublishError>`.** With a channel, the text is published in one JSON envelope, `{"group":"import:7","text":"…"}`, and every listening process, this one included, forwards it to its own members in one short run, however many there are: a send costs one `PUBLISH` (or `pg_notify`) and one run per process, never one per connection. Going through the channel even to this process's own members is what gives every process one order. A send fails only when the publish does, and then reaches nobody; with no channel it's sent here at once and can't fail. On Postgres the envelope counts toward a notification's 7,900 bytes, and a send inside `db.beginTransaction()` on the channel's own `Database` is delivered when the transaction commits, in the order the commits happened, and not at all if it rolls back.
- **`count(group)`** is how many of this process's open connections are in the group. A count across processes is the program's to keep, in a store.
- **When messages may have been lost** (the channel's `onMissed`: a dropped connection, a process that fell behind), **every connection in every group of that `Broadcast` here is closed**: a WebSocket with 1013 (try again later) and the reason `missed messages`, a stream ended. A browser's `EventSource` reconnects by itself, a page's WebSocket code reconnects when it's closed with 1013, and each reads where things stand. So **a connection's `onOpen` adds it, then reads the current state, then sends it** (*Groups of connections*), and nothing sent while it was away is needed.
- **One machine needs no channel**: one `skate serve` uses every core, so `Broadcast.create()` reaches every connection there is. With no channel it's a `ConnectionGroups` whose sends return a `Result`, so a channel can be added later without changing a caller.
- **`ConnectionGroups` alone, or a `Broadcast`?** A `Broadcast` when more than one process serves the site and a send should reach all their connections. `ConnectionGroups` itself when every connection that matters is in this process, when closing a group (`close`, `closeAll`) is wanted, or when the program wants another policy than the library's. Each policy in it is a line a program may disagree with: one channel for every group, the envelope, sending through the channel even to itself, listening from the first `add` and staying subscribed, closing everyone on a gap. A program that wants another copies the file and changes the line, or builds from the same parts.
- **A design nothing like it, from the same parts:** notifications for one user needn't go through a channel every process hears. One Redis channel per user, `` `inbox:{user}` ``, subscribed in a connection's `onOpen` only while that user has a connection in this process (`count` says when the last one has gone, and `unsubscribe` stops listening), delivers each notification to the processes that hold the user and no other; and "who is online" can be a Redis key each connection renews with a timer (`SET online:{user} 1 EX 60` every 30 seconds), which a server that dies stops renewing. That uses `Channel`, `ConnectionGroups`, `Timers` and `Lock`, a context that isn't the app's, and nothing from `@skate.broadcast`; `examples/inbox` builds it, with tests.
- **Testing:** under `interceptChannels()`, a send through a channel runs this test's forwarding at once (on Postgres, when the database delivers it: a send inside a transaction at commit), so a `WebSocketClient` or `EventStreamClient` in the group has it when the test next uses it, and **`loseMessages(channel)`** runs the gap, closing the connections. A `Broadcast` with no channel needs neither.
- **(later):** an `except` on a send, for a sender that shouldn't get its own message; and `channel.forward(groups, …)`, forwarding with no Skate run per process, where measured fan-out needs it.

A page that shows how far an import has got, on Postgres with no other service to run: the browser opens an event stream, `onOpen` puts it in the import's group and sends where the import has got to, and each batch, worked by whichever process takes it, sends the new figure to the group from inside its own transaction, so that Postgres delivers the figures in the order they were reached. Its tests are `src/index.test.sk8` beside it, on a real Postgres with its channels intercepted, and `skate serve`'s own tests serve it two processes at once, with a page's stream open on each.

<!-- example: examples/progress/src/index.sk8 -->
```sk8
// An import worked in batches, by whichever process gets to each, and a
// page that shows how far it has got. The page opens an event stream;
// the server puts it in the import's group; and each batch, on whichever
// server worked it, sends the new figure to that group in every process
// through a `Broadcast` (`docs/language.md`, *Broadcasting*). Its
// tables are `schema.sql`.
//
// `skate-test`'s Postgres test runs `index.test.sk8` on a throwaway
// database that `DATABASE_URL` names, and `skate-serve`'s
// `postgres_channels.rs` serves it, two processes at once.

import @skate.broadcast [Broadcast];
import @skate.channel [Channel, ChannelMessage];
import @skate.html [html, Page];
import @skate.http [
    Application,
    EventStream,
    EventStreamHandler,
    NotFound,
    Request,
    Response,
    Routes,
    Status,
];
import @skate.process [Environment, Timers];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

export type Context = {
    db: Database,
    timers: Timers,
    // Told when batches are queued, so that every process looks for
    // them at once.
    batchQueued: Channel,
    // The streams watching each import, in groups named `import:{id}`,
    // joined to every other process's through a Postgres channel.
    watchers: Broadcast,
};

// How far an import has got: what the page shows, and what each
// stream is sent.
export type Progress = { done: integer, total: integer };

type Settings = { DATABASE_URL: string };

constant settings = Environment.decode(Settings, Environment.read()) ?? panic('set DATABASE_URL');

export constant db = Database.configure(settings.DATABASE_URL) ?? panic('a Postgres URL');

// The group of the streams watching one import.
constant watching = (importId: integer): string => `import:{importId}`;

constant readProgress = (context: Context, importId: integer): Result<Progress | null, Error> =>
    context.db.fetchOneOrNull(Progress, sql`SELECT done, total FROM imports WHERE id = {importId}`);

// A stream opens: into the import's group first, then where the import
// has got to. In that order no figure is lost: one reached after the
// read is sent to the group, and one before it is in what was read
// (a figure reached in between may come twice, or just before the one
// read, so the page keeps the larger).
constant watch = (
    context: Context,
    stream: EventStream,
    importId: integer,
): Result<integer, Error> => {
    context.watchers.add(stream, watching(importId));
    constant progress = try readProgress(context, importId) ?? return ok(importId);
    try stream.sendJson(Progress, progress);
    return ok(importId);
};

constant progressFeed = EventStreamHandler.create(onOpen = watch);

// `GET /imports/:id/progress`, opened by the page's `EventSource`: an
// ordinary request that returns. The server keeps the stream, and no
// worker waits on it.
constant handleProgress = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> => {
    try readProgress(context, request.params.id) ??
        fail NotFound({ reason: `no import {request.params.id}` });
    return ok(response.setEventStream(request, progressFeed, context, request.params.id));
};

constant page = Page.create();

// `GET /imports/:id`: the bar, filled as far as the import has got, and
// the script that moves it. The browser reconnects by itself when a
// stream ends, and is sent the figure again.
constant handlePage = (
    context: Context,
    request: Request<{ id: integer }>,
    response: Response,
): Result<Response, Error> => {
    constant importId = request.params.id;
    constant progress = try readProgress(context, importId) ??
        fail NotFound({ reason: `no import {importId}` });
    return ok(
        response.setHtml(
            page.finish({
                title: `Import {importId}`,
                body: html`<h1>Import {importId}</h1>
<progress id="bar" max="{progress.total}" value="{progress.done}" data-feed="/imports/{importId}/progress"></progress>
<script>
const bar = document.getElementById('bar');
new EventSource(bar.dataset.feed).onmessage = (event) => \{
    const progress = JSON.parse(event.data);
    bar.max = progress.total;
    bar.value = Math.max(bar.value, progress.done);
};
</script>`,
            }),
        ),
    );
};

type NewImport = { total: integer };

// `POST /imports`: an import of `total` rows, queued as batches of ten.
// Every process is told after the commit, so the batches are there when
// they look; if this process stops in between, the minute's sweep finds
// them.
constant handleImport = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    constant wanted = try request.decodeJson(NewImport);
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant created = try context.db.fetchOne(
        type { id: integer },
        sql`INSERT INTO imports (total) VALUES ({wanted.total}) RETURNING id`,
    );
    mutable left = wanted.total;
    while (left > 0) {
        constant size = (left < 10) ? left : 10;
        try context.db.execute(
            sql`INSERT INTO batches (import_id, size) VALUES ({created.id}, {size})`,
        );
        left -= size;
    }
    try context.db.commit();
    try context.batchQueued.publish('');
    return ok(response.setStatus(Status.created).setJson(type { id: integer }, created));
};

type Batch = { importId: integer, size: integer };

// Takes one queued batch, if there is one, and works it. `SKIP LOCKED`
// keeps two processes from taking the same one.
constant workOne = (context: Context): Result<boolean, Error> => {
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant batch = try context.db.fetchOneOrNull(
        Batch,
        sql`DELETE FROM batches
            WHERE id = (SELECT id FROM batches ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 1)
            RETURNING import_id AS "importId", size`,
    ) ??
        return ok(false);
    // The batch's rows would be read and stored here: this one counts them.
    constant progress = try context.db.fetchOne(
        Progress,
        sql`UPDATE imports SET done = done + {batch.size} WHERE id = {batch.importId}
            RETURNING done, total`,
    );
    // Sent inside the transaction, on its connection: Postgres delivers
    // it at the commit, in the order the commits happened, so the figures
    // arrive in the order they were reached whichever process reached
    // them, and a batch that rolls back sends nothing.
    try context.watchers.sendJson(watching(batch.importId), Progress, progress);
    try context.db.commit();
    return ok(true);
};

// Works the queue, up to ten batches a run, when batches are queued,
// when news of them may have been lost, and every minute regardless.
export constant sweep = (context: Context): Result<void, Error> => {
    // Set first, so a failure below doesn't end the sweeping.
    context.timers.set('sweep-batches', Timestamp.now() + Duration.fromMinutes(1), context, sweep);
    mutable worked = 0;
    mutable more = true;
    while (more && worked < 10) {
        more = try workOne(context);
        worked += 1;
    }
    if (more) {
        context.timers.set('sweep-batches', Timestamp.now(), context, sweep);
    }
    return ok();
};

constant onBatchQueued = (context: Context, message: ChannelMessage): Result<void, Error> =>
    sweep(context);

constant onBatchesMissed = (context: Context, channel: string): Result<void, Error> =>
    sweep(context);

// Listens for batches, then works whatever was queued while nobody was
// listening. The `Broadcast` needs nothing here: it listens from the
// first stream that joins it.
constant start = (context: Context): Result<void, Error> => {
    context.batchQueued.subscribe(context, onBatchQueued, onBatchesMissed);
    return sweep(context);
};

constant pages = Routes.create(Context)
    .add('POST', '/imports', handleImport)
    .add('GET', '/imports/:id', handlePage)
    .add('GET', '/imports/:id/progress', handleProgress);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({
        db,
        timers: Timers.create(),
        batchQueued: Channel.configure(db, 'batch_queued') ?? panic('a channel'),
        watchers: Broadcast.create(Channel.configure(db, 'import_progress') ?? panic('a channel')),
    }),
    onRequest = respond,
    onStart = start,
);
```


A chat, two-way and for signed-in visitors only, over WebSockets on Redis: a step that refuses a visitor with no session around the chat route's handshake, a connection whose state is its room and how many lines it has said (never who the visitor is, which is read from the session for every line), `sessions.guard` so the connection lasts as long as the session (*Cookies, locks and sessions*), and every line sent to the room through a `Broadcast` on the same Redis that keeps the sessions, so signing out on one server closes the visitor's connections on all of them. Its tests are `src/index.test.sk8` beside it, on a real Redis with its channels intercepted, and `skate serve`'s own tests serve it two processes at once.

<!-- example: examples/chat/src/index.sk8 -->
```sk8
// A chat over WebSockets, for visitors who have said who they are: each
// line goes to everyone in the room, on every server, through a
// `Broadcast` on a Redis channel; a connection lasts as long as its
// visitor's session, which lives on the same Redis, so signing out on
// one server closes the visitor's connections on all of them
// (`docs/language.md`, *Broadcasting*).
//
// `skate-test`'s Redis test runs `index.test.sk8` against a throwaway
// `redis-server` that `REDIS_URL` names, and `skate-serve`'s
// `channels.rs` serves it, two processes at once.

import @skate.broadcast [Broadcast];
import @skate.channel [Channel];
import @skate.http [
    Application,
    CloseCode,
    Forbidden,
    Handler,
    Request,
    Response,
    Routes,
    WebSocket,
    WebSocketHandler,
];
import @skate.process [Environment];
import @skate.redis [Redis];
import @skate.session [SessionStore];

// Who a visitor is: what the session holds, read afresh for every line,
// so a new name shows from the next line on.
export type Visitor = { name: string };

export type Context = { members: Broadcast, sessions: SessionStore<Visitor> };

// What a connection keeps between its messages: its room, and how many
// lines it has said. Never who the visitor is: that's the session's.
type Seat = { room: string, said: integer };

type Settings = { REDIS_URL: string };

constant settings = Environment.decode(Settings, Environment.read()) ?? panic('set REDIS_URL');

constant cache = Redis.configure(settings.REDIS_URL) ?? panic('a Redis URL');

// The most lines one connection may say.
constant limit = 1000;

constant inRoom = (room: string): string => `room:{room}`;

constant join = (context: Context, socket: WebSocket, seat: Seat): Result<Seat, Error> => {
    context.members.add(socket, inRoom(seat.room));
    return ok(seat);
};

// Once per message, each a run of its own. What it returns is the state
// the next message sees.
constant say = (
    context: Context,
    socket: WebSocket,
    seat: Seat,
    text: string,
): Result<Seat, Error> => {
    if (seat.said >= limit) {
        socket.close(CloseCode.policyViolation, 'too many lines');
        return ok(seat);
    }
    // The name as the session has it now, through the request that
    // opened the connection. No session any more: nothing is said.
    constant visitor = try context.sessions.read(socket.request) ?? return ok(seat);
    try context.members.sendJson(
        inRoom(seat.room),
        type { from: string, text: string },
        { from: visitor.name, text },
    );
    return ok(Seat({ room: seat.room, said: seat.said + 1 }));
};

constant chat = WebSocketHandler.create(onOpen = join, onTextMessage = say);

// What the routes below `requireVisitor` are given: only it makes one,
// so a handler that takes one can't be reached by a visitor with no
// session.
type VisitorContext extends Context = { visitor: Visitor };

// A step: refuses a visitor with no session before the route's handler
// runs, and hands the rest on with who they are.
constant requireVisitor = (
    context: Context,
    request: Request,
    response: Response,
    next: Handler<VisitorContext>,
): Result<Response, Error> => {
    constant visitor = try context.sessions.read(request) ??
        fail Forbidden({ reason: 'say who you are first' });
    return next(VisitorContext({ ...context, visitor }), request, response);
};

// `GET /chat/:room`, sent by `new WebSocket(…)`: an ordinary route,
// below `requireVisitor`, so its step runs around the handshake. It
// answers with the upgrade, which checks the handshake and the
// `Origin`. `guard` wraps the handler so the connection ends when the
// session does (close code 3000) and keeps the session from going idle
// meanwhile. The connection's functions take a plain `Context`: `say`
// reads the visitor's name afresh for each line, rather than the one
// the step read at the handshake.
constant handleChat = (
    context: VisitorContext,
    request: Request<{ room: string }>,
    response: Response,
): Result<Response, Error> => {
    constant seat = Seat({ room: request.params.room, said: 0 });
    return response.upgrade(request, context.sessions.guard(chat), context, seat);
};

type SignIn = { name: string };

// `POST /signin`, with the name: a session of its own, under a new
// identifier.
constant handleSignIn = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    constant form = try request.decodeJson(SignIn);
    constant session = try context.sessions.lock(request);
    return session.save(response.setText('signed in'), Visitor({ name: form.name }), renew = true);
};

// `POST /signout`: the session ends, and with it every connection it
// opened, on every server.
constant handleSignOut = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    constant session = try context.sessions.lock(request);
    return session.remove(response.setText('signed out'));
};

// Signing in and out are for anyone; the chat is for visitors who have.
constant pages = Routes.create(Context)
    .add('POST', '/signin', handleSignIn)
    .add('POST', '/signout', handleSignOut)
    .addStep(requireVisitor)
    .add('GET', '/chat/:room', handleChat);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({
        members: Broadcast.create(Channel.configure(cache, 'chat-lines') ?? panic('a channel')),
        sessions: SessionStore.create(Visitor, cache) ?? panic('a session store'),
    }),
    onRequest = respond,
);
```

### Cryptography

<!-- fragment: lines from different places in an app, shown together -->
```sk8
import @skate.crypto [hash, computeHmac, isEqualInConstantTime, hashPassword, verifyPassword, EncryptionKey, Totp];

// `form.password` is a `Secret<string>`, read from the form.
constant stored = hashPassword(form.password);                      // at sign-up
constant check = try verifyPassword(form.password, user?.passwordHash);   // at sign-in: 'correct' | 'outdated' | 'incorrect'

// `keys.WEBHOOK_SECRET` is a `Secret<bytes>`, read from the environment.
constant expected = computeHmac(keys.WEBHOOK_SECRET, request.body, 'sha256');   // a webhook's signature
constant genuine = isEqualInConstantTime(expected, signature);

constant sealed = fieldKey.encrypt(bytes(secret), `users/{user.id}/totp`);
constant step = totp.verify(form.code, after = user.lastTotpStep) ?? fail Forbidden({ reason: 'wrong or used code' });
```

`@skate.crypto` has one function or type for each job a web app has, every algorithm NIST-approved and Skate's own choices following CNSA 2.0 (AES-256, SHA-512). It is **not a FIPS 140-3 validated build**: the algorithms are approved; the module running them (`aws-lc-rs`) isn't certified here, and nothing in the design keeps one from being. **`aws-lc-rs` is the only cryptography in Skate, with one exception**: logging in to PostgreSQL with a password (SCRAM-SHA-256) hashes it with the RustCrypto implementations inside the Postgres protocol library, which has no way to use another. That hashing proves the password to the server; the connection's encryption is still `aws-lc-rs`'s.

- **Random bytes:** `bytes.generateRandom(length)`, from the secure generator, the only one there is: `bytes.generateRandom(32).toBase64(urlSafe = true)` is a token.
- **Digests and HMACs name their algorithm at every call**, with no default: `hash(data, 'sha256' | 'sha512')`, `computeHmac(key, data, 'sha1' | 'sha256' | 'sha512')`, `bytes` in and out, the key a `Secret<bytes>`. `'sha512'` is the one to choose; `'sha256'` is there because other systems ask for it, and `'sha1'` only for `computeHmac`, which authenticator apps use. `md5` or `sha1(…)` gets a pointer to these. A MAC is checked with `isEqualInConstantTime`, never `==`.
- **Keys and passwords are taken as a `Secret`** (see *Secrets*): `hashPassword`, `verifyPassword`, `computeHmac`'s key, `EncryptionKey.parse`, `SigningKey.parse` and `Totp.parse`. Text in hand is wrapped with `Secret.create(text)`.
- **Passwords:** `hashPassword(password)` gives a string to store (PBKDF2-HMAC-SHA-512, 220,000 iterations, in the PHC format, salt and settings inside); `verifyPassword(password, stored)` answers `'correct'`, `'incorrect'`, or `'outdated'` (correct, but made with older settings: store a new hash). `stored` may be `null` for an account that doesn't exist, and the time taken is the same.
- **Encryption:** `EncryptionKey.parse(text)` reads 32 bytes of base64 (`skate keys encryption`, or `openssl rand -base64 32`), usually from the environment; a key can't be printed, logged or encoded. `key.encrypt(data, context)` seals with AES-256-GCM under a key derived for `context`, which isn't secret, isn't stored and must be given again to `decrypt`: sealed bytes moved to another row don't open. A context that never changes allows about four billion messages per key, so put an id in it.
- **One-time codes (TOTP)** for authenticator apps: `Totp.generate()`, `toBase32()` (a `Secret<string>`, as sensitive as the secret) to store (encrypted) and `Totp.parse` to read back, `createSetupLink(issuer, account)` for the link an authenticator app scans, which `@skate.qr` draws as a QR code (see *QR codes*), and `verify(code, after)`, which returns the time step matched, or `null`. Passing the last step accepted as `after` makes each code work once; limiting attempts is the app's job.
- **Errors never repeat what was read**: a bad key, a bad TOTP secret, and `InvalidHex`, `InvalidBase64` and `InvalidBase32` say where and why, not what, since what's decoded is often a secret.
- **Signatures:** `SigningKey.parse(pem)` and `VerifyingKey.parse(pem)` read ML-DSA-87 keys (FIPS 204, post-quantum), `key.sign(data)` gives 4,627 bytes, and `verifyingKey.verify(data, signature)` fails with `InvalidSignature`; `signingKey.verifyingKey` is the public half, and `toPem()` writes it for whoever checks. For a service that checks what another signed, with only the public key. `skate keys signing` makes a pair, and `skate keys encryption` an `EncryptionKey`.
- **Not provided:** checking RSA, ECDSA or Ed25519 signatures (tokens from identity providers, passkeys, webhooks signed that way), MD5, and reading bcrypt or Argon2 hashes. No outside service checks ML-DSA signatures yet, and a pairing with a classical signature (as Germany's BSI and the EU recommend) is **(later)**.

### Images

<!-- fragment: lines from a handler that returns a `Result<Response, Error>` -->
```sk8
import @skate.image [Image];

constant photo = try Image.parse(request.body);                       // a JPEG, PNG, WebP or GIF
constant thumbnail = photo.resize(320, 320, 'cover').toJpeg();
return ok(response.setBody(thumbnail, 'image/jpeg'));
```

`@skate.image` reads a picture, resizes it and writes it back out: enough for thumbnails, with room for more.

- **`Image.parse(data, maxPixels = 25_000_000)`** reads a JPEG, PNG, WebP or GIF (its first frame), told apart by the bytes themselves, and does all its work at once, so nothing after it can fail. **It always turns the picture upright** from the camera's orientation tag **and drops everything else in the file**, GPS position included, so what's made from it can't leak where a photo was taken. Colours are kept as the file has them; converting a file's own colour profile to sRGB is **(later)**. A picture with more than `maxPixels` pixels, or a side over 32,767, is refused from its header before any memory is taken for it, and one that would pass the request's memory limit stops the request as any other value would.
- **A failure is an `InvalidImage`** with `problem: 'unsupported' | 'damaged' | 'tooLarge'` and a `reason` naming the format or the numbers; it carries no HTTP status, since where the bytes came from decides whose mistake it is. A decoder that fails on broken data is `'damaged'`, never a crash.
- **`width`, `height` and `hasAlpha`** are properties. **An `Image` holds its pixels**, so it isn't plain data; it's written out with **`toJpeg(quality = 80)`** (1 to 100; JPEG has no transparency, so see-through pixels are shown over white) or **`toPng()`** (exact, transparency kept).
- **`resize(width, height, fit, enlarge = false)`** fits the picture to a box without distorting it: `'cover'` fills the box and crops what overflows from the centre, `'inside'` keeps the whole picture as large as fits. There's no default fit. A picture smaller than the box isn't enlarged unless `enlarge` says so (under `'cover'` it's cropped to the box's shape at its own size). Resampling is Lanczos3. To fix only the width, give the picture's own height with `'inside'`: `resize(1600, photo.height, 'inside')`.
- **A thumbnail takes a worker's time** (tens of milliseconds for a phone photo), so make it once, when the picture arrives, and store it (`bytes` binds as a BLOB), rather than for each view.
- **(later):** WebP output, crop and rotate, `'contain'` with a background colour, blur and sharpen, overlays and text, AVIF and HEIC, animation, reading at a reduced size.

### QR codes

<!-- fragment: lines from a handler that returns a `Result<Response, Error>` -->
```sk8
import @skate.qr [QrCode];

constant code = try QrCode.encode(totp.createSetupLink('Skate Shop', user.email));
return ok(response.setHtml(html`<div style="max-width: 16rem">{code.toSvg()}</div>`));
```

`@skate.qr` makes QR codes (ISO/IEC 18004) and draws them for a page: one type, a function to make one and one to draw it. The case it's for is the TOTP setup page, where an authenticator app scans the `otpauth://` link `createSetupLink` gives; tickets, payment links and "open this on your phone" are the same job.

- **`QrCode.encode(text, correction = 'medium')`** makes the smallest code that holds `text`, as its UTF-8 in byte mode: a version from 1 to 40, 21 to 177 modules a side, chosen by length. **`correction`** is how much damage the code survives: `'low'`, `'medium'`, `'quartile'` or `'high'` (the standard's L, M, Q and H, about 7%, 15%, 25% and 30%); higher means a bigger code for the same text, and the code has exactly the level asked for, never more. The mask is the one the standard's penalty scoring prefers; encoders read that scoring differently, so another encoder may draw the same text with another mask, and every mask reads the same.
- **UTF-8, with no ECI header.** The standard's default for byte mode is ISO 8859-1, but phone readers take UTF-8 and some refuse the header that would say so, so `é` and emoji are written as UTF-8 bytes and read back as themselves.
- **Text too long for the largest code is a `QrTooLong`**, with the text's `length` in bytes, the `maximum` the largest code holds and the `correction`; its message says to shorten the text or lower the correction, with both numbers. The largest code holds 2,953 bytes at `'low'`, 2,331 at `'medium'`, 1,663 at `'quartile'` and 1,273 at `'high'`. Making a code can't fail otherwise.
- **`toSvg(border = 4)`** draws the code as an `Html`: an `<svg>` element with a white square and the dark modules as one black path, and `border` light modules on every side (the standard asks for 4; a negative one panics). It has a `viewBox` and no size, so it fills the box it's put in and the page's CSS decides how large; it goes into an `html` template as a hole, and a text template, `` `{code.toSvg()}` ``, gives its markup for a file.
- **`modules`** is the grid, `boolean[][]`, row by row from the top, `true` for dark, without the border: for drawing it some other way.
- **It needs no capability**: making and drawing a code is arithmetic on the text.
- **(later):** PNG output (it needs an `Image` made from pixels), colours, a logo in the middle, Micro QR, kanji mode, structured append, `bytes` input, and reading a code.

The worked example, `examples/two-factor`, is a setup page with no JavaScript: it keeps a new secret in the session, shows it as a code and as text, and turns two-factor on only for a code made from it (its `index.test.sk8` reads the key from the page as a person would, and makes the code their app would):

<!-- example: examples/two-factor/src/index.sk8 -->
```sk8
// Turning on two-factor sign-in, with no JavaScript: the worked example
// for `@skate.qr`, in `docs/language.md` (§12, "QR codes").
//
// - `GET /two-factor` makes a new TOTP secret, keeps it in the visitor's
//   session, and shows it as a QR code for an authenticator app to
//   scan, with the same secret as text for typing in by hand.
// - `POST /two-factor` takes the six digits the app then shows. Only a
//   code made from that secret turns two-factor on, so a user who
//   scanned nothing, or the wrong code, can't lock themselves out.
//
// A real app does this for a signed-in user, and keeps the secret with
// their row, encrypted (`EncryptionKey.encrypt`), once it's confirmed.
// Here the account is fixed, and the secret waits in the session.

import @skate.crypto [Totp];
import @skate.html [html, Html, Page];
import @skate.http [Application, Forbidden, Request, Response, Routes];
import @skate.qr [QrCode];
import @skate.secret [Secret];
import @skate.session [SessionStore];

// The account being set up, and the name the app shows beside its code.
constant account = 'ann@example.com';
constant issuer = 'Skate Shop';

// What the session holds between the two requests: the secret not yet
// confirmed, as `toBase32` writes it. Sessions are kept on the server,
// in `sessions.sqlite`; the browser holds only a random identifier.
export type Pending = { secret: string };

export type Context = { sessions: SessionStore<Pending> };

constant sessions = try SessionStore.create(Pending);

type Confirmation = { code: string };

constant pages = Routes.create(Context)
    .add('GET', '/two-factor', handleSetup)
    .add('POST', '/two-factor', handleConfirm);

constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(context = Context({ sessions }), onRequest = respond);

// `GET /two-factor`: a new secret each time the page is shown, so a
// reload starts again rather than showing an old one.
constant handleSetup = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    constant totp = Totp.generate();
    constant secret = totp.toBase32().reveal();
    constant saved = try context.sessions.update(
        request,
        response,
        (current) => Pending({ secret }),
    );
    // The `otpauth://` link is what the app reads from the picture. It
    // fits a small code at the default correction, `'medium'`.
    constant code = try QrCode.encode(totp.createSetupLink(issuer, account));
    return ok(saved.setHtml(renderSetup(code, secret)));
};

// `POST /two-factor`: the code from the app, checked against the
// secret the session holds.
constant handleConfirm = (
    context: Context,
    request: Request,
    response: Response,
): Result<Response, Error> => {
    constant form = try request.decodeForm(Confirmation);
    constant pending = try context.sessions.read(request) ??
        fail Forbidden({ reason: 'open the setup page first' });
    constant totp = try Totp.parse(Secret.create(pending.secret));
    totp.verify(form.code.trim(), after = null) ??
        fail Forbidden({
            reason: 'that code doesn\'t match: scan the code again, or type the key in',
        });
    return ok(
        response.setHtml(
            renderPage(
                'Two-factor sign-in is on',
                html`<p>From now on, signing in as {account} asks for a code from your app.</p>`,
            ),
        ),
    );
};

// The code is drawn by `toSvg` as an `<svg>` element, which goes into
// the page as a hole like any other `Html`. It has no size of its own,
// so it fills the width of the box it's in.
constant renderSetup = (code: QrCode, secret: string): Html =>
    renderPage(
        'Turn on two-factor sign-in',
        html`<p>Scan this with your authenticator app:</p>
    <div style="max-width: 16rem">{code.toSvg()}</div>
    <p>Or type this key into it: <code>{secret}</code></p>
    <form method="post" action="/two-factor">
        <label>The six digits it shows <input name="code" inputmode="numeric" autocomplete="one-time-code" required></label>
        <button type="submit">Turn on</button>
    </form>`,
    );

constant renderPage = (title: string, content: Html): Html => Page.create().finish({
    title,
    body: html`<main>
    <h1>{title}</h1>
    {content}
</main>`,
});
```

### IP addresses

```sk8
import @skate.network [InvalidAddress, IpAddress];

// The address a form gave, in the one spelling it's written back in.
constant normalized = (text: string): Result<string, InvalidAddress> =>
    ok(`{try IpAddress.parse(text)}`);
```

`@skate.network` holds `IpAddress`, one type for both IPv4 and IPv6, so code that keeps or compares addresses (an allowlist, a database's host, a rate limit's key) needn't know which family a value is in.

- **`IpAddress.parse(text)`** gives a `Result<IpAddress, InvalidAddress>`. It reads IPv4 as four decimal numbers from 0 to 255 (`192.0.2.1`) and IPv6 as RFC 4291 writes it, in either case, with `::` and an IPv4 tail (`2001:DB8::1`, `::ffff:192.0.2.1`). **It reads nothing else**, and each refusal's `reason` says what to write instead: a leading zero (`010.0.0.1`, which some readers take as octal 8 and others as 10), a shortened or single-number IPv4 (`127.1`, `2130706433`), hex IPv4 (`0x7f.0.0.1`), spaces, brackets (`[::1]`, a URL's way of writing it), a port (`192.0.2.1:80`), a range (`10.0.0.0/8`) and a host name. **A zone (`fe80::1%eth0`) is refused**: it names a network interface on one machine, so it means nothing anywhere else, and the reason says to write `fe80::1`.
- **`{address}` in a template writes the canonical text** (RFC 5952): IPv4 as four numbers, IPv6 in lowercase, leading zeros dropped and the longest run of two or more zero groups written `::` (the first, if two are as long), so `2001:0DB8:0:0:0:0:0:1` is written `2001:db8::1`. Every spelling of one address is written the same way, and what's written reads back as the same address.
- **`address.bytes`** is the wire form: 4 bytes for IPv4 and 16 for IPv6, in network order (`192.0.2.1` is `c0000201`). **`address.version`** is `4` or `6`.
- **`==` compares addresses, not spellings**: `2001:db8::1` and `2001:DB8:0:0:0:0:0:1` are equal. `<` and the other orderings put every IPv4 address before every IPv6 one, then go in numeric order, so `10.0.0.9 < 10.0.0.10`, which comparing the text gets wrong.
- **An IPv4-mapped address is an IPv6 address.** `::ffff:192.0.2.1` has version `6`, 16 bytes, is written back as `::ffff:192.0.2.1` and isn't equal to `192.0.2.1`. The two reach the same host, but folding one into the other would make `==` answer a question about routing that the text didn't ask, and an allowlist written in one family would quietly start matching the other.
- **An `IpAddress` isn't `Data`**: it holds bytes, which JSON has no form for, so `Json.encode` refuses a value with one in it (E0416, naming the field). Write `` `{address}` `` into a `string` field, and read it back with `IpAddress.parse`.
- **It needs no capability**: parsing and writing are work on the text.
- **A request's client is an `IpAddress`**: `request.clientAddress`, read behind a list of trusted proxies (*The client's address*).
- **(later):** ranges (`10.0.0.0/8`) as a type, an address from its bytes, and the IPv4 address inside a mapped one.

### Compression

<!-- fragment: lines from a function that returns a `Result<…, Error>` -->
```sk8
import @skate.compression [compress, decompress];

constant packed = compress(bytes(report), 'zstd');                   // store it, send it
constant again = try string(try decompress(packed, 'zstd'));
```

`@skate.compression` makes bytes smaller and reads them back: two functions, with the format named at every call.

- **`compress(data, format, level = 'balanced')`** gives `data` complete in `format`: **`'gzip'`**, which everything reads (browsers, `gunzip`, every HTTP client), or **`'zstd'`**, smaller and several times faster, the one to choose when Skate reads the bytes back itself. The format never defaults, as `hash`'s algorithm doesn't: compressed bytes are read by someone else, so the format is a contract. The **level** is `'fastest'`, `'balanced'` or `'smallest'`, not a number, since a number means something different in each format; `'smallest'` can be a hundred times slower, so it's for bytes made once and read many times. `compress` can't fail. gzip is written with no file name and a zero time, so equal input gives equal output within a release; a later release may write different bytes, so compare what's decompressed, never what's compressed.
- **`decompress(data, format, maxBytes = 8_388_608)`** gives the data back, as a `Result`. **It always has a limit**, 8 MiB unless the call says otherwise, because a few kilobytes can decompress to gigabytes: past `maxBytes` is a failure, and nothing is cut short. There's no "unlimited"; data larger than the request's memory stops the request as any other value would, and a negative `maxBytes` panics. Several gzip members or zstd frames one after another are read as one, as `gunzip` and `zstd -d` read them. A zstd frame that asks for a window past 8 MiB (made with `zstd --long` or `--ultra`) is refused before the memory is taken.
- **A failure is a `DecompressError`** with `problem: 'damaged' | 'tooLarge'` and a `reason`: the wrong format (named, with what to pass instead), data cut short, a checksum that doesn't match, bytes after the end, no bytes at all. It holds none of the data and carries no HTTP status: a damaged upload is the client's mistake, a damaged row is the server's.
- **The format is never guessed** from the bytes. It arrives beside them (a header, a file name, a column), and the first bytes are used only to say what went wrong.
- **Compression needs no capability**: a package that uses it stays pure.
- **(later):** streaming, with `@skate.io`; `'brotli'`, with pre-compressed static files; compressing a response for the client that asked (`Accept-Encoding`); `'zlib'` and raw deflate; zstd in the HTTP client.

### Embedded files

<!-- fragment: names a file the project's folder would hold -->
```sk8
import @skate.embed [embedFile];

constant stylesheet = embedFile('assets/site.css');
```

**An embedded file is part of the program's source, and is read when the program is compiled.** `skate serve` on a project compiles it each time it starts, and `skate build` compiles it once, so a built `.sk8r` holds the file's bytes and never opens it again, even when a copy lies beside it. That is the one rule: a missing file is a `skate check` error whether or not anything will be built, never a 404 or a failure when the program runs. From a `.sk8r`, a top-level `embedFile` does no I/O when the program loads.

- **`embedFile(path)`** comes from `@skate.embed` and gives an **`EmbeddedFile`**, an opaque type only `embedFile` makes, with four properties: **`path`** (the path read, from the folder that holds `skate.toml`: as written, or the file a pattern matched), **`name`** (its last part: `site.css`), **`contents`** (`bytes`, exactly as on disk: no line-ending conversion, no trimming; text is `string(file.contents)`) and **`hash`** (the SHA-256 of `contents`, 32 bytes, worked out when the program was compiled). The call may appear anywhere an expression can, and two calls naming one file share it.
- **The path is written out in quotes in the call** (E0650): the compiler has to see which file, so a name holding the path, a concatenation or a parameter is refused, as is `embedFile` used as a value. `embedFile` is recognised by which definition it is, as `sql` is, so renaming it on import keeps working.
- **The path starts from the folder that holds `skate.toml`** (a package's own folder, for a package's files), with `/` between its parts on every computer. Refused by their text (E0652): an absolute path, `..`, `.` and empty parts, `\` (the fix swaps it for `/`), a leading `./` (the fix removes it), and any part starting with `.` (`.env`, `.git`). Refused on disk: a file that isn't there (E0651, which says where it is when it's under `src/` instead, or what the folder holds), **a name whose capitals differ from the file's, on every computer**, so a laptop that finds `Logo.png` for `logo.png` can't pass what a Linux build fails (E0651, fixed mechanically), a folder or a symbolic link anywhere on the way (E0653), and a file over 64 MB (E0654). A file over 4 MB is embedded with a warning (L0013).
- **A path may be a pattern that matches exactly one file**, for a frontend build (Vite, webpack, esbuild) that puts a content hash in each name: `embedFile('assets/app.*.css')` embeds `assets/app.3f9a1c.css`, and the code doesn't change when the next build writes `app.8b2e07.css`. **`*` stands for any characters, none included, within one part of the path, never `/`**, in any part (`'build/*/main.js'`); there's no `**` (E0652, whose fix uses one `*`), `?` or character class, which are taken as written. The folder before the first `*` is found by the path rules above, and the file matched is then read by them all, so a `.`-name, a folder or a link that matches is refused as it would be written out. **No match** is an error listing what the folder holds, which names the folder when the file is one below and `*` would have had to cross `/` (E0766); **more than one** lists them, with a help that a previous build's file may remain (E0767). Two calls with one pattern share the file.
- **`routes.addFile(path, file, contentType = null, immutable = false)`** in `@skate.http` serves an embedded file from a `Routes` table: `Routes.create(Context).addFile('/css/site.css', stylesheet)`. It answers `GET` and `HEAD` (any other method gets `MethodNotAllowed`, with `Allow: GET, HEAD`) at **exactly `path`**: a parameter, wildcard or group is refused (E0694), and the route joins the table's conflict check as a `GET` route. **A path computed from an embedded file is fixed too**: a text template whose every hole is a file's `name` or `path`, `` addFile(`/{css.name}`, css) ``, is folded when the program is checked, so the route is checked for conflicts and listed by `skate routes` as `/app.3f9a1c.css`, through groups alike. **The content type comes from the file's extension**, from a short table (`css`, `js`, `html`, `json`, `svg`, `png`, `woff2` and the rest a site's pages link to; `skate explain E0693` lists all 25), compared whatever its capitals, with `charset=utf-8` on the `text/` types; **an extension not in it, with no `contentType`, is an error, never a guess** (E0693 when `skate check` can trace the file to its `embedFile`, a panic when the table is built otherwise). Every response carries **an `ETag`** (the first 16 bytes of the file's `hash`, in hexadecimal and quotes, so every server and every build of the same bytes agrees), and **`Cache-Control: no-cache`** (the browser keeps a copy and asks each time), or with **`immutable = true`**, `Cache-Control: public, max-age=31536000, immutable` (the browser keeps it a year without asking, for a file whose name changes with its contents; said in the call, never guessed from the name), beside the `X-Content-Type-Options: nosniff` every response has; a request whose `If-None-Match` names the tag (or `W/` it, or `*`) gets **`304 Not Modified`** with the same headers and no body. No `Last-Modified` (an embedded file has no honest date), no ranges: a request for part of the file gets all of it. A handler that wants other headers on a file writes them itself with `response.setBody(file.contents, type)`.
- **Whatever is embedded ships with the program**, in the clear: embed only what you'd publish. Embedding needs no capability, since a package can only embed files from its own folder, which its hash pins.
- **A changed file is picked up when the program is next compiled**: under the development profile the server watches embedded files with the code and rebuilds when one changes, and **watches a pattern, not the file it last matched**, so a new build's file is picked up with no restart (§12, *Development mode*); in production, reload or restart the server after editing one, as after editing code.
- **(later):** a `.sk8r` that leaves out an embedded file no code can reach.

### Translated messages

A site's text in each language lives in **message catalogs**, `.mf2` files beside the code: one per language and group of messages (`i18n/pages.en.mf2`, `i18n/pages.fr.mf2`). Each is a **W3C Message Resources** file, whose grammar Skate pins (`resource.abnf` of `github.com/w3c/message-resources`, commit `8ad2f591`, 2026-10-20), and each message is written in **Unicode MessageFormat 2** (MF2):

```text
# The guestbook's pages, in English.
@locale en
---

# Greets a visitor who has signed before.
welcomeBack = Welcome back, {$name}!

[entry]
count =
  .input {$count :integer}
  .match $count
  one {{{$count} entry so far.}}
  *   {{{$count} entries so far.}}
```

- **The head** holds comments about the whole file, then its metadata, then a `---` line. **`@locale` is required** and names the file's language as a BCP 47 tag (E0741 when it's missing, when the metadata doesn't lead straight to `---`, when a message stands above it, or for a second `---`).
- **Below it, each line is a message, a section header, a comment, metadata or empty** (E0740 otherwise). A message is `key = text`, with no quotes: apostrophes need nothing. **A message continues on indented lines**, each trimmed, with empty lines at its start and end left out, so a `.match` reads one variant per line; `\ ` keeps a space at a line's start or end, `\n`, `\t` and `é` name characters, and a `\` before a line break joins the lines. MF2's own escapes (`\{`, `\}`, `\|`, `\\`) pass through as written. **`[section]` headers** put their path before each key below them, up to the next header (`[entry]` then `count` is `entry.count`); sections don't nest, so each header writes its full path, and a key may have dots of its own (`entry.count = …`). The same key twice in a file is refused (E0744).
- **A `#` comment directly above a message is that message's note** for whoever translates it; an empty line between them detaches it. Metadata (`@name value`) attaches to the message or section right below it.
- **Each message must be valid MF2** (E0742 for its syntax, E0743 for its rules about declarations and variants), with the error pointed at the place in the `.mf2` file. Which MF2 functions a catalog may use, and what each message takes in code, are `@skate.i18n`'s to check.
- **The parser keeps every comment and blank line**, so a catalog read by a tool and written back is the same file, byte for byte.

**`@skate.i18n`'s `Translator` reads the catalogs into the program**, as typed messages:

<!-- fragment: reads catalogs from a project's folder, which a lone file doesn't have -->
```sk8
import @skate.html [html, Html];
import @skate.i18n [Translator];

constant translator = Translator.create('en', ['en', 'fr'], { gsw: 'de' }).addMessages('i18n/pages');

constant greet = (request: Request, name: string, count: integer): Html => {
    constant t = translator.matchLocale(header = request.headers.get('accept-language'));
    return html`<p lang="{t.locale}">{t.welcomeBack.fill({ name })} {t.entry.count.fill({ count })}</p>
<p>{t.rules.fill({ link: html`<a href="/rules">{$content}</a>` })}</p>`;
};
```

- **`Translator.create(default, complete, fallback = {})`** starts a translator: `complete` lists the languages whose catalogs must hold every message, and `default`, one of them (E0754), is the language an unmatched visitor gets and whose text fills any gap. `complete` lists languages, and scripts where a language has two (`zh-Hans`, `zh-Hant`), never regions (E0755): a regional catalog is served when its file is there. **`addMessages(prefix)`** adds the catalogs whose names start with the prefix, `i18n/pages` reading every `i18n/pages.<locale>.mf2` from the folder holding `skate.toml` (E0757 when there are none); each file's `@locale` must be the one its name ends with (E0749). The catalogs are read when the program is compiled and built into it, and `skate serve` watches them in development, so the languages and the prefix are written out in the calls, and the chain is built once, as a top-level constant (E0756 otherwise).
- **Every catalog `addMessages` finds is served.** One whose language isn't in `complete` is **partial**: it may lack messages, but can't add one (E0752) or use a placeholder code doesn't fill (E0751). A message it lacks comes from, in order, the same language's catalog without the region (`fr-CA`, then `fr`), its `fallback` entry's language, then `default`.
- **`translator.matchLocale(header = null, preferred = null)` gives a bound translator**: the messages in one language, as fields, and **`t.locale`**, the locale it reads, for `<html lang="{t.locale}">`. `preferred` (a choice the visitor made, from a setting or the URL) comes first, then each language of `header`, an `Accept-Language`, best quality first, then `default`; it never fails. A tag is matched as RFC 4647's lookup with likely subtags, never across scripts: `zh-TW` is Traditional Chinese, so it finds `zh-Hant`; `fr-BE` finds `fr`; `sr-Latn` doesn't get a Cyrillic `sr`. **`fallback`** names, as a record (`{ gsw: 'de', 'de-CH': 'fr' }`), the language to serve for one a tag's shape can't reach, for a visitor and for a partial catalog's gaps alike; chains end at `default`. A circle (E0758) and a language that isn't served (E0759) are refused, and an entry that changes nothing is a warning (L0018).
- **Each message is a field, by its key**: a section and dotted keys are nested fields (`[entry]` then `count` is `t.entry.count`), and **a hyphen in a key is dropped and the letter after it made a capital** (`greeting-casual` is `t.greetingCasual`), the one place Skate maps a name, so a catalog written for another tool works. A key that can't become a name (a part starting with a digit, a character a name can't hold, an escape, a stray hyphen; a key may use letters from any script, composed like any name) is refused with a rename (E0746), and so are two keys read by one name, or a message where another's section is, naming both (E0747), and a top-level message called `locale` (E0748). Groups share one namespace: the same key from two prefixes is E0747 too. **Code that takes a bound translator names the messages it uses as a record**: `(t: { title: string, entry: { count: Text<{ count: integer }> } })`, which the whole translator fits.
- **A message is a template**, the kind of value a template literal is: `t.welcomeBack` is a `Text<{ name: string }>`, filled with `fill` as any template is, and a message with no placeholders is a `string`, used as it is (`{t.title}`). **What a placeholder takes is written in the catalog**: `{$name}` (or `:string`) takes a `string`, `{$count :integer}` an `integer`, and `{$price :number}` a `decimal` (an `integer` is converted at the call, `decimal(count)`). The same placeholder written as two kinds is refused, pointing at both (E0750). Other functions (`:date`, `:currency`), options and `.local` are refused (E0745); dates wait for time zones, and are passed in as text the app has formatted.
- **The complete catalogs define the messages together**: each must hold every key the others have (E0753), and a message's type is the placeholders they take together, so a language that needs one more fact makes every `fill` give it. A placeholder only some complete catalogs' message takes is a warning (L0015), which `# allow L0015: why` above the message acknowledges.
- **A number is written as the message's language writes it**, every digit kept: `1,234` in English, `1 234` in French, `1.234,50` in German (ICU4X's CLDR data). **A placeholder is isolated from the text around it** as MessageFormat does by default: text between U+2068 FIRST STRONG ISOLATE and U+2069 POP DIRECTIONAL ISOLATE, a number in a right-to-left message between U+2066 and U+2069, so a name in Arabic can't reorder an English sentence. A filled message may so hold characters a reader can't see, and its `length` and `==` against typed text differ: compare it with another filled message, or write the escapes, `'Welcome back, \u{2068}Ada\u{2069}!'`. `assertEqual`, rendered values and the log show them as escapes.
- **A message chooses between variants with `.match`**, on a number's plural category or on a string. `.input {$count :integer}` then `.match $count` chooses by the language's CLDR plural rules (`one`, `few`, `many`, `other`, …), and a key that is a number (`0 {{No entries yet.}}`) matches that number exactly, before any category; a `decimal`'s places count, as CLDR says (`1` is `one` in English, `1.0` is `other`). A `:string` selector matches its key exactly, and `*` matches anything. **`fill` may give a selecting message some of its placeholders**: each is filled in every variant, and the variant is chosen once every selector has a value, so a message behaves as any template wherever it's passed. A plural message without a variant for a category its language needs is a warning (L0017, Polish `few`); a category no count below a million reaches (French `many`) isn't needed. Template literals don't select **(later)**.
- **Markup marks words of a message for the code to wrap**: `rules = Read {#link}the rules{/link} first.` makes `t.rules` an `Html` template whose `link` placeholder is an `Html<{ content: Html }>`, filled with the tag around `{$content}`: `` t.rules.fill({ link: html`<a href="/rules">{$content}</a>` }) ``. The catalog says where the element is and the code what it is, so a translation can never write HTML, and the message's words are escaped as text. `{$content}` must be the template's only placeholder, in element text (E0760); markup that wraps nothing, isn't closed, crosses another or has options is refused (E0745).
- **A gap is loud unless a choice fills it.** A message a partial catalog lacks is a warning (L0016) whose help gives the line to add with the default's text, unless the language's region's catalog or its `fallback` entry fills it (`{ it: 'es' }`, or `{ it: 'en' }` to accept the default); `# allow L0016 key: why` in the catalog acknowledges one. **A language served with gaps that fall to `default` is announced when the program starts** (`skate serve`, `skate run`), with its coverage and what to do, and `skate check app.sk8r` lists it:

  ```text
  warning Italian is served with only 10% of its messages translated
    90 of 100 messages in i18n/buttons.it.mf2 are missing, so Italian visitors
    see them in English (the default) instead.
    To fix it, do one of:
      - translate the missing messages (`skate check --translations --locale it`
        lists them with the English text);
      - if another language should fill the gaps, name it: fallback = { it: 'es' };
      - if English is acceptable here, say so: fallback = { it: 'en' };
      - if Italian isn't ready to be served, move i18n/buttons.it.mf2 out of the
        folder addMessages reads.
  ```

  A file's presence serves it, so a language that mustn't be shown yet stays outside the folder `addMessages` reads. Whether a translation still matches changed wording is the translation workflow's business: change the key when the meaning changes, so the old entry shows as unused and the new one as missing.
- **In an editor**, hover on `t.welcomeBack` shows the default catalog's text and translator's note, then where else the message stands (`Also in fr; missing in it`), and go-to-definition lands on its key in the `.mf2` file.
- **`skate check --translations[=missing|all] [--locale <tag>]… [--match <pattern>]… [prefix…]`** reports a program's translations, for translators and project leads, on standard output beside the check (whose exit status it keeps). **`missing`**, the default, lists each partial language's missing messages, by group, each with the locale it falls back to and the default's text:

  ```text
  pl (Polish): 2 of 4 messages missing
    i18n/pages
      welcome    ← en  Welcome, {$name}!
      signed-in  ← en  You're signed in, {$name}.
  ```

  **`all`** lists every message of each `--locale`, its own wording or an arrow to where it comes from (`← fr`), and two or more locales side by side, so French and Canadian French compare at a glance. `--locale` may be repeated (by default, every partial language for `missing` and every served one for `all`); **`--match`** narrows to keys as the `.mf2` file writes them, `*` matching any characters, dots too (`button*` and `button.*` both select the `button` section); and a word that names no file or folder is a prefix (`i18n/pages`), choosing its group (by default, every group `addMessages` names). A pattern that matches nothing, a locale that isn't served and a prefix the program doesn't name are each said so. With `--format json`, the report is the document's `translations` object, each message with the file and line its text comes from.

## 13. Concurrency (later)

**No async functions.** I/O goes through handles, and the runtime behind a handle decides whether waiting blocks a thread or yields to a scheduler, so the same libraries serve both modes. Concurrency comes from standard functions that return ordinary values, `parallel([…])` and `race([…])`, whose group owns timeouts and cancellation. **None of this exists**, and the names are provisional: a request runs on one VM, so nothing here can run Skate code simultaneously — what such functions could deliver is overlapped *waiting*, which is `Promise.all`'s semantics rather than parallelism. What may be passed in (handle operations the runtime can issue, or arbitrary functions, which would need a VM each) is undecided, and it decides whether `parallel` can be an honest name.

## 14. Tests

<!-- fragment: calls a function the surrounding prose introduces -->
```sk8
import @skate.test [describe, test, assertEqual];

describe('users', () => {
    test('normalizes email', () => {
        assertEqual(normalizeEmail(' Ann@Example.com '), 'ann@example.com');
    });
});
```

Test files end in `.test.sk8`. Their top level may contain calls as well as declarations, and runs top to bottom. **`skate test`** runs every test file of a project, each `test(…)` under its own time and memory limits. It loads the test files, the entrypoint and what they reach by import, so a test can import a file the app doesn't; a file none of them reaches isn't loaded, and `skate check` reports its errors. A failed assertion panics and fails that test (the others still run), and the report shows its trace; `assert(condition)` fails when the condition is `false`, and says only that; to see what the values were, use `assertEqual(actual, expected)`, which shows both and, for records, the fields that differ. `assert` doesn't look inside its condition: evaluating it anywhere else would behave the same.

A test calls the app's functions the way the server does, with a context of its own: `app.onRequest(mine, request, createResponse())` and `app.onStart(mine)`, with **`Request.create(method, path)`** from `@skate.http` and **`createResponse()`** from `@skate.test`: `Request.create('GET', '/users?page=2')` takes the path apart as the server does (a `query`, headers and a body are optional parameters), and `createResponse()` is the seed response with the server's defaults. `onRequest` returns its response, so the test reads it directly: `assertEqual(app.onRequest(app.context, Request.create('GET', '/'), createResponse()).status, 200);`.

**`readLog()`** from `@skate.test` gives what the code has logged so far, oldest first, as `LogEntry` records (`level`, and `message` as written): `assertEqual(readLog().map((e) => e.message), ['read 3 entries'])`. A test reads its log there rather than through a logger it passes in, since a logger that kept entries would need state Skate programs don't have; a `Log` that does nothing is easy to write if a test wants silence. Under `skate test`, each test's entries are kept, every level whatever `skate.toml` says, and a failing test's report shows them under its failure (`--format=json` lists them per test); a passing test's stay out of the way.

A test builds what it needs: there's no test context handed to it. For a database, `Database.configure('sqlite::memory:')` gives each test a fresh, private one, and shared setup (the schema, a context for calling handlers) lives in ordinary helper functions.

**Each test runs with a fresh temporary folder as its working directory**, from the system's call for a unique one, so tests running side by side never share it. A relative path it opens, and every relative `[files]` entry, starts there rather than at the profile's `workingDirectory`, so a test makes the files it needs (`FileWriter.open('a.txt', 'create')`, a SQLite file) and nothing leaks between tests or into the project: two tests writing `a.txt` each see only their own. **It holds the layout a deployment has: every folder `[files]` lists (ending in `/`, `uploads/`, nested ones too) is there, empty**, and nothing else. The folder is made when the test first resolves a path, and removed when it ends, unless the test failed: then it's kept as the test left it, and the report shows where (`its files: /tmp/skate-test-…`, and `folder` in `--format json`).

**A test declares the files its world starts with**, and the runner puts them in the folder before the body runs, as a deployment puts files in place: `test('makes a thumbnail', files = Map({ 'photos/cat.png': embedFile('test/fixtures/cat.png') }), () => { … })`. That's how a test gets a file the program may only read (`[files] read`), which the program can't make. **Nothing the program can call gets round `[files]`**: the body and everything it calls run under the grants as they are, so code that writes into a read-only folder is refused in a test exactly as in production. A declared path must be relative, inside the folder (no `..`, no `/` at either end) and one `[files]` lets the code under test open; otherwise the test fails before its body runs, saying which rule and what to write.

## 15. Scripts

A **script** is an ordinary `.sk8` file that exports `main`, which **`skate run`** runs once: migrations, scheduled jobs, admin commands, the jobs PHP's command line does.

```sk8
#!/usr/bin/env skate-run
import @skate.io [print];

/// Counts down from `start`, `step` at a time.
///
/// With `quiet`, prints only the last number.
export constant main = (start: integer, step: integer = 1, quiet: boolean = false): void => {
    mutable left = start;
    while (left > 0) {
        if (quiet == false) {
            print(`{left}`);
        }
        left -= step;
    }
    print('done');
};
```

- **A script is a file that exports `main`**, and its top level holds declarations only, as every file but a test's does: importing a script runs nothing, so a test imports it and calls `main` with values. `skate run` compiles the file and what it imports, reads the command line against `main`'s parameters, computes the top-level constants, then calls `main`. **Everything is compiled and every argument read before anything runs.** No new extension: `.sk8`.
- **`main`'s parameters are the command line.** A parameter without a default is **positional**, in order; one with a default is an **option**, `--name value` or `--name=value`, and left out takes its default (computed when the script runs, from the parameters before it, as a call computes it). A `boolean` is a flag (`--quiet`; `--quiet=false` too); an array repeats (`--tag a --tag b`); a last `string[]` with no default takes the words left over; `--` ends the options. **An option is spelt as the parameter is**, `--dryRun`: `--dry-run` is refused, naming `--dryRun`. No short options, bundling or abbreviations. Options before the script are `skate run`'s, everything after it the script's.
- **A parameter's type is one a form field takes**, read by the same decoder: `string`, the integer types, `float`, `decimal`, `boolean`, a union of literals (`'list' | 'remove'`, which makes subcommands), `Timestamp`, any of them `| null`, or a list of one of them. Anything else is refused (E0736), when a script's file is checked (one declared under `[scripts]` or starting with `#!`) and by `skate run` for the file it's given, and so are a `Secret` (arguments show in `ps` and the shell's history: read it from the environment instead) and a parameter named `help`.
- **`skate run <script> --help`** prints the usage, built from the signature and `main`'s `///` comment, and runs nothing, not even the top-level constants. **A command line that doesn't fit `main`** (a missing argument, an unknown option, a word that isn't its parameter's type) is refused with what's wrong, the usage line and "Nothing was run.", exit status 2.
- **`skate run <script> [arguments…]` names the script by its form, never by what's on disk:** a path when it contains `/` or ends in `.sk8`, relative to the shell's directory, and otherwise a name from `[scripts]` in `skate.toml`, looked up from the shell's directory upward. **The project is the nearest `skate.toml` above the script's file**, which must be under its source folder; a file with no `skate.toml` above it runs on its own, a program of one file under the built-in profiles, with no grants (it can open no file and connect nowhere). A test file is `skate test`'s, and is refused.
- **`[scripts.<name>] entrypoint = 'scripts/prune.sk8'`** declares a script (relative to `[project] source`; a name holds no `.` or `/`). Declaring one is optional, and gives it three things: a short name, `skate run prune …`; **grants of its own**, `[scripts.<name>.files] read`/`write` and `[scripts.<name>.network] destinations`, added to the program's for that script only; and **a place in the build**: the entrypoint and every declared script are the roots of a `.sk8r` (§12, `skate build`). **A script that isn't declared still runs from a checkout**, by its path, with the program's grants, and isn't built. `skate check` reports a declared script whose file isn't there (E0737) or exports no `main` (E0738). Where scripts live is a convention: anywhere under the source root, `src/scripts/` by habit.
- **Against a build, by name only: `skate run app.sk8r prune`**, under the `skate.toml` built into it and its profiles, with relative paths from the folder holding the `.sk8r` unless the profile's `workingDirectory` says otherwise. **`skate check app.sk8r`** lists the scripts it holds, each with its usage line (`scripts` in the JSON).
- **`main` returns `void`, or `Result<void, Error>`** when it can fail; ending without a `return` is success. A script's `main` that returns anything else is refused (E0739), for a file declared under `[scripts]`, one starting with `#!`, or the one given to `skate run`. There's no `exit()`: a script ends by returning from `main`.
- **Exit status: 0** when `main` succeeds; **1** when the script didn't compile, a top-level value failed, `main` returned a failure, or the run panicked or met its memory limit; **2** when the command line was wrong and nothing ran; and **by the signal** for SIGINT and SIGTERM (130 and 143 to a shell). With `--format json`, a failure is written as a JSON document on standard error, with `"stage": "check" | "load" | "run"`, so a deploy script can tell whether anything ran.
- **A script logs in the server's format, with one reference per run**, made as the run starts and written on every entry, the runtime's included, at the profile's `log.minimum_level`. **The failure report is an `error` entry**, always in full under every profile (its reader is the operator, not a visitor): the failure, the path it passed through (`failed at …`, `passed on at …`) and a help line, each on a line carrying the entry's prefix; a panic's entry adds its stack. **Standard output is flushed before the report**, so what the script printed comes first. `log` writes to standard error, as in the server: results go to standard output and everything else to standard error, so `skate run export > rows.csv` writes only the rows.
- **The working directory is the profile's `workingDirectory`**, as for `skate serve` and `skate test`: a migration opens the database the server opens, wherever it's started from. The shell's directory resolves only the script's path on the command line, so a relative path given as an argument is read from the working directory.
- **`--profile <name>`, `production` by default**; the profile's parameters, the environment, `[files]` and `[network]` apply as for `skate serve`, nothing relaxed. **There's no time limit** (a migration stopped half-way is worse than a slow one: use `timeout 10m skate run …`, or Ctrl-C); the profile's `limits.memory` applies to the run, and its message names the setting, and `limits.shared` to the top-level values. Limits of a script's own are **(later)**.
- **SIGINT or SIGTERM stops the run at its next step**, as a time limit stops a request: its connections are released, a transaction left open is rolled back, standard output is flushed, one `interrupted` line is logged, and the process ends by that signal. A second signal ends it at once. **`defer` doesn't run on such a stop**, as on a panic: the rollback is what keeps the data safe.
- **A timer set or a channel subscribed to during a run is dropped when it ends**, and logged: a script ends when `main` returns, and nothing waits for them (`1 timer that hadn't fired was dropped (reminder:17)`). If it ends, it's a script; if it waits, it's `skate serve` on an `Application`.
- **The app's handles come by import**, `import index [app];` then `app.context.db`, which computes the entrypoint's top-level constants (handles connect only when used) and never calls `onStart` or `onRequest`. The streams come from `@skate.io`, below.
- **`skate run -d <script> [arguments…]` runs a script in the background**, with `skate serve -d`'s machinery: it leaves the terminal, and **returns once the script is ready**, compiled, its arguments read and its top-level values computed, with `main` about to be called, saying `started backfill in the background: process 48213, logging to /var/log/guestbook/backfill.log`. Anything that fails before then (a bad argument, a top-level value that stops) is reported in the terminal, and nothing is left running. **Where its files go:** a declared script may name them in its table, `[scripts.backfill.daemon] logFile = 'backfill.log'` and `pidFile = 'backfill.pid'`, relative to the profile's `workingDirectory`; otherwise **`--log <file>`** (required with `-d`) and **`--pid-file <file>`** (optional) name them, from the shell's directory. **One source for each file:** a flag for a file the table names is refused, naming the table's line, and `--log` or `--pid-file` without `-d` is refused too. A `pidFile` is held locked while the script runs, so a second launch is refused, naming the first's process id (a launch per set of arguments names its own files with the flags), and removed when it ends. Standard output and error both go to the log, which starts with a line saying the script started and **ends with how it ended**: `src/scripts/backfill.sk8 ended: ok after 14m 02s`, or the failure's entry. SIGUSR1 opens the log file again, after it was rotated away. **There's no `stop`, `status`, `reload` or rotation for a script**: stop one with `kill` (SIGTERM stops it at its next step, as above), and leave scheduling and restarts to systemd or cron. **If it ends, it's `skate run`; if it waits, it's `skate serve`**: a worker that waits for work for ever is an `Application` with no `onRequest`. A systemd unit for a nightly job, with a timer of the same name to start it:

  ```
  [Unit]
  Description=Guestbook backfill

  [Service]
  Type=oneshot
  User=guestbook
  WorkingDirectory=/srv/guestbook
  ExecStart=/usr/local/bin/skate run /srv/guestbook/guestbook.sk8r backfill --batch 500
  ```

- **`#!` as a file's first two bytes starts a comment to the end of the line**, read by the system and not by Skate, so an executable file runs as `./prune.sk8 …`. Nothing may come before it, not even a byte-order mark; a `//!` file comment follows it, and `#` anywhere else is still refused (E0013). **A file starting with `#!` exports `main`** (E0024 otherwise). The line is `#!/usr/bin/env skate-run`: `skate-run` is the program `skate run` runs, installed beside `skate`. A shebang run uses `production`; another profile is written joined, `#!/usr/local/bin/skate-run --profile=development`.

### Standard output and error

**`@skate.io`** has the process's standard output and standard error, as **`stdout`** and **`stderr`**, and **`print`**: `import @skate.io [print, stdout, stderr];`.

- **`print(text)` writes `text` and a newline to standard output**, with nothing to check: it returns `void`, and takes a `string` only, so `print(count)` is an error whose fix is `` print(`{count}`) ``.
- **`stdout` and `stderr` are `Writer`s:** `write(data: bytes)`, `writeLine(text)` and `flush()`, each returning a `Result<void, WriteError>` that says how the write went. **`Writer` is a requirement** (§5) a program's own type can meet by providing `write` and `flush`; `writeLine` comes with it. A function that takes a `Writer` writes to standard output, standard error or a type of the program's own alike.
- **Standard output is line-buffered and standard error isn't buffered**, everywhere, with no look at whether either is a terminal: a write appears once its line is whole (or on `flush`, or as the run ends), in the order it was written. A line written to either is never split by a log entry, which is written a whole entry at a time under the same lock.
- **A reader that has gone** (`skate run export | head`) **stops the run quietly**, with no report, and the process ends as by SIGPIPE, as command-line tools do: through `print` or `stdout.write`, it's never a failure the script has to handle. Any other failed write (a full disk behind a redirect) is a `WriteError`, and from `print`, a panic.
- **In the server** they work too, beside the log rather than in it: `print` is for debugging, and `log` is what an operator reads.
- `stdin`, an in-memory buffer and the adapters over a reader or writer are **(later)**; files are below.

### Files

**`@skate.io`** opens, reads, writes and removes files: `import @skate.io [FileReader, FileWriter, File];`. Saving an upload under a name the app makes, and reading it back:

<!-- fragment: `picture` comes from the surrounding handler, and the function returns a `Result` -->
```sk8
// Never the name the visitor's browser sent: a random one, which
// `'create'` refuses to write over.
constant id = bytes.generateRandom(16).toHex();
constant file = try FileWriter.open(`uploads/{id}`, 'create');
defer file.close();
try file.write(picture);
try file.flush();

constant stored = try (try FileReader.open(`uploads/{id}`)).readAll();
```

- **Every path goes through `[files]`** (§12): `FileReader.open` needs the file under `read` or `write`, `FileWriter.open` and `File.remove` under `write`. A path that isn't listed fails with an `OpenError` (or a `RemoveError`) whose reason is the line to add, naming the profile when another profile lists it; a `..` part, and a symbolic link leading out of the entry that allowed the path, are refused the same way. A relative path starts at the profile's `workingDirectory`, and under `skate test` at the test's own folder (§14). A path written in the code is checked by `skate check` (E0719).
- **`FileWriter.open(path, mode)` says what happens to a file that's already there**, and has no default. Each mode is safe when runs (two requests, a request and a script) race for one file:
  - **`'create'`** refuses it: the `OpenError` says it already exists. The check and the making are one step for the operating system (`O_EXCL`), so of two runs making one name exactly one wins, and the other can choose another name.
  - **`'replace'`** writes a hidden file beside it and **renames that over it when the writer is closed**, or when the run ends. The rename is atomic, so a reader sees the old file or the whole new one, never part; of two runs replacing one file, the file ends as exactly one's; and **a run that panics leaves the old file, and no hidden file**. Until the writer is closed, reading the path gives the old file, in the same run too. (`'truncate'` was its old name, and the fix says so.)
  - **`'append'`** writes after what it holds, **handing each `write` to the operating system whole**, at once and held back across none, so a `writeLine` stays a whole line when runs append to one log; the order between runs is the scheduler's.

  Each makes the file when there's none, readable and writable by its owner only; the folder it goes in must exist.
- **Files are bytes**, as a body is: `write(data: bytes)`, and a `FileWriter` is a **`Writer`**, so `writeLine(text)` works too. A writer holds back up to 8 KiB, except under `'append'`; **`flush()`** writes it out and says whether that worked, as a `WriteError`.
- **A `FileReader` is a `LineReader`**, a requirement that extends **`Reader`**. `read(limit)` gives up to `limit` bytes, or `null` at the end (a `limit` below 1 panics); **`readAll()`**, which every `Reader` has, gives everything left as `bytes`; **`readLine()`** gives the next line as text without its `\n` or `\r\n`, or `null` at the end, and the last line needs no ending. A line that isn't UTF-8 is a `ReadError` naming the byte it's at (`it isn't UTF-8 at byte 1024`), and the next call goes on after it; a line over 1 MiB is a `ReadError` too.
- **`close()` releases a file and can't fail**, so it's deferred: `defer file.close();`, and `try file.flush();` reports the last write's failure (one met by `close` anyway is logged, and a `'replace'` it couldn't finish leaves the old file). Closing again does nothing; reading or writing after `close` panics, naming where it was closed. A file left open is closed when the run (the request, the test, the script) ends, and what its writer held back is written and a `'replace'` put in place, unless the run panicked.
- **A file belongs to the run that opened it**, so a top-level constant can't hold one; `file.path` is the path as the program wrote it.
- **`File.remove(path)`** removes a file, and is a `RemoveError` for one that isn't there or for a folder. A symbolic link is removed itself, never what it points at.
- **Opening a file, or removing one, needs the `files` capability** in a package (§7); reading or writing one the app opened needs nothing.
- Making folders, listing them, renaming, permissions other than the owner's, and reading a whole file in one call are **(later)**.

## 16. Tooling and diagnostics

- **`skate check` runs four stages: validate, lint, fix and format.** It changes nothing unless given **`--write`**, which applies the safe fixes and formats the files, then reports what's left; **`--no-lint`**, **`--no-fix`** and **`--no-format`** turn a stage off. Errors are always reported. A run fails on errors and warnings, not on notices. The formatter has no settings, and a fix is applied only when it can't change what the code means (removing an unused import is one). The one exception is moving a project to the running Skate (E0717), since nothing else lets it run; `--write` says so by name rather than counting it among the fixes.
- **Validate asks "is this valid Skate?"; lint asks "is it good Skate?"** Lints run on a project with no errors and report warnings about valid code that's probably wrong: unused imports, locals and private declarations (a local is any name a declaration, a destructuring or an `is` or `match` binding gives, never a parameter, which belongs to a signature the caller often decides); a pure call's value thrown away (`name.trim();`); `?? fail`, `?? continue` or `?? break` treating several kinds of failure alike; a `match` arm that can never match; changes to a loop's copy that are lost; `[ ]` on entries that can be `null`; a doc comment's link that names nothing; a function that calls itself on every path, so it can never return (`total = (items) => total(items) + 1`, or a property reading `self.` and its own name). Notices are hints, such as `${` in a template, which is valid text (`$19.99`) but often a JavaScript habit. The editors show both. There's no configuration file.
- **A warning is allowed where it's intended with a comment naming its code and why:** `// allow L0002: kept for the next release`, on the line before or at the end of the line. An `allow` without a reason, or that allows nothing, is itself a warning.
- **Diagnostic levels and codes:** **error** (`E…`; the build fails), **warning** (`L…`, from the linter) and **notice** (`N…`, a hint that never fails a build and needs no `allow`).
- **One mistake, one report.** A name that can't be resolved silences what depends on it: a misspelt import is one error, not one per use of its names. An unknown name or member used in several places is shown once, with a label at each place (`unknown name `Entry`, in 4 places`); the JSON output keeps one diagnostic per place, for editors. Other errors that read alike, such as two `break`s outside a loop, stay separate: each is its own mistake.
- Diagnostics have stable codes, labelled spans and suggested code, in human-readable and JSON form. `skate explain <code>` explains any code.

### Starting a project

**`skate init <directory>`** starts a web app, and **`skate init <directory> --kind library --name @acme.billing`** a library. The directory is required, `.` for the current one, and is created with any missing parents when it isn't there. A web app has no name (the directory is its name); a library's name can't be worked out from the directory, since it has a scope, so `--name` is required with `--kind library` and refused without it.

- **A web app** gets a `skate.toml` naming the running Skate under `[project] skate`, with comments pointing at `skate explain config` and saying the program opens no file and connects nowhere until `[files]` and `[network]` say so; it declares no profile, so both built-in ones apply. `src/index.sk8` follows the entrypoint flow (§12): an explicit `Context`, a `Routes` table with a whole page at `GET /` (`Page.create().addStylesheet('/site.css')`, finished with a title and a body, its hole escaped) and a JSON greeting at `GET /greetings/:name`, the stylesheet `assets/site.css` embedded with `embedFile` and served with `addFile`, and an `app` serving `respond`, which hands a failure to `response.answer`. `src/index.test.sk8` holds five tests that call the app's `onRequest` with a context of their own. `assets/site.css` is a small classless stylesheet (a system font, a narrow column, light and dark). A `README.md` gives the commands to run it, and a `.gitignore` keeps out what `skate build` writes. No database: the `Context` comment says where one goes.
- **A library** gets the same `skate.toml` with a `[package]` table (the name given, `version = '0.1.0'`, `exports = ['index']`), one exported function with its test, a `README.md` and a `.gitignore`. `skate serve` and `skate build` say a library has nothing to serve, rather than asking for an `app`.
- **What it writes works as it is:** `skate check` finds nothing in it, `skate test` passes, and a web app builds and serves its page, its JSON and its stylesheet.
- **It asks nothing, runs no other program (not `git`) and never replaces a file.** A `README.md` or `.gitignore` already there, as in a cloned repository, is left as it is and reported, with any `.gitignore` lines to add. Anything else in the directory is fine. It refuses, before writing anything, when the directory is already a project (E0730), holds a file it would write (E0731), is inside another project (E0732, until workspaces), or is a file (E0733), and when `--name` isn't a package name (E0734, suggesting one made from what was typed). A write that fails removes what the run created. There's no `--force`.
- **`--format json`** prints the shared document with a `project` object beside the diagnostics: the `directory`, its `kind` (`web` or `library`, with a library's `name`), the `skate` version, the `files` written and the ones `left`.

## Quick reference

### Keywords

| Keyword | Meaning |
|---|---|
| `constant`, `mutable` | Immutable and mutable bindings |
| `type` | Declares a type: a record, a union or an abstract type |
| `extends` | Inherits fields and requirements; also a generic constraint |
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
| `self`, `Self` | A `self` function's first parameter; in a type's requirements, the extending type |
| `property` | Declares a computed member of a type without a record body: `property length = (self: bytes): integer => …` |
| `getter` | A computed member in a record type's body; with no function, a required getter |
| `setter` | **(later)** Runs when a member is assigned: a gate under a stored field, a computed write under a getter |

`panic`, `ok` and `failure` are built-in functions, not keywords. `sql` and `html` are ordinary imported names.

### Operators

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
| `\|` | Union of types; alternatives in a `match` arm |
| `$Name` | Type variable; `{$name}` is a template placeholder |
| `@name` | Hook; at the start of an import path, a package namespace (`@skate.http`) |

## Status

**Provisional** (may change once real Skate code exists): errors as values; `try` for passing failures on; `fail`; `else if`; `string` as `Text<{}>`; what a hole does depending on its value's type; fractional literals defaulting to `decimal`; unions of a single primitive kind; operator hooks that can't fail; named arguments only on direct calls; automatic `Data`; no shadowing; nominal records with structural unions; the `tryMap` family; the concurrency model.

**Not designed yet:** hooks for types you don't own; stored data that no longer decodes after a reload; background jobs; compiled mode's memory model; calling native libraries. [`planned-features.md`](planned-features.md) lists what's planned and what's being considered.
