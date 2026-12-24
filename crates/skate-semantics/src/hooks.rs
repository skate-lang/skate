//! The hook registry: every `@name` function, checked for its shape and
//! placement, and indexed so the body checker can find the one an
//! operator, a `for` loop or an index uses.
//!
//! Operator hooks (`@add` … `@compare`) are identified by their name and
//! both operand types, and are declared in one of those types' own files.
//! Other hooks take `self` and live in its type's file. So a hook always
//! belongs to a type it works on, and what `a + b` means never depends on
//! which files are imported.

use std::collections::HashMap;
use std::ops::Range;

use skate_diagnostics::{Diagnostic, FileId};
use skate_syntax::SyntaxKind::*;
use skate_syntax::{Parse, SyntaxNode, trimmed_range};

use crate::collect::{capitalised, span};
use crate::signatures::{Signatures, TypeEntry};
use crate::types::{TypeDeclId, TypeId, TypeKind, TypeParamId, Types};
use crate::{Analysis, DefId, DefKind, Program};

/// The operator hooks with two operands, and the operators they implement.
pub(crate) const BINARY: &[(&str, &str)] = &[
    ("@add", "+"),
    ("@subtract", "-"),
    ("@multiply", "*"),
    ("@divide", "/"),
    ("@remainder", "%"),
    ("@compare", "< <= > >="),
];

/// Operator hooks that work in both orders from one definition.
pub(crate) fn either_order(name: &str) -> bool {
    matches!(name, "@add" | "@multiply" | "@compare")
}

/// A type as far as hook identity goes: a declared record type whatever
/// its type arguments, or any other type as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Head {
    Decl(TypeDeclId),
    Other(TypeId),
}

pub(crate) fn head(types: &Types, ty: TypeId) -> Head {
    match types.kind(ty) {
        TypeKind::Named(decl, _) => Head::Decl(*decl),
        _ => Head::Other(ty),
    }
}

