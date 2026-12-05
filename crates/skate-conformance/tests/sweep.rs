//! The check-vs-run sweep: every guarded operation against every kind
//! of type, generated, asserting the **invariant** rather than a value.
//!
//! The invariant is `decisions.md`'s doctrine made machine-checked: a
//! program `skate check` accepts never fails to run with an internal
//! error. That oracle is free — "checks clean, then traps with *a
//! compiler bug*" is wrong unconditionally — which is what lets this
//! scale to a cross product instead of a hand-written table.
//!
//! Three defects fixed on 2026-11-01 are of exactly this shape: a
//! handle passed where `extends Data` is wanted, `==` through an
//! unconstrained type variable, and `items.sort(null)`. In each the
//! checker had a predicate meant to refuse something and the predicate
//! or its call site missed a kind of type.
//!
//! **Both axes are derived from the source**, not listed here, because a
//! list someone maintains by hand is the thing that goes stale:
//!
//! - the kinds of type come from `TypeKind` in `skate-semantics`;
//! - the guarded operations come from the checker's own refusal
//!   predicates, found by name in its source.
//!
//! Each needs a template below, or a waived line in
//! `corpus/features/sweep-waivers.txt` saying why it has none. Add a
//! `TypeKind` variant or a refusal predicate and this test fails until
//! one or the other is true — which is the whole point, and what a
//! hand-listed grid can't do.
//!
//! ## What each cell asserts
//!
//! 1. the generated program **parses**. A generator bug yields
//!    unparseable Skate, which looks exactly like a refusal, so the cell
//!    would pass and the hole would stay open.
//! 2. `skate check` **refuses it, or it runs without an internal trap**.
//!    Refusal is a pass: the sweep is not a judgement about which
//!    programs ought to be legal, only that an accepted one runs.
//! 3. **laundering** (O2): where an operation can also be reached
//!    through a generic function, a refusal of the direct form must be a
//!    refusal of the generic form too. A generic path that launders a
//!    refusal is how `==` came to compare closures by reference.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;

/// A kind of type, with something of that kind to operate on.
struct Value {
    /// The `TypeKind` variant this stands for.
    kind: &'static str,
    /// Declarations the type or expression needs.
    decls: &'static str,
    /// The type, as written in Skate.
    ty: &'static str,
    /// An expression of that type.
    expr: &'static str,
}

/// An operation the checker guards, with the predicate that guards it.
struct Operation {
    /// The refusal predicate in the checker's source.
    predicate: &'static str,
    name: &'static str,
    /// `{ty}` and `{expr}` are replaced with the value's. `{name}` is a
    /// declared name for the type, for the one position that needs one:
    /// a type passed as an *argument* is in expression position, where
    /// `<` is a comparison, so `Json.decode(Map<string, integer>, …)`
    /// cannot parse and `Json.decode(Target, …)` must be written. The
    /// alias is transparent, so what is under test doesn't change.
    body: &'static str,
    /// The same operation inside a generic function, for the laundering
    /// oracle: `{ty}` and `{expr}` again. Empty when the operation
    /// can't be reached generically.
    through_generic: &'static str,
    /// The metamorphic oracle (O3): the answer this operation must give
    /// **for every kind of value**, because it follows from a property
    /// rather than from what the value is. `main` returns a `string`
    /// here, so this is its text. Empty where the answer depends on the
    /// value and so has to be written by hand somewhere else.
    ///
    /// This is what catches a *wrong answer* rather than a crash. The
    /// other oracles ask whether a cell ran; two of the defects behind
    /// this sweep ran perfectly and answered wrongly.
    property: &'static str,
    /// The property in words, for the failure message.
    says: &'static str,
}

