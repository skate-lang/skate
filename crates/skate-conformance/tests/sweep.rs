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
        decls: "import @skate.html [Html];\n",
        ty: "Html<{}>",
        expr: "html`<p>x</p>`",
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
        decls: "constant aRecord: { id: integer } = { id: 1 };\n",
        ty: "{ id: integer }",
        expr: "aRecord",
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
    Value {
        kind: "Union",
        decls: "constant aUnion: integer | string = 1;\n",
        ty: "integer | string",
        expr: "aUnion",
    },
    Value {
        kind: "Function",
        decls: "constant aFunction = (x: integer): integer => x;\n",
        ty: "(x: integer) => integer",
        expr: "aFunction",
    },
    Value {
        kind: "Map",
        decls: "import @skate.map [Map];\n",
        ty: "Map<string, integer>",
        expr: "Map({ a: 1 })",
    },
    Value {
        kind: "Set",
        decls: "import @skate.set [Set];\n",
        ty: "Set<integer>",
        expr: "Set([1])",
    },
    Value {
        kind: "Iterator",
        decls: "import @skate.set [Set];\n",
        ty: "Iterator<integer>",
        expr: "Set([1]).values()",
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
        body: "import @skate.json [Json];\n\nconstant used = (value: {ty}): string => Json.encode(value);\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "import @skate.json [Json];\n\nconstant generic = (value: $Any): string => Json.encode(value);\n\nconstant used = (value: {ty}): string => generic(value);\n\nexport constant main = (): string => used({expr});\n",
    },
    Operation {
        predicate: "not_data",
        name: "decode",
        body: "import @skate.json [Json];\n\nconstant used = (): string => `{Json.decode({name}, '1').isFailure}`;\n\nexport constant main = (): string => used();\n",
        through_generic: "",
    },
    Operation {
        predicate: "incomparable_value",
        name: "equality",
        body: "constant used = (value: {ty}): string => `{value == value}`;\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (a: $Any, b: $Any): string => `{a == b}`;\n\nconstant used = (value: {ty}): string => generic(value, value);\n\nexport constant main = (): string => used({expr});\n",
    },
    Operation {
        predicate: "incomparable_value",
        name: "search",
        body: "constant used = (value: {ty}): string => `{[value].has(value)}`;\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (items: $Any[], item: $Any): string => `{items.has(item)}`;\n\nconstant used = (value: {ty}): string => generic([value], value);\n\nexport constant main = (): string => used({expr});\n",
    },
    Operation {
        predicate: "unorderable_part",
        name: "sort",
        body: "constant used = (value: {ty}): string => {\n    mutable items = [value, value];\n    items.sort();\n    return `{items.length}`;\n};\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (items: $Any[]): string => {\n    mutable copy = items;\n    copy.sort();\n    return `{copy.length}`;\n};\n\nconstant used = (value: {ty}): string => generic([value, value]);\n\nexport constant main = (): string => used({expr});\n",
    },
    Operation {
        predicate: "unorderable_part",
        name: "sort_with_null",
        body: "constant used = (value: {ty}): string => {\n    mutable items = [value, value];\n    items.sort(null);\n    return `{items.length}`;\n};\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "",
    },
    Operation {
        predicate: "unorderable_part",
        name: "ordering",
        body: "constant used = (value: {ty}): string => `{value < value}`;\n\nexport constant main = (): string => used({expr});\n",
        through_generic: "constant generic = (a: $Any, b: $Any): string => `{a < b}`;\n\nconstant used = (value: {ty}): string => generic(value, value);\n\nexport constant main = (): string => used({expr});\n",
    },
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
    /// It ran. A pass.
    Ran,
    /// It checked clean and then failed to run. **The defect.**
    Trapped(String),
}

impl Outcome {
    fn refused(&self) -> bool {
        matches!(self, Outcome::Refused(_))
    }
}

fn root() -> PathBuf {
    skate_conformance::root()
}