/// An operator hook.
#[derive(Debug, Clone)]
pub(crate) struct Operator {
    pub def: DefId,
    /// The operand types, one for `@negate`.
    pub operands: Vec<TypeId>,
    pub ret: TypeId,
    pub vars: Vec<TypeParamId>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Hooks {
    /// Operator hooks by name.
    pub operators: HashMap<String, Vec<Operator>>,
    /// Other hooks by name and the type of their `self`.
    pub own: HashMap<(String, TypeDeclId), DefId>,
    /// The standard errors of language operations (from `@skate.errors`):
    /// a map's missing key, an array's index out of range, a number that
    /// doesn't fit a conversion's target, bytes that aren't UTF-8.
    pub missing_key: Option<TypeId>,
    pub index_out_of_range: Option<TypeId>,
    pub out_of_range: Option<TypeId>,
    pub invalid_utf8: Option<TypeId>,
    /// The error types `@get` may fail with: `MissingKey | IndexOutOfRange`.
    pub absent: Option<TypeId>,
    /// Where each operator hook (by name and operands) was first
    /// declared.
    seen: HashMap<(String, Vec<Head>), DefId>,
}

/// No hooks yet, and the standard errors of language operations, once
/// the standard library's signatures are known.
pub(crate) fn start(program: &Program, analysis: &mut Analysis, sig: &mut Signatures) -> Hooks {
    let missing_key = std_error(program, analysis, sig, "MissingKey");
    let index_out_of_range = std_error(program, analysis, sig, "IndexOutOfRange");
    let absent = missing_key
        .zip(index_out_of_range)
        .map(|(a, b)| sig.types.union([a, b]));
    Hooks {
        missing_key,
        index_out_of_range,
        out_of_range: std_error(program, analysis, sig, "OutOfRange"),
        invalid_utf8: std_error(program, analysis, sig, "InvalidUtf8"),
        absent,
        ..Hooks::default()
    }
}

/// Adds the hooks the files of `parsed` declare, whose definitions
/// start at `defs`.
pub(crate) fn collect(
    program: &Program,
    parsed: &[(FileId, Parse)],
    analysis: &mut Analysis,
    sig: &mut Signatures,
    hooks: &mut Hooks,
    defs: usize,
) {
    let lambdas: HashMap<(FileId, usize), SyntaxNode> = parsed
        .iter()
        .flat_map(|(file, parse)| {
            parse
                .syntax_node()
                .children()
                .filter(|c| c.kind() == BINDING_DECL)
                .filter_map(move |decl| {
                    let lambda = decl.children().find(|c| c.kind() == LAMBDA_EXPR)?;
                    Some(((*file, trimmed_range(&decl).start), lambda))
                })
        })
        .collect();
    let defs: Vec<(DefId, crate::Def)> = analysis
        .defs
        .iter()
        .enumerate()
        .skip(defs)
        .filter(|(_, d)| d.kind == DefKind::Hook)
        .map(|(i, d)| (DefId(i as u32), d.clone()))
        .collect();
    for (id, def) in defs {
        let Some(signature) = sig.functions.get(&id).cloned() else {
            continue;
        };
        let Some(lambda) = lambdas.get(&(def.file, def.range.start)) else {
            continue;
        };
        let TypeKind::Function(function) = sig.types.kind(signature.ty).clone() else {
            continue;
        };
        let place = Place {
            file: def.file,
            name: def.name_range.clone(),
            lambda,
        };
        let params: Vec<TypeId> = function.params.iter().map(|p| p.ty).collect();
        if params
            .iter()
            .chain([&function.ret])
            .any(|&t| sig.types.involves_error(t))
        {
            continue;
        }
        let name = def.name.as_str();
        // The type the hook is for, as its examples show it.
        let for_type = sig
            .types
            .display(params.first().copied().unwrap_or(function.ret));
        let binary = BINARY.iter().find(|(n, _)| *n == name).map(|(_, op)| *op);
        if binary.is_some() || name == "@negate" {
            let wanted = if binary.is_some() { 2 } else { 1 };
            if params.len() != wanted {
                analysis.diagnostics.push(operand_count(
                    &place,
                    name,
                    wanted,
                    params.len(),
                    &for_type,
                ));
                continue;
            }
            if matches!(sig.types.kind(function.ret), TypeKind::Result(..)) {
                analysis
                    .diagnostics
                    .push(failing_operator(&place, name, binary.unwrap_or("-")));
                continue;
            }
            if name == "@compare" && !is_ordering(&sig.types, function.ret) {
                let found = sig.types.display(function.ret);
                analysis.diagnostics.push(hook_shape(
                    &place,
                    name,
                    format!("returns `{found}`"),
                    "`@compare` says how its operands are ordered: it returns `'less' | 'equal' | 'greater'`.",
                    &example(name, &for_type),
                    place.ret_range(),
                ));
                continue;
            }
            let decls: Vec<TypeDeclId> = params
                .iter()
                .filter_map(|&p| match sig.types.kind(p) {
                    TypeKind::Named(decl, _) => Some(*decl),
                    _ => None,
                })
                .collect();
            if decls.is_empty() {
                let shown: Vec<String> = params.iter().map(|&p| sig.types.display(p)).collect();
                analysis
                    .diagnostics
                    .push(builtin_operands(&place, name, &shown));
                continue;
            }
            if !decls.iter().any(|&d| sig.types.decl(d).file == def.file) {
                let shown: Vec<String> = decls
                    .iter()
                    .map(|&d| sig.types.decl(d).name.clone())
                    .collect();
                // Both operands may be declared in the same file.
                let mut files: Vec<String> = Vec::new();
                for &decl in &decls {
                    let file = sig.types.decl(decl).file;
                    let name = program.files.get(file).name.clone();
                    if !program.info(file).is_std && !files.contains(&name) {
                        files.push(name);
                    }
                }
                analysis
                    .diagnostics
                    .push(operator_not_own_file(&place, name, &shown, &files));
                continue;
            }
            let heads: Vec<Head> = params.iter().map(|&p| head(&sig.types, p)).collect();
            let key = (def.name.clone(), heads.clone());
            if let Some(&first) = hooks.seen.get(&key) {
                let first = analysis.def(first).clone();
                let shown: Vec<String> = params.iter().map(|&p| sig.types.display(p)).collect();
                analysis
                    .diagnostics
                    .push(duplicate(&place, name, &shown, &first));
                continue;
            }
            if heads.len() == 2 && heads[0] != heads[1] && either_order(name) {
                let flipped = (def.name.clone(), vec![heads[1], heads[0]]);
                if let Some(&first) = hooks.seen.get(&flipped) {
                    let first = analysis.def(first).clone();
                    let shown: Vec<String> = params.iter().map(|&p| sig.types.display(p)).collect();
                    analysis
                        .diagnostics
                        .push(both_orders(&place, name, &shown, &first));
                    continue;
                }
            }
            hooks.seen.insert(key, id);
            hooks
                .operators
                .entry(def.name.clone())
                .or_default()
                .push(Operator {
                    def: id,
                    operands: params,
                    ret: function.ret,
                    vars: signature.vars.clone(),
                });
            continue;
        }
        // The other hooks take `self`, of a type declared in their file.
        let owner = function
            .params
            .first()
            .filter(|p| p.name == "self")
            .map(|p| p.ty);
        let Some(owner) = owner else {
            analysis.diagnostics.push(hook_shape(
                &place,
                name,
                "has no `self` parameter".to_string(),
                "A hook other than an operator works on a value of its type, which it takes as `self`.",
                &example(name, &for_type),
                place.params_range(),
            ));
            continue;
        };
        let decl = match sig.types.kind(owner) {
            TypeKind::Named(decl, _) if sig.types.decl(*decl).file == def.file => *decl,
            _ => {
                let shown = sig.types.display(owner);
                let declared = match sig.types.kind(owner) {
                    TypeKind::Named(decl, _) => {
                        let file = sig.types.decl(*decl).file;
                        (!program.info(file).is_std).then(|| program.files.get(file).name.clone())
                    }
                    _ => None,
                };
                analysis
                    .diagnostics
                    .push(not_own_file(&place, name, &shown, declared));
                continue;
            }
        };
        if let Some(problem) = own_hook_shape(sig, hooks, name, &function, signature.mutable_self) {
            analysis.diagnostics.push(hook_shape(
                &place,
                name,
                problem.0,
                problem.1,
                &example(name, &for_type),
                place.ret_range(),
            ));
            continue;
        }
        let key = (def.name.clone(), decl);
        if let Some(&first) = hooks.own.get(&key) {
            let first = analysis.def(first).clone();
            let shown = sig.types.display(owner);
            analysis
                .diagnostics
                .push(duplicate(&place, name, &[shown], &first));
            continue;
        }
        hooks.own.insert(key, id);
    }
}

/// Where a hook is declared, for diagnostics.
struct Place<'a> {
    file: FileId,
    name: Range<usize>,
    lambda: &'a SyntaxNode,
}