const VALUES: &[Value] = &[
    Value {
        kind: "Null",
        decls: "",
        ty: "null",
        expr: "null",
    },
    Value {
        kind: "Bool",
        decls: "",
        ty: "boolean",
        expr: "true",
    },
    Value {
        kind: "Int",
        decls: "",
        ty: "integer",
        expr: "1",
    },
    Value {
        kind: "Float",
        decls: "constant aFloat: float = 1.5;\n",
        ty: "float",
        expr: "aFloat",
    },
    Value {
        kind: "Decimal",
        decls: "",
        ty: "decimal",
        expr: "1.50",
    },
    Value {
        kind: "Bytes",
        decls: "",
        ty: "bytes",
        expr: "bytes('a')",
    },
    Value {
        kind: "Literal",
        decls: "",
        ty: "'a'",
        expr: "'a'",
    },
    Value {
        kind: "Text",
        decls: "",
        ty: "string",
        expr: "'text'",
    },
    Value {
        kind: "Html",
        decls: "import @skate.html [Html, html];\n",
        ty: "Html<{}>",
        expr: "html`<p>x</p>`",
    },
    Value {
        kind: "Xml",
        decls: "import @skate.xml [Xml, xml];\n",
        ty: "Xml<{}>",
        expr: "xml`<p>x</p>`",
    },
    Value {
        kind: "Sql",
        decls: "import @skate.sql [Sql, sql];\n",
        ty: "Sql",
        expr: "sql`SELECT 1`",
    },
    Value {
        kind: "Array",
        decls: "",
        ty: "integer[]",
        expr: "[1, 2]",
    },
    Value {
        kind: "Record",
        decls: "",
        ty: "{ id: integer }",
        expr: "{ id: 1 }",
    },
    // `Named` covers three cases the checker treats differently, and the
    // differences are where its defects have been: a plain record, a
    // handle whose values the runtime makes, and an opaque type that
    // hides what it holds. Each gets a row.
    Value {
        kind: "Named",
        decls: "type Rec = { id: integer };\n",
        ty: "Rec",
        expr: "Rec({ id: 1 })",
    },
    Value {
        kind: "Named",
        decls: "import @skate.http [Headers];\n",
        ty: "Headers",
        expr: "Headers({})",
    },
    Value {
        kind: "Named",
        decls: "import @skate.typing [opaque];\n\ntype Hidden = opaque(integer);\n",
        ty: "Hidden",
        expr: "Hidden(1)",
    },
    Value {
        kind: "Named",
        decls: "type WithFunction = { run: (x: integer) => integer };\n",
        ty: "WithFunction",
        expr: "WithFunction({ run: (x: integer): integer => x })",
    },
    // The reason the round trip is worth having: an instant is written
    // one way to JSON (RFC 3339) and another to SQLite (a space, six
    // digits or none), by two formatters that have to stay in step with
    // one reader. `Hidden` above is the opaque type with no codec;
    // this is the opaque type with one.
    //
    // **The microseconds are the witness and they are chosen, not
    // arbitrary.** `…_123_456` is not a whole millisecond, so a codec
    // that drops to millisecond precision changes it. The obvious
    // `…_500_000` was tried first and proved nothing: half a second
    // survives millisecond rounding exactly, so the property held while
    // the precision was gone. A property is only as strong as the value
    // it is given.
    Value {
        kind: "Named",
        decls: "import @skate.timestamp [Timestamp];\n",
        ty: "Timestamp",
        expr: "Timestamp.fromMicroseconds(1_767_268_800_123_456)",
    },
    // `integer | string` is not a legal union -- E0320 refuses a mix of
    // primitives, because `is` and `match` can't tell such values apart
    // -- so the row that had it was refused on its own type declaration
    // in every cell and never reached an operation. A nullable integer
    // is the everyday union and is legal.
    Value {
        kind: "Union",
        decls: "",
        ty: "integer | null",
        expr: "1",
    },
    Value {
        kind: "Function",
        decls: "",
        ty: "(x: integer) => integer",
        expr: "(x: integer): integer => x",
    },
    Value {
        kind: "Map",
        decls: "",
        ty: "Map<string, integer>",
        expr: "Map({ a: 1 })",
    },
    Value {
        kind: "Set",
        decls: "",
        ty: "Set<integer>",
        expr: "Set([1])",
    },
    Value {
        kind: "Iterator",
        decls: "",
        ty: "Iterator<integer>",
        expr: "Set([1]).values",
    },
    Value {
        kind: "Result",
        decls: "import @skate.errors [SimpleError];\n",
        ty: "Result<integer, SimpleError>",
        expr: "ok(1)",
    },
    Value {
        kind: "Json",
        decls: "import @skate.json [Json];\n",
        ty: "Json",
        expr: "Json.decode(Json, '1') ?? panic('not json')",
    },
];

