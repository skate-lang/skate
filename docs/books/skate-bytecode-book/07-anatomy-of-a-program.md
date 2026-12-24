## Anatomy of a program

Chapter 6 showed instructions referring to things outside themselves: `LoadConst` to a constant, `Call` to a function, `GetField` to a field. This chapter describes where those things are kept. A compiled Skate program is a single Rust value of type `Code`, defined in `crates/skate-bytecode/src/code.rs`. It holds every compiled function and a set of **tables**: lists that instructions refer to by position.

Part IV explains how each instruction uses these tables. This chapter gives only the overall structure: what each table holds, why it exists, and which operands point into it.

### Why tables

An instruction in Skate's bytecode is always 8 bytes. That is small, so a function's instructions are compact in memory. It is also fixed, so the VM can go from one instruction to the next without working out where the next one starts. Chapter 9 explains the encoding.

Eight bytes is too small for a string, a list of field names, or a description of a type. So an instruction carries a small number instead, an **index**, and the thing itself is stored once, in a table, at that position. `LoadConst r3, "tea"` doesn't contain the text `tea`: it contains a number, and the string is in the constant table at that number. The disassembler looks the number up and shows you the string.

Tables have a second benefit: each thing is stored once, however many instructions use it. A field name used in a hundred places is in the field table once.

Most of these indices have their own Rust type (`FunctionId`, `Tag`, `FieldId`, and so on), even though each is only a number. So the emitter, the verifier, and the VM can't use a field number where a function number belongs, because the Rust compiler reports the mistake.

### An example

The rest of the chapter refers to this program:

```skate
type Item = { name: string, price: decimal };

constant greeting = 'Total: ';

constant total = (items: Item[]): decimal => {
    mutable sum = 0.00;
    for (constant item in items) {
        sum += item.price;
    }
    return sum;
};

export constant main = (): string => {
    constant items = [Item({ name: 'tea', price: 2.50 }), Item({ name: 'cake', price: 3.25 })];
    return `{greeting}{total(items)}`;
};
```

Its bytecode, with the standard library's functions left out:

```text
global g2 greeting = index.greeting

fn index.total (src/index.sk8) params=1 captures=0 frame=7
    ; r0=items r1=sum r2=items r3=index r4=item
    0  LoadConst r1, 0.00d                  ; 6:19
    1  Move r2, r0                          ; 7:27
    2  LoadInt r3, 0                        ; 7:5
    3  ArrayLen r6, r2
    4  CmpS64 r5, r3, r6, >=
    5  JumpIfTrue r5, -> 12
    6  ArrayElement r4, r2, r3
    7  LoadInt r5, 1
    8  AddS64 r3, r3, r5
    9  GetField r5, r4, .price, #1          ; 8:16
   10  AddDec r1, r1, r5                    ; 8:9
   11  Jump -> 3
   12  Move r5, r1                          ; 10:12
   13  Return r5

fn index.main (src/index.sk8) params=0 captures=0 frame=7
    ; r0=items
    0  LoadConst r3, "tea"                  ; 15:22
    1  LoadConst r4, 2.50d                  ; 15:36
    2  MakeRecord r1, Item, r3              ; 15:14
    3  LoadConst r5, "cake"                 ; 16:22
    4  LoadConst r6, 3.25d                  ; 16:37
    5  MakeRecord r2, Item, r5              ; 16:14
    6  MakeArray r0, r1, 2                  ; 14:22
    7  LoadGlobal r2, g2 greeting           ; 18:14
    8  Move r5, r0                          ; 18:30
    9  Call r5, index.total                 ; 18:24
   10  Move r4, r5
   11  ToText r3, r4, decimal
   12  ConcatStr r1, r2, r3                 ; 18:12
   13  Return r1

fn index.greeting (src/index.sk8) params=0 captures=0 frame=1
    0  LoadConst r0, "Total: "              ; 3:21
    1  Return r0
```

Every name and value you can read in that listing (`"tea"`, `Item`, `.price`, `g2 greeting`, `index.total`, the line numbers) is the disassembler looking something up in a table. The instructions themselves hold only numbers.