impl Place<'_> {
    fn ret_range(&self) -> Range<usize> {
        self.lambda
            .children()
            .find(|c| c.kind() == RET_TYPE)
            .map(|r| trimmed_range(&r))
            .unwrap_or_else(|| self.name.clone())
    }

    fn params_range(&self) -> Range<usize> {
        self.lambda
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .map(|r| trimmed_range(&r))
            .unwrap_or_else(|| self.name.clone())
    }
}

fn is_ordering(types: &Types, ty: TypeId) -> bool {
    let mut names: Vec<String> = types
        .members(ty)
        .iter()
        .filter_map(|&m| match types.kind(m) {
            TypeKind::Literal(crate::types::Lit::String(s)) => Some(s.clone()),
            _ => None,
        })
        .collect();
    names.sort();
    types.members(ty).len() == 3 && names == ["equal", "greater", "less"]
}

/// What's wrong with a non-operator hook's parameters or return type.
fn own_hook_shape(
    sig: &mut Signatures,
    hooks: &Hooks,
    name: &str,
    function: &crate::types::FnType,
    mutable_self: bool,
) -> Option<(String, &'static str)> {
    let types = &mut sig.types;
    let params = function.params.len();
    let ret = function.ret;
    let shown = types.display(ret);
    match name {
        "@toString" => {
            if params != 1 {
                return Some((
                    parameters_taken(1, params),
                    "`@toString` takes only `self`, and returns the `string` a template shows for it.",
                ));
            }
            (ret != types.string).then(|| {
                (
                    format!("returns `{shown}`"),
                    "`@toString` takes only `self`, and returns the `string` a template shows for it.",
                )
            })
        }
        "@iterate" => {
            if params != 1 || !matches!(types.kind(ret), TypeKind::Iterator(_)) {
                return Some((
                    if params != 1 {
                        parameters_taken(1, params)
                    } else {
                        format!("returns `{shown}`")
                    },
                    "`@iterate` takes only `self`, and returns an `Iterator` of the items a `for` loop goes through.",
                ));
            }
            None
        }
        "@get" => {
            let wanted = "`@get` takes `self` and a key, and returns `Result<Value, MissingKey | IndexOutOfRange>`: the value, or why there's none.";
            if params != 2 {
                return Some((parameters_taken(2, params), wanted));
            }
            match types.kind(ret).clone() {
                TypeKind::Result(_, error) => {
                    let fits = hooks.absent.is_none_or(|absent| types.fits(error, absent));
                    (!fits).then(|| (format!("fails with `{}`", types.display(error)), wanted))
                }
                _ => Some((format!("returns `{shown}`"), wanted)),
            }
        }
        "@set" => {
            let wanted = "`@set` takes `self: mutable …`, a key, and a value, and returns nothing: `x[key] = value` changes `x`.";
            if params != 3 {
                return Some((parameters_taken(3, params), wanted));
            }
            if !mutable_self {
                return Some(("takes `self` without `mutable`".to_string(), wanted));
            }
            (ret != types.void).then(|| (format!("returns `{shown}`"), wanted))
        }
        _ => None,
    }
}