const OPERATIONS: &[Operation] = &[
    Operation {
        predicate: "not_data",
        name: "encode",
        body: "import @skate.json [Json];\n\nconstant used = (value: {ty}): string => Json.encode({name}, value);\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "import @skate.json [Json];\n\nconstant generic = ($Any: type, value: $Any): string => Json.encode($Any, value);\n\nconstant used = (value: {ty}): string => generic({name}, value);\n\nexport constant main = (): string => used({expr});\n",
        property: "",
        says: "",
    },
    Operation {
        predicate: "not_data",
        name: "decode",
        // `match` rather than a member on the `Result`: the operation
        // only has to *reach* the decode guard with each kind of type,
        // and a match on `Error` reads a `Result<$Any, $Any>` without
        // naming either side. The member this used to call,
        // `.isFailure`, **does not exist** -- so all 13 cells that got
        // this far were refused for E0325 and the whole operation
        // tested nothing. Found by looking at which codes the refusals
        // carried.
        body: "import @skate.json [Json];\n\nconstant used = (): string => match (Json.decode({name}, '1')) {\n    error: Error => 'refused',\n    else => 'decoded',\n};\n\nexport constant main = (): string => used();\n",
        through_generic: "",
        property: "",
        says: "",
    },
    // The same guard at TOML's boundary, which differs from JSON's: no
    // `Json`, and a `Timestamp` from a date-time of TOML's own.
    Operation {
        predicate: "not_data",
        name: "toml_decode",
        body: "import @skate.toml [Toml];\n\nconstant used = (): string => match (Toml.decode({name}, 'value = 1')) {\n    error: Error => 'refused',\n    else => 'decoded',\n};\n\nexport constant main = (): string => used();\n",
        through_generic: "",
        property: "",
        says: "",
    },
    // What `Environment.decode` refuses before it runs: only a record of
    // single values can be filled from variables.
    Operation {
        predicate: "not_a_variable",
        name: "environment_decode",
        body: "import @skate.process [Environment];\n\nconstant used = (): string => match (Environment.decode({name}, Map({ value: '1' }))) {\n    error: Error => 'refused',\n    else => 'decoded',\n};\n\nexport constant main = (): string => used();\n",
        through_generic: "",
        property: "",
        says: "",
    },
    // `decode(encode(x)) == x`, the property that catches a codec
    // drifting from its own reader. Nothing here says what the JSON of
    // any value looks like -- only that reading it back gives the value
    // again -- so it costs no hand-written form to maintain and can't
    // be satisfied by blessing whatever came out.
    Operation {
        predicate: "not_data",
        name: "round_trip",
        body: "import @skate.json [Json];\n\nconstant used = (value: {ty}): string => `{Json.decode({name}, Json.encode({name}, value)) == ok(value)}`;\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "",
        property: "true",
        says: "a value survives being written out and read back",
    },
    Operation {
        predicate: "incomparable_value",
        name: "equality",
        body: "constant used = (value: {ty}): string => `{value == value}`;\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (a: $Any, b: $Any): string => `{a == b}`;\n\nconstant used = (value: {ty}): string => generic(value, value);\n\nexport constant main = (): string => used({expr});\n",
        property: "true",
        says: "a value equals itself",
    },
    // Built twice rather than compared with itself, which is the whole
    // point: `value == value` takes the pointer fast path and answers
    // `true` however equality is implemented, so it cannot see equality
    // done by identity. The reference-identity defect this sweep was
    // built for escaped exactly that way.
    // **What this cannot see, measured:** a writer that *trims* the
    // fraction (`'…00.5'` for `'…00.500000'`) passes, because trimming
    // is self-consistent -- Skate reads its own bytes back to the same
    // instant, so the round trip holds. The damage is to *another*
    // writer of the same column, where SQLite compares bytes and the
    // two spellings aren't equal. No free property sees that; the
    // hand-written byte assertions in `corpus/test/database` do, and
    // they were measured catching it. A round trip proves a value
    // survives, never that its bytes are the agreed ones.
    //
    // The same property across the *other* formatter. An instant is
    // written one way to JSON and another to a column, by two writers
    // that share one reader, and in a column the bytes are also the
    // sort key -- so a drift here is the one the timestamp research
    // cared most about. Measured before being written: every bindable
    // type round-trips, `boolean` included (it comes back as `1` and
    // decodes), so the property needs no exceptions.
    Operation {
        predicate: "bindable",
        name: "round_trip_through_a_column",
        body: "import @skate.sql [Database, sql];\n\nconstant used = (value: {ty}): string => {\n    constant db = Database.configure('sqlite::memory:') ?? panic('settings');\n    return `{db.fetchOne({name}, sql`SELECT {value}`) == ok(value)}`;\n};\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "",
        property: "true",
        says: "a value survives being bound into a column and read back",
    },
    Operation {
        predicate: "incomparable_value",
        name: "equality_of_twins",
        body: "constant used = (a: {ty}, b: {ty}): string => `{a == b}`;\n\nexport constant main = (): string => used({expr}, {expr});\n",
        through_generic: "constant generic = (a: $Any, b: $Any): string => `{a == b}`;\n\nconstant used = (a: {ty}, b: {ty}): string => generic(a, b);\n\nexport constant main = (): string => used({expr}, {expr});\n",
        property: "true",
        says: "two values built the same way are equal, since equality is structural",
    },
    Operation {
        predicate: "incomparable_value",
        name: "search",
        body: "constant used = (value: {ty}): string => `{[value].has(value)}`;\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (items: $Any[], item: $Any): string => `{items.has(item)}`;\n\nconstant used = (value: {ty}): string => generic([value], value);\n\nexport constant main = (): string => used({expr});\n",
        property: "true",
        says: "an array containing a value finds it",
    },
    Operation {
        predicate: "unorderable_part",
        name: "sort",
        body: "constant used = (value: {ty}): string => {\n    constant items = [value, value].sort();\n    return `{items.length}`;\n};\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (items: $Any[]): string => {\n    constant copy = items.sort();\n    return `{copy.length}`;\n};\n\nconstant used = (value: {ty}): string => generic([value, value]);\n\nexport constant main = (): string => used({expr});\n",
        property: "2",
        says: "sorting keeps every item, so the length doesn't change",
    },
    Operation {
        predicate: "unorderable_part",
        name: "sort_with_null",
        body: "constant used = (value: {ty}): string => {\n    constant items = [value, value].sort(null);\n    return `{items.length}`;\n};\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "",
        property: "2",
        says: "sorting keeps every item, so the length doesn't change",
    },
    Operation {
        predicate: "unorderable_part",
        name: "ordering",
        body: "constant used = (value: {ty}): string => `{value < value}`;\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (a: $Any, b: $Any): string => `{a < b}`;\n\nconstant used = (value: {ty}): string => generic(value, value);\n\nexport constant main = (): string => used({expr});\n",
        property: "false",
        says: "nothing is less than itself",
    },
];