### The whole program at a glance

| Table | Holds | Indexed by |
|---|---|---|
| `functions` | every compiled function | `FunctionId` (`Call`, `MakeClosure`) |
| `constants` | literal values too big for an instruction | `Konst`, within a function's section (`LoadConst`) |
| `layouts` | record types and shapes | `Tag` (`MakeRecord`, `IsTag`) |
| `fields` | field names | `FieldId` (`GetField`, `SetField`) |
| `natives` | functions written in Rust | `NativeId` (`CallNative`) |
| `sites` | trace sites: source locations for traces | `Site`, within a function's section (`MakeFailure`) |
| `requirements` | dispatch tables for required functions | `RequirementId` (`CallRequired`) |
| `hooks` | dispatch tables for type-variable hooks | `HookId` (`CallHook`) |
| `slots` | where HTML template values go | `SlotId` (`TemplateSlot`, `Escape`) |
| `globals` | top-level constants | `GlobalId` (`LoadGlobal`) |
| `files` | file names | a file number in locations |
| `errors` | the standard error types the VM raises | read by the VM directly |
| `std_types` | standard-library record types by name | read by natives |
| `test_files` | each test file's top-level function | read by `skate test` |

The sections below take them in turn.

### Functions

`functions` is the list of every function in the program: the project's own, the standard library's, the small functions that compute top-level constants, and each lambda. A `Call` names its target by `FunctionId`, which is the function's position in this list.

The standard library's functions come first, so a project's own functions are numbered after all of them. That is one reason the disassembler never prints a `FunctionId`: it prints the function's **symbol** instead, a name like `index.total` that says which file it is in and doesn't change when another function is added. If it printed numbers, adding one function to the standard library would change every `Call` in every listing.

Each function carries its own instructions and a description of itself: its parameters, captures, and frame size, the names of its registers, and a map from instructions back to source lines. Chapter 8 describes a function in full.

### Constants

The constant table holds values that don't fit in an instruction: strings, `decimal`s, `float`s, integers too big for `LoadInt`'s 32 bits, and descriptions of types for the natives that need them (`db.fetchOne(User, query)` has to know what a `User` is in order to decode a row into one).

In the listing, `"tea"`, `2.50d`, and `"Total: "` are all constants. The `d` marks a `decimal`, so you can tell it apart from a `float`.

The table is shared by the whole program, but each function only uses its own **section** of it. A `LoadConst` operand counts from the start of the running function's section, not from the start of the table. That keeps the operand small (16 bits are plenty for one function's constants), and it means a function's constant numbers don't depend on how many constants other functions have. Chapter 10 covers constants.

### Layouts and tags

A **layout** describes one record type: its name, its fields in order, the types of those fields, and the types it extends. `Item` gets a layout listing `name` and `price`. A record value at run time carries the number of its layout, called its **tag**, so the VM can always tell which type a record belongs to.

`MakeRecord r1, Item, r3` builds an `Item` record from the values in `r3` and `r4`, in the layout's field order. The instruction holds `Item`'s tag; the layout says there are two fields, so the VM knows to take two registers.

Anonymous record shapes, such as the `{ firstEven: integer, skipped: integer }` a function might return, get layouts too. In the table they come after every named type.

The tag is also how type tests work. `IsTag` asks whether a value's tag is a given type or one of the types extending it, and the VM finds the answer in the layout's list of ancestors (the type itself and everything it extends, directly or indirectly), without following a chain of parents. Chapter 23 covers records and type tests.

### Fields

Field names are stored once for the whole program, in the order the compiler first meets them, and an instruction refers to a field by its `FieldId`. Two record types that both have a `name` field share one entry.

`GetField r5, r4, .price, #1` reads the `price` field of the record in `r4`. The `#1` is a **hint**: where the field usually is in records of the type the checker expected (`price` is the second field of `Item`, position 1). The VM checks the hint against the record's actual layout. If the hint doesn't match, the VM looks up the field by name instead. That can happen when a value of a type extending `Item` is used where an `Item` was expected. The common case costs one comparison.