fn parameters(count: usize) -> String {
    if count == 1 {
        "1 parameter".to_string()
    } else {
        format!("{count} parameters")
    }
}

/// "takes 2 parameters, but this one has 1".
fn parameters_taken(wanted: usize, found: usize) -> String {
    format!("takes {}, but this one has {found}", parameters(wanted))
}

/// How to declare the hook `name` for the type `ty`.
fn example(name: &str, ty: &str) -> String {
    let shape = match name {
        "@toString" => format!("(self: {ty}): string"),
        "@iterate" => format!("(self: {ty}): Iterator<…>"),
        "@get" => format!("(self: {ty}, index: integer): Result<…, IndexOutOfRange>"),
        "@set" => format!("(self: mutable {ty}, index: integer, item: …): void"),
        "@negate" => format!("(value: {ty}): {ty}"),
        "@compare" => format!("(left: {ty}, right: {ty}): 'less' | 'equal' | 'greater'"),
        // Every hook name is one of the above; the parser reports any
        // other (E0164), so this shape is never shown.
        _ => format!("(left: {ty}, right: {ty}): {ty}"),
    };
    format!("export constant {name} = {shape} => …;")
}

/// An error type declared in the standard library.
fn std_error(
    program: &Program,
    analysis: &mut Analysis,
    sig: &mut Signatures,
    name: &str,
) -> Option<TypeId> {
    let key = analysis
        .defs_named(name)
        .find(|(_, d)| d.kind == DefKind::Type && program.info(d.file).is_std)
        .map(|(_, d)| (d.file, d.name_range.start))?;
    match sig.entry(analysis, key) {
        Some(TypeEntry::Decl(decl)) => Some(sig.types.intern(TypeKind::Named(decl, Vec::new()))),
        _ => None,
    }
}

// ---- diagnostics ----

/// E0410: a hook with the wrong parameters or return type.
fn hook_shape(
    place: &Place<'_>,
    name: &str,
    problem: String,
    why: &str,
    example: &str,
    at: Range<usize>,
) -> Diagnostic {
    Diagnostic::error("E0410", format!("`{name}` {problem}"))
        .primary(span(place.file, at), problem)
        .secondary(span(place.file, place.name.clone()), "the hook")
        .note(why)
        .help(format!("declare it like `{example}`"))
}

fn operand_count(
    place: &Place<'_>,
    name: &str,
    wanted: usize,
    found: usize,
    ty: &str,
) -> Diagnostic {
    let why = if wanted == 1 {
        "`@negate` implements prefix `-`, so it takes the one operand."
    } else {
        "An operator hook implements a binary operator, so it takes the left and the right operand."
    };
    hook_shape(
        place,
        name,
        parameters_taken(wanted, found),
        why,
        &example(name, ty),
        place.params_range(),
    )
}

/// E0411: an operator hook that returns a `Result`.
fn failing_operator(place: &Place<'_>, name: &str, operator: &str) -> Diagnostic {
    Diagnostic::error("E0411", format!("`{name}` can't return a `Result`"))
        .primary(span(place.file, place.ret_range()), "returns a `Result`")
        .secondary(span(place.file, place.name.clone()), "the hook")
        .note(format!("An operator can't fail: `a {operator} b` is a plain value, so there's nowhere for a failure to go. An operation that can fail belongs in a named function, which says so in its return type."))
        .help(format!(
            "return the value itself, and `panic` for states that can't happen; or write a named function instead, such as `checked{}`",
            capitalised(name.trim_start_matches('@'))
        ))
}