/// The refusals a cell may carry: one per guard the sweep exercises.
///
/// **A cell refused for anything else was refused for its own mistake,
/// not for the operation under test** -- and that reads as a pass to
/// every other oracle here, since refusal is how they recognise "not
/// allowed". So an unexpected code is a failure, and the reason each
/// one is listed is written beside it.
///
/// Measured when this list was written, it caught four holes that had
/// been open since the sweep was built: a member that doesn't exist in
/// the `decode` body (E0325, all 13 cells, the whole operation dead),
/// three rows importing a type their package doesn't export (E0202), a
/// row and an operation importing one package twice (E0203), and a
/// `Union` row whose type E0320 refuses outright.
const EXPECTED_REFUSALS: &[(&str, &str)] = &[
    ("E0311", "ordering values with no order"),
    ("E0328", "comparing values that can't be compared"),
    ("E0340", "searching an array whose items can't be compared"),
    ("E0341", "sorting items with no built-in order"),
    (
        "E0416",
        "a type argument that doesn't satisfy its constraint",
    ),
    ("E0662", "a value SQL can't bind"),
    ("E0429", "a type environment variables can't fill"),
    // Not a guard, and unavoidable: a type passed as an *argument*
    // needs a declared name, because `<` is a comparison in expression
    // position -- so a decode target is the named `SweepTarget` while
    // the value is the anonymous record its row stands for. Skate is
    // nominal, so comparing the two really is a mismatch. Only the
    // anonymous-record row reaches it.
    (
        "E0308",
        "an anonymous record against the named alias a type argument needs",
    ),
];

/// What a cell did.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The generator produced something that doesn't parse: a bug here,
    /// not in the compiler, and indistinguishable from a refusal unless
    /// it's asked about separately.
    Unparseable(String),
    /// `skate check` turned it down, with these codes. A pass.
    Refused(Vec<String>),
    /// It ran, and this is what it answered. A pass unless the
    /// operation has a property the answer breaks.
    Ran(String),
    /// It checked clean and then failed to run. **The defect.**
    Trapped(String),
}

impl Outcome {
    fn refused(&self) -> bool {
        matches!(self, Outcome::Refused(_))
    }
}

/// The `TypeKind` variants, read from the source so the axis can't go
/// stale.
fn list_type_kinds() -> BTreeSet<String> {
    let path = skate_conformance::root().join("crates/skate-semantics/src/types.rs");
    let text = std::fs::read_to_string(&path).expect("types.rs");
    let start = text
        .find("pub enum TypeKind")
        .expect("`pub enum TypeKind` in types.rs");
    let body = &text[start..];
    let end = body.find("\n}").expect("the end of the enum");
    body[..end]
        .lines()
        .skip(1)
        .filter_map(|line| {
            let name = line.strip_prefix("    ")?;
            let name: String = name.chars().take_while(|c| c.is_alphanumeric()).collect();
            let first = name.chars().next()?;
            first.is_uppercase().then_some(name)
        })
        .collect()
}

/// The checker's refusal predicates: the functions that answer "what
/// stops this type from doing that", found by their declarations.
fn list_predicates() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for file in [
        "crates/skate-semantics/src/types.rs",
        "crates/skate-semantics/src/check/type_args.rs",
        "crates/skate-semantics/src/check/sql.rs",
    ] {
        let text = std::fs::read_to_string(skate_conformance::root().join(file))
            .expect("a checker source file");
        for line in text.lines() {
            let line = line.trim();
            for prefix in ["pub fn ", "pub(super) fn ", "fn "] {
                if let Some(rest) = line.strip_prefix(prefix) {
                    let name: String = rest.chars().take_while(|c| *c != '(').collect();
                    // The shape of a refusal predicate: it answers with
                    // the offending part, so its name says what's wrong.
                    // `bindable` is named for what it allows rather
                    // than what is wrong -- it answers *how* a value is
                    // bound, so that a type can't be admitted without
                    // someone deciding what the driver does with it --
                    // but it is the same kind of guard, and the kind a
                    // wrong answer hides in, so the axis names it.
                    if name.starts_with("not_")
                        || name.ends_with("_part")
                        || name == "bindable"
                        || name.ends_with("_value") && name.starts_with("incomparable")
                    {
                        found.insert(name);
                    }
                }
            }
        }
    }
    found
}