### Natives

A **native** is a function written in Rust rather than Skate: reading a file, querying a database, iterating over a map. The standard library declares them with `native`, and the VM is given a table of Rust implementations when it starts.

`Code::natives` lists the natives the program uses by name. The VM looks up each name in its table once, at the start, and `CallNative` then refers to a native by position. If a native is declared but missing from the VM's table, that isn't an error until something calls it. Then the run stops with a trap that names it. Chapter 25 covers calls, natives included.

### Trace sites

A **trace site** is a source location that something at run time needs to report, mainly for **error return traces**: when an operation fails, Skate records each function that passes the failure to its caller. So the report can show where the failure started and every place that passed it on. Chapter 27 explains them.

Like constants, trace sites are one table for the whole program with a section per function, and an operand counts from the start of the section.

### Dispatch tables: requirements and hooks

For most calls, the compiler knows which function to run. For two kinds it doesn't, because the function depends on the type of a value, which is only known at run time:

- A **requirement** is a function that every type of some family must provide. `Error`'s `message` is one: every error type has a `message`, but each has its own. Calling `message` on a value whose static type is just `Error` has to look at the value's actual type.
- A **hook** is an operation on values whose type is a type variable inside a generic function (comparing two values of type `$Item`, say).

For each, the emitter builds a **dispatch table**: a list of pairs, a tag and the function to call for values with that tag. `requirements` and `hooks` hold one table each per requirement or hook the program calls. `CallRequired` and `CallHook` name a table; the VM finds the receiver's tag in it and calls the function next to it. Chapter 26 covers dispatch.

### Slots

An HTML template has to escape each value it inserts according to where it goes: text between tags, a quoted attribute value, a URL attribute, and so on each have their own rules. A **slot** records one such position in a template. `TemplateSlot` and `Escape` name the slot, and the VM escapes the value for it. Chapter 29 covers templates.

(Another name for a register in some VMs is "slot". In this book, "slot" always means an HTML template slot.)

### Globals

A **global** is a top-level constant, like `greeting`. Its entry in `globals` records its name and its **initialiser**: the function that computes its value. In the listing, `global g2 greeting = index.greeting` says global number 2 is `greeting`, and the function `index.greeting` computes it. That function is two instructions long: it loads the string and returns it.

The first global in the listing is number 2 because globals 0 and 1 belong to the standard library. The disassembler shows only the project's own.

Every initialiser runs once, while the program is loading, and `LoadGlobal` then reads the stored value. An entry also records whether the constant's type is a `Result`. If it is, a failure is an ordinary value of the constant. If it isn't, a failure while computing it stops the program from loading. Chapter 31 covers globals.

### Files

Locations in the bytecode (the source map of each function, the trace sites) don't store file names. They store a number into `files`, the list of every file in the program. The disassembler prints `(src/index.sk8)` after a function's name from this table.

### Tables for the VM and the tools

The last three entries aren't referred to by any instruction.

- **`errors`** records the tags of the standard error types that the VM itself raises: `OutOfRange`, `MissingKey`, and `IndexOutOfRange`. When an instruction like `IndexGet` fails, the VM needs to make a value of the right type, and it finds the type's tag here. It also records the requirement for `Error`'s `message`, so that when a failure stops a run, the report can include the error's own message.
- **`std_types`** maps the names of some standard-library record types to their tags, for natives that make values of those types.
- **`test_files`** lists each test file and the function that runs its top level, for `skate test`.

### One program, many readers

Everything in `Code` is plain data: lists of strings, numbers, and small structures, with no pointers between them. Indices take the place of pointers. That has three consequences that later chapters rely on.

- **It is easy to check.** The verifier can confirm that every index in every instruction is in range for its table, once, before anything runs.
- **It can be shared.** Many worker threads can run the same `Code` at the same time; nothing in it changes while a program runs.
- **It could be written to disk.** Nothing in it depends on where it sits in memory. Serialising bytecode isn't built yet (chapter 37), but the format would allow it.

The next chapter looks at the biggest table, `functions`, entry by entry.