/// The `TypeKind` variants, read from the source so the axis can't go
/// stale.
fn type_kinds() -> BTreeSet<String> {
    let path = root().join("crates/skate-semantics/src/types.rs");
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
fn predicates() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for file in [
        "crates/skate-semantics/src/types.rs",
        "crates/skate-semantics/src/check/type_args.rs",
    ] {
        let text = std::fs::read_to_string(root().join(file)).expect("a checker source file");
        for line in text.lines() {
            let line = line.trim();
            for prefix in ["pub fn ", "pub(super) fn ", "fn "] {
                if let Some(rest) = line.strip_prefix(prefix) {
                    let name: String = rest.chars().take_while(|c| *c != '(').collect();
                    // The shape of a refusal predicate: it answers with
                    // the offending part, so its name says what's wrong.
                    if name.starts_with("not_")
                        || name.ends_with("_part")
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
fn waivers() -> BTreeMap<String, String> {
    let path = root().join("corpus/features/sweep-waivers.txt");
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

/// Checks a cell, and runs it if it checks.
fn outcome(directory: &Path, text: &str) -> Outcome {
    let parsed = skate_syntax::parse(text);
    if !parsed.errors().is_empty() {
        return Outcome::Unparseable(parsed.errors()[0].message.clone());
    }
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
    match skate_conformance::run_project(&config) {
        Ok(_) => Outcome::Ran,
        Err(trap) => Outcome::Trapped(trap),
    }
}

#[test]
fn every_guarded_operation_meets_every_kind_of_type() {
    let waived = waivers();

    // ---- the axes are derived, so they can't go stale ----
    let covered: BTreeSet<&str> = VALUES.iter().map(|v| v.kind).collect();
    let uncovered: Vec<String> = type_kinds()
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
    let unexercised: Vec<String> = predicates()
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
    let directory = std::env::temp_dir().join(format!("skate-sweep-{}", std::process::id()));
    std::fs::create_dir_all(directory.join("src")).expect("a working directory");
    std::fs::write(directory.join("skate.toml"), "[project]\n").expect("a project file");

    let mut failures: Vec<String> = Vec::new();
    let mut cells = 0usize;
    let mut refusals = 0usize;
    for operation in OPERATIONS {
        for value in VALUES {
            let fill = |template: &str| {
                // A name for the type, declared only when the template
                // needs one: an alias nothing uses would be an unused
                // declaration, which is its own diagnostic.
                let alias = if template.contains("{name}") {
                    format!("type SweepTarget = {};\n", value.ty)
                } else {
                    String::new()
                };
                format!(
                    "{}{alias}{}",
                    value.decls,
                    template
                        .replace("{ty}", value.ty)
                        .replace("{expr}", value.expr)
                        .replace("{name}", "SweepTarget")
                )
            };
            let what = format!("{} on `{}`", operation.name, value.ty);
            cells += 1;
            let direct = outcome(&directory, &fill(operation.body));
            match &direct {
                Outcome::Unparseable(why) => failures.push(format!(
                    "{what}: the sweep generated something that doesn't parse ({why}). \
                     That's this test's bug, and it would otherwise read as a refusal."
                )),
                Outcome::Trapped(trap) => failures.push(format!(
                    "{what}: checked clean, then failed to run -- {trap}"
                )),
                Outcome::Refused(_) => refusals += 1,
                Outcome::Ran => {}
            }

            // ---- the laundering oracle ----
            if operation.through_generic.is_empty() {
                continue;
            }
            cells += 1;
            let generic = outcome(&directory, &fill(operation.through_generic));
            match &generic {
                Outcome::Unparseable(why) => failures.push(format!(
                    "{what}, through a generic function: the sweep generated something that \
                     doesn't parse ({why})"
                )),
                Outcome::Trapped(trap) => failures.push(format!(
                    "{what}, through a generic function: checked clean, then failed to run -- {trap}"
                )),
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
    let _ = std::fs::remove_dir_all(&directory);

    println!(
        "{cells} cells over {} operations x {} kinds of value; {refusals} refused, \
         {} ran, 0 trapped",
        OPERATIONS.len(),
        VALUES.len(),
        cells - refusals - failures.len()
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