/// One line per waiver: `<name> -- <reason>`.
fn read_waivers() -> BTreeMap<String, String> {
    let path = skate_conformance::root().join("corpus/features/sweep-waivers.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut waived = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((name, reason)) = line.split_once("--") {
            waived.insert(name.trim().to_string(), reason.trim().to_string());
        }
    }
    waived
}

/// The descriptor the compiler emits for a type, as its own text.
///
/// Reached through a **field**: every record layout carries its fields'
/// descriptors (`Layout::field_types`), so a type in a field has one
/// whether or not any native would accept it -- which is the only route
/// for a handle or a function, since the checker refuses those where
/// plain data is wanted.
fn describe_field(decls: &str, ty: &str, expr: &str) -> Result<String, String> {
    let text = merge_imports(
        decls,
        &format!("type SweepWrapper = {{ value: {ty} }};\n"),
        &format!(
            // The field is never read: `is null` can only be written
            // where the field can be `null` (E0507), and the descriptor
            // is in the layout whether or not anything reads it.
            "constant used = (wrapped: SweepWrapper): string => 'ok';\n\n\
             export constant main = (): string => used(SweepWrapper({{ value: {expr} }}));\n"
        ),
    );
    let cell = Cell::new();
    let directory = cell.path();
    let source = directory.join("src/index.sk8");
    std::fs::write(&source, &text).expect("write the cell");
    let config = directory.join("skate.toml");
    let project =
        skate_semantics::Project::from_config(&config).map_err(|error| error.to_string())?;
    let program = skate_semantics::Program::load(&project).map_err(|error| error.to_string())?;
    let analysis = skate_semantics::analyze(&program);
    let codes: Vec<&str> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == skate_diagnostics::Level::Error)
        .map(|d| d.code.as_str())
        .collect();
    if !codes.is_empty() {
        return Err(format!("refused: {}", codes.join(", ")));
    }
    let code = skate_compile::compile(&program, &analysis, &skate_compile::Options::default());
    let layout = code
        .layouts
        .iter()
        .find(|layout| layout.name == "SweepWrapper")
        .ok_or("no `SweepWrapper` layout")?;
    let field = layout
        .field_types
        .first()
        .ok_or("the `SweepWrapper` layout has no field")?;
    Ok(show(field, &code))
}

/// Types the compiler knowingly describes as something they are not,
/// with the reason. **Each one is a defect held open on purpose**, so an
/// entry has to name where the decision lives -- the point of the oracle
/// is lost if this list grows quietly.
const DESCRIBED_WRONGLY: &[(&str, &str)] = &[
    // A user's `opaque(integer)` is described as a record with no
    // fields while its value is an integer. Nothing goes wrong today:
    // decoding into an opaque type without a codec is refused by the
    // checker, and `Json.encode` walks the value (so `Hidden(7)` writes
    // `7`). But *that* is the question the owner has to settle -- the
    // decided row *Opaque types on the wire* says an opaque type's wire
    // form is not its representation, and writing `7` is the
    // representation. Recorded under *Open* as "an opaque type is
    // described as a record, and encodes as what it holds".
    (
        "Hidden",
        "an opaque type's descriptor, pending the decision under *Open*",
    ),
];

/// Whether a rendered value is a record: `{ … }`, or `Name { … }` for a
/// named type. The rendering is the only honest channel for *what the
/// value is at runtime* -- a `Value` holds `Rc`s and can't leave the
/// worker thread the cell runs on -- and `render::write` already
/// distinguishes every kind: `<handle>`, `<iterator>`, `<function f>`,
/// `Map([…])`, `Set([…])`, a number, a quoted string.
fn renders_as_a_record(text: &str) -> bool {
    if text.starts_with('{') {
        return true;
    }
    // `Name { … }`, but not `Map([…])` or `Set([…])`.
    match text.split_once(' ') {
        Some((name, rest)) => {
            rest.starts_with('{') && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        }
        None => false,
    }
}

/// A descriptor as text, with every layout tag resolved to its name.
///
/// The tag alone is an **index into one program's layouts**, so the same
/// `Tag(32)` means different things in two cells and comparing the
/// `Debug` text across compilations says nothing. (Measured: four
/// unrelated types all read as `Record { tag: Tag(32) }`, which was this
/// test's bug, not the compiler's.)
fn show(desc: &skate_bytecode::TypeDesc, code: &skate_bytecode::Code) -> String {
    use skate_bytecode::TypeDesc;
    match desc {
        TypeDesc::Record { tag, args, .. } => {
            let name = &code.layouts[usize::from(tag.0)].name;
            let name = if name.is_empty() { "<anonymous>" } else { name };
            let args: Vec<String> = args.iter().map(|arg| show(arg, code)).collect();
            if args.is_empty() {
                format!("Record({name})")
            } else {
                format!("Record({name}<{}>)", args.join(", "))
            }
        }
        TypeDesc::Array(item) => format!("Array({})", show(item, code)),
        TypeDesc::Set(item) => format!("Set({})", show(item, code)),
        TypeDesc::Map(key, value) => {
            format!("Map({}, {})", show(key, code), show(value, code))
        }
        TypeDesc::Union(items) => {
            let items: Vec<String> = items.iter().map(|item| show(item, code)).collect();
            format!("Union({})", items.join(" | "))
        }
        other => format!("{other:?}"),
    }
}