/// E0412: an operator hook whose operands are all built-in types.
fn builtin_operands(place: &Place<'_>, name: &str, operands: &[String]) -> Diagnostic {
    let list = operands
        .iter()
        .map(|o| format!("`{o}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    Diagnostic::error("E0412", format!("`{name}` can't be defined for {list}"))
        .primary(span(place.file, place.params_range()), "only built-in types")
        .secondary(span(place.file, place.name.clone()), "the hook")
        .note("Operators on built-in types are part of the language, so a program can't add to them or change them. An operator hook takes at least one operand of a type declared in the program: a record type, or an opaque type, which has no arithmetic or ordering without a hook.")
        .help("wrap the value in a record type, `type Money = { cents: integer };`, and define the hook for that type")
}

/// E0413: a non-operator hook outside its type's file.
fn not_own_file(
    place: &Place<'_>,
    name: &str,
    owner: &str,
    declared: Option<String>,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "E0413",
        format!("`{name}` for `{owner}` must be declared in `{owner}`'s own file"),
    )
    .primary(span(place.file, place.params_range()), format!("`self` is `{owner}`"))
    .secondary(span(place.file, place.name.clone()), "the hook")
    .note("Hooks other than operators belong to the type they work on and live in its file, so a type behaves the same everywhere it's used.");
    diagnostic = match declared {
        Some(path) => diagnostic.help(format!("move this hook into `{path}`, or wrap the value in a type of your own and give that type the hook")),
        None => diagnostic.help(format!("wrap the value in a record type of your own, `type Wrapper = {{ value: {owner} }};`, and give that type the hook")),
    };
    diagnostic
}

/// E0413: an operator hook outside its operand types' files.
fn operator_not_own_file(
    place: &Place<'_>,
    name: &str,
    owners: &[String],
    files: &[String],
) -> Diagnostic {
    let list = owners
        .iter()
        .map(|o| format!("`{o}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    let whose = match owners {
        [one] => format!("`{one}`'s own file"),
        [a, b, ..] => format!("`{a}`'s or `{b}`'s own file"),
        [] => "its operand type's own file".to_string(),
    };
    let mut diagnostic = Diagnostic::error(
        "E0413",
        format!("`{name}` for {list} must be declared in {whose}"),
    )
    .primary(
        span(place.file, place.params_range()),
        format!("the operands are {list}"),
    )
    .secondary(span(place.file, place.name.clone()), "the hook")
    .note("An operator hook, called by an operator like `+`, belongs to a type it works on and lives in that type's file, so what `a + b` means never depends on which files are imported.");
    diagnostic = match files {
        [one] => diagnostic.help(format!(
            "move this hook into `{one}`, or wrap an operand in a type of your own and give that type the hook"
        )),
        [a, b, ..] => diagnostic.help(format!(
            "move this hook into `{a}` or `{b}`, whichever the operation belongs to"
        )),
        [] => diagnostic.help(format!(
            "wrap an operand in a record type of your own, `type Wrapper = {{ value: {} }};`, and give that type the hook",
            owners.first().map(String::as_str).unwrap_or("…")
        )),
    };
    diagnostic
}

/// E0414: a second hook for the same operands.
fn duplicate(place: &Place<'_>, name: &str, operands: &[String], first: &crate::Def) -> Diagnostic {
    let list = operands
        .iter()
        .map(|o| format!("`{o}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    Diagnostic::error("E0414", format!("`{name}` is already defined for {list}"))
        .primary(span(place.file, place.name.clone()), "defined again here")
        .secondary(span(first.file, first.name_range.clone()), "first defined here")
        .note("A program has at most one hook for each type (or, for an operator, each pair of operand types), so what an operator or a loop does never depends on which files are imported.")
        .help("remove one of the two definitions")
}

/// E0415: an operator that works in both orders, defined in both.
fn both_orders(
    place: &Place<'_>,
    name: &str,
    operands: &[String],
    first: &crate::Def,
) -> Diagnostic {
    let (a, b) = (&operands[0], &operands[1]);
    let note = if name == "@compare" {
        format!(
            "`@compare` works in both orders from one definition: comparing {a_value} with {b_value} flips the result of comparing {b_value} with {a_value}.",
            a_value = crate::check_errors::a_value(a),
            b_value = crate::check_errors::a_value(b)
        )
    } else {
        format!(
            "`{name}` works in both orders from one definition, because the operation gives the same result either way round: `{a}` with `{b}` uses the definition for `{b}` with `{a}`."
        )
    };
    Diagnostic::error(
        "E0415",
        format!("`{name}` is defined for both orders of `{a}` and `{b}`"),
    )
    .primary(span(place.file, place.name.clone()), "the other order")
    .secondary(
        span(first.file, first.name_range.clone()),
        "this definition covers both orders",
    )
    .note(note)
    .help("remove this definition")
}