/// Checks a cell, and runs it if it checks.
fn check_and_run(text: &str) -> Outcome {
    let parsed = skate_syntax::parse(text);
    if !parsed.errors().is_empty() {
        return Outcome::Unparseable(parsed.errors()[0].message.clone());
    }
    let cell = Cell::new();
    let directory = cell.path();
    let source = directory.join("src/index.sk8");
    std::fs::write(&source, text).expect("write the cell");
    let config = directory.join("skate.toml");
    let project = match skate_semantics::Project::from_config(&config) {
        Ok(project) => project,
        Err(error) => return Outcome::Trapped(format!("the project didn't load: {error}")),
    };
    let program = match skate_semantics::Program::load(&project) {
        Ok(program) => program,
        Err(error) => return Outcome::Trapped(format!("the program didn't load: {error}")),
    };
    let analysis = skate_semantics::analyze(&program);
    let codes: Vec<String> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == skate_diagnostics::Level::Error)
        .map(|d| d.code.clone())
        .collect();
    if !codes.is_empty() {
        return Outcome::Refused(codes);
    }
    // Run from the analysis just made, rather than checking the cell again.
    match skate_conformance::run_analysed(directory, program, analysis) {
        Ok(answer) => Outcome::Ran(answer.trim().to_string()),
        Err(trap) => Outcome::Trapped(trap),
    }
}

/// A cell's text: the operation's template filled in with the row's
/// type and expression.
fn fill(value: &Value, template: &str) -> String {
    // A name for the type, declared only when the template needs one: an
    // alias nothing uses would be an unused declaration, which is its own
    // diagnostic.
    let alias = if template.contains("{name}") {
        format!("type SweepTarget = {};\n", value.ty)
    } else {
        String::new()
    };
    let body = template
        .replace("{ty}", value.ty)
        .replace("{expr}", value.expr)
        .replace("{name}", "SweepTarget");
    merge_imports(value.decls, &alias, &body)
}

/// A project directory of its own for one cell, removed when it's
/// dropped. The cells run in parallel, so they can't share one.
struct Cell(PathBuf);

impl Cell {
    fn new() -> Cell {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("skate-sweep-{}-{n}", std::process::id()));
        std::fs::create_dir_all(directory.join("src")).expect("a working directory");
        std::fs::write(
            directory.join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n",
                skate_config::read_current_minor()
            ),
        )
        .expect("a project file");
        Cell(directory)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Cell {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A cell's text, with the row's imports and the operation's merged into
/// one import per package.
///
/// They have to be merged rather than concatenated. A row that imports
/// `@skate.sql [Sql, sql]` and an operation that imports
/// `@skate.sql [Database, sql]` would declare `sql` twice, and the cell
/// is then refused for **that**, which the other oracles read as a pass
/// -- refusal is how they recognise "not allowed". **A cell refused for
/// its own mistake tests nothing and looks exactly like a cell refused
/// for the operation under test.** Measured: before this, `decode` on
/// `Json` and the column round trip on `Sql` were both refused for a
/// duplicate import.
fn merge_imports(decls: &str, alias: &str, body: &str) -> String {
    let mut packages: Vec<(String, Vec<String>)> = Vec::new();
    let mut rest = String::new();
    for line in decls.lines().chain(body.lines()) {
        let parsed = line
            .strip_prefix("import ")
            .and_then(|rest| rest.strip_suffix("];"))
            .and_then(|rest| rest.split_once(" ["));
        let Some((package, names)) = parsed else {
            rest.push_str(line);
            rest.push('\n');
            continue;
        };
        if !packages.iter().any(|(name, _)| name == package) {
            packages.push((package.to_string(), Vec::new()));
        }
        let entry = packages
            .iter_mut()
            .find(|(name, _)| name == package)
            .expect("just pushed");
        for name in names.split(',').map(str::trim) {
            if !entry.1.iter().any(|seen| seen == name) {
                entry.1.push(name.to_string());
            }
        }
    }
    let mut out = String::new();
    for (package, names) in &packages {
        out.push_str(&format!("import {package} [{}];\n", names.join(", ")));
    }
    out.push_str(alias);
    out.push_str(rest.trim_start_matches('\n'));
    out
}

/// The metamorphic oracle (O3): where an operation has an answer that
/// follows from a property rather than from the value, a run that
/// answers otherwise is a defect -- and the one kind of defect the
/// other oracles can't see, because the cell checked clean and ran.
fn report_broken_property(
    operation: &Operation,
    what: &str,
    answer: &str,
    failures: &mut Vec<String>,
) {
    if operation.property.is_empty() {
        return;
    }
    // `main` returns a `string` in every template, and a `string`
    // renders quoted.
    let wanted = format!("'{}'", operation.property);
    if answer == wanted {
        return;
    }
    failures.push(format!(
        "{what}: checked clean, ran, and answered {answer} where {wanted} is the only \
         answer there is -- {}. A wrong answer is what this oracle is for: nothing \
         crashed, so every other check here passes.",
        operation.says
    ));
}

#[test]
fn every_guarded_operation_meets_every_kind_of_type() {
    let waived = read_waivers();

    // ---- the axes are derived, so they can't go stale ----
    let covered: BTreeSet<&str> = VALUES.iter().map(|v| v.kind).collect();
    let uncovered: Vec<String> = list_type_kinds()
        .into_iter()
        .filter(|kind| !covered.contains(kind.as_str()) && !waived.contains_key(kind))
        .collect();
    assert!(
        uncovered.is_empty(),
        "these `TypeKind` variants have no value in the sweep: {}\n\n\
         Add one to `VALUES`, or waive it in corpus/features/sweep-waivers.txt with a \
         reason. A kind nothing exercises is a kind the next bug hides in.",
        uncovered.join(", ")
    );
    let exercised: BTreeSet<&str> = OPERATIONS.iter().map(|o| o.predicate).collect();
    let unexercised: Vec<String> = list_predicates()
        .into_iter()
        .filter(|p| !exercised.contains(p.as_str()) && !waived.contains_key(p))
        .collect();
    assert!(
        unexercised.is_empty(),
        "these refusal predicates have no operation in the sweep: {}\n\n\
         Add one to `OPERATIONS`, or waive it in corpus/features/sweep-waivers.txt with a \
         reason. A predicate nothing calls through is a predicate nobody is checking.",
        unexercised.join(", ")
    );

    // ---- the cross product ----
    let mut failures: Vec<String> = Vec::new();

    let mut cells = 0usize;
    let mut refusals = 0usize;

    // ---- every row must stand up on its own ----
    //
    // A cell refused for *its own* mistake looks exactly like a cell
    // refused for the operation under test, because refusal is how the
    // other oracles recognise "not allowed". So before any operation,
    // each row's type and expression are checked with no operation at
    // all: declare it, pass it to a function, return a constant. That
    // must check and run, for every row, always.
    //
    // Measured when this was written, three rows failed it and had been
    // failing since the sweep was first built: `Map`, `Set` and
    // `Iterator` imported a name their package doesn't export
    // (`@skate.map` exports members, not the type -- the type is a
    // built-in name), `Html` never imported the `html` tokenizer, and
    // the `Union` row was `integer | string`, which **E0320 refuses**.
    // Five of 24 rows were testing nothing, and the coverage table
    // reported all 24 covered.
    let mut rendered: Vec<(&str, String)> = Vec::new();
    let rows: Vec<Outcome> = VALUES
        .par_iter()
        .map(|value| {
            check_and_run(&merge_imports(
                value.decls,
                "",
                &format!(
                    "constant used = (value: {0}): {0} => value;\n\n\
                 export constant main = (): {0} => used({1});\n",
                    value.ty, value.expr
                ),
            ))
        })
        .collect();
    for (value, row) in VALUES.iter().zip(rows) {
        match row {
            Outcome::Ran(answer) => {
                rendered.push((value.ty, answer));
            }
            other => failures.push(format!(
                "the row for `{}` doesn't stand up on its own: {other:?}. Its type and its \
                 expression have to be legal Skate before any operation is tried on them -- \
                 otherwise every cell in the row is refused for this instead, which reads as \
                 a pass.",
                value.ty
            )),
        }
    }

    // ---- stage agreement (O6): the descriptors must tell the kinds apart ----
    //
    // The checker knows 24 kinds of value here; the compiler describes
    // each one to the natives as a `TypeDesc`. **Two kinds the checker
    // tells apart must not arrive as the same descriptor**, or a native
    // deciding by descriptor can't tell them apart either -- which is
    // exactly how a `native` handle once came back as an empty record
    // (`3fdf19a`): it was described as a record with no fields, which
    // is what a record that declares no fields looks like. A snapshot
    // couldn't catch it, because the two disassemble to the same bare
    // name.
    //
    // Free, like the other oracles here: no descriptor is written down,
    // only that different types get different ones.
    let mut descriptors: Vec<(&str, String)> = Vec::new();
    let described: Vec<Result<String, String>> = VALUES
        .par_iter()
        .map(|value| describe_field(value.decls, value.ty, value.expr))
        .collect();
    for (value, described) in VALUES.iter().zip(described) {
        match described {
            Ok(desc) => descriptors.push((value.ty, desc)),
            // A type that can't be a field has no descriptor to compare.
            // The row check above already proved the type itself sound,
            // so this is a fact about fields, not a defect.
            Err(why) => println!("  no descriptor for `{}`: {why}", value.ty),
        }
    }
    for (ty, desc) in &descriptors {
        if let Some((_, why)) = DESCRIBED_WRONGLY.iter().find(|(row, _)| row == ty) {
            println!("  `{ty}`'s descriptor disagrees with its value, knowingly: {why}");
            continue;
        }
        let Some((_, value)) = rendered.iter().find(|(row, _)| row == ty) else {
            continue;
        };
        let says_record = desc.starts_with("Record(");
        let is_record = renders_as_a_record(value);
        if says_record != is_record {
            let (described, found) = if says_record {
                ("a record", "something else")
            } else {
                ("not a record", "a record")
            };
            failures.push(format!(
                "`{ty}` is described to the natives as {described} ({desc}) and its value is \
                 {found} at runtime ({value}). A native decides what to do with a value by \
                 its descriptor, so the two have to agree: a `native` handle described as a \
                 record with no fields is how one once decoded as an empty object, and it \
                 only failed later, when a member was called on it."
            ));
        }
    }

    // ---- the cross product ----
    //
    // The cells are checked and run on every core first, then judged in
    // order below, so the failures read the same from run to run.
    let pairs: Vec<(&Operation, &Value)> = OPERATIONS
        .iter()
        .flat_map(|operation| VALUES.iter().map(move |value| (operation, value)))
        .collect();
    let mut results = pairs
        .par_iter()
        .map(|(operation, value)| {
            let direct = check_and_run(&fill(value, operation.body));
            let generic = (!operation.through_generic.is_empty())
                .then(|| check_and_run(&fill(value, operation.through_generic)));
            (direct, generic)
        })
        .collect::<Vec<_>>()
        .into_iter();
    for operation in OPERATIONS {
        for value in VALUES {
            let (direct, generic) = results.next().expect("one result per cell");
            let what = format!("{} on `{}`", operation.name, value.ty);
            cells += 1;
            match &direct {
                Outcome::Unparseable(why) => failures.push(format!(
                    "{what}: the sweep generated something that doesn't parse ({why}). \
                     That's this test's bug, and it would otherwise read as a refusal."
                )),
                Outcome::Trapped(trap) => failures.push(format!(
                    "{what}: checked clean, then failed to run -- {trap}"
                )),
                Outcome::Refused(codes) => {
                    refusals += 1;
                    for code in codes {
                        if !EXPECTED_REFUSALS.iter().any(|(known, _)| known == code) {
                            failures.push(format!(
                                "{what}: refused with {code}, which isn't one of the guards \
                                 this sweep exercises ({}). A cell refused for its own \
                                 mistake tests nothing, and looks exactly like a cell \
                                 refused for the operation -- so either the cell is wrong, \
                                 or {code} belongs in `EXPECTED_REFUSALS` with a reason.",
                                EXPECTED_REFUSALS
                                    .iter()
                                    .map(|(code, _)| *code)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ));
                        }
                    }
                }
                Outcome::Ran(answer) => {
                    report_broken_property(operation, &what, answer, &mut failures)
                }
            }

            // ---- the laundering oracle ----
            let Some(generic) = generic else {
                continue;
            };
            cells += 1;
            match &generic {
                Outcome::Unparseable(why) => failures.push(format!(
                    "{what}, through a generic function: the sweep generated something that \
                     doesn't parse ({why})"
                )),
                Outcome::Trapped(trap) => failures.push(format!(
                    "{what}, through a generic function: checked clean, then failed to run -- {trap}"
                )),
                Outcome::Ran(answer) => {
                    report_broken_property(
                        operation,
                        &format!("{what}, through a generic function"),
                        answer,
                        &mut failures,
                    );
                    if direct.refused() {
                        failures.push(format!(
                            "{what}: refused directly and accepted through a generic function. \
                             A generic path that launders a refusal is how `==` came to compare \
                             closures by reference identity."
                        ));
                    }
                }
                _ => {
                    if direct.refused() && !generic.refused() {
                        failures.push(format!(
                            "{what}: refused directly and accepted through a generic function. \
                             A generic path that launders a refusal is how `==` came to compare \
                             closures by reference identity."
                        ));
                    }
                }
            }
        }
    }
    println!(
        "{cells} cells over {} operations x {} kinds of value; {refusals} refused, \
         {} ran, {} broke the invariant",
        OPERATIONS.len(),
        VALUES.len(),
        cells - refusals - failures.len(),
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "{} cell(s) broke the invariant.\n\n{}\n\n\
         A program `skate check` accepts must run. Where the operation shouldn't be allowed \
         on that type, the checker should refuse it -- refusal is a pass here.",
        failures.len(),
        failures.join("\n")
    );
}
