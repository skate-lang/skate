//! Rules about where a form may appear, checked on the syntax tree before
//! types are known: `return` / `fail` / `break` / `continue` only as a
//! whole branch, `is` never against a literal, no external parameter
//! labels yet, and one member per name on each type.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};
use skate_syntax::SyntaxKind::{self, *};
use skate_syntax::{Parse, SyntaxNode, trimmed_range};

use crate::collect::{name_range, name_text, span};
use crate::{Analysis, DefKind, Program};

pub(crate) fn check(program: &Program, parsed: &[(FileId, Parse)], analysis: &mut Analysis) {
    for (file, parse) in parsed {
        if program.info(*file).is_std {
            continue;
        }
        for node in parse.syntax_node().descendants() {
            match node.kind() {
                RETURN_EXPR | FAIL_EXPR | BREAK_EXPR | CONTINUE_EXPR => {
                    branch_position(analysis, *file, &node);
                }
                IS_EXPR => is_literal(analysis, *file, &node),
                RENAME if node.parent().is_some_and(|p| p.kind() == PARAM) => {
                    parameter_label(analysis, *file, &node);
                }
                _ => {}
            }
        }
    }
    member_names(program, parsed, analysis);
}

/// The keyword that starts a control-flow form, as written.
fn keyword(node: &SyntaxNode) -> (String, Range<usize>) {
    node.children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| !token.kind().is_trivia())
        .map(|token| (token.text().to_string(), token.text_range().into()))
        .unwrap_or_default()
}

/// `return` / `fail` / `break` / `continue` stand for a whole branch: a
/// statement, the right of `??`, a `match` arm, a ternary's second or
/// third part, or a lambda's body. Parentheses around them don't matter.
fn branch_position(analysis: &mut Analysis, file: FileId, node: &SyntaxNode) {
    let mut child = node.clone();
    let mut parent = node.parent();
    while let Some(p) = parent.as_ref().filter(|p| p.kind() == PAREN_EXPR) {
        child = p.clone();
        parent = p.parent();
    }
    let Some(parent) = parent else {
        return;
    };
    let operands: Vec<SyntaxNode> = parent.children().collect();
    let allowed = match parent.kind() {
        EXPR_STMT | MATCH_ARM | LAMBDA_EXPR => true,
        TERNARY_EXPR => operands.first() != Some(&child),
        BIN_EXPR => {
            operands.get(1) == Some(&child)
                && parent
                    .children_with_tokens()
                    .any(|element| element.kind() == QUESTION2)
        }
        _ => false,
    };
    if allowed {
        return;
    }
    let (word, range) = keyword(node);
    analysis.diagnostics.push(
        Diagnostic::error(
            "E0500",
            format!("`{word}` can't be part of a larger expression"),
        )
        .primary(span(file, range), "inside another expression")
        .note("`return`, `fail`, `break` and `continue` stand for a whole branch: a statement of their own, the right of `??`, an arm of a `match`, or the second or third part of a ternary.")
        .help(format!(
            "make it a statement of its own, for example inside an `if`: `if (…) {{ {word} …; }}`"
        )),
    );
}

/// `x is 'a'`: `is` tests a type, so a literal (other than `null`) is
/// compared with `==` or matched with `match`.
fn is_literal(analysis: &mut Analysis, file: FileId, node: &SyntaxNode) {
    let Some(tested) = node.children().nth(1) else {
        return;
    };
    let literals: Vec<SyntaxNode> = match tested.kind() {
        LITERAL_TYPE => vec![tested.clone()],
        UNION_TYPE => tested
            .children()
            .filter(|c| c.kind() == LITERAL_TYPE)
            .collect(),
        _ => return,
    };
    let Some(first) = literals
        .iter()
        .find(|literal| !literal.text().to_string().trim().eq("null"))
    else {
        return;
    };
    let mut diagnostic = Diagnostic::error("E0300", "`is` can't test for a value")
        .primary(span(file, trimmed_range(first)), "a value, not a type")
        .note("`is` tests what type a value has: `x is string`, `x is null`, `shape is Circle`. A value is compared with `==`, or picked out with `match`.");
    let is_token = node
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| token.kind() == IS_KW);
    match (tested.kind(), is_token) {
        (LITERAL_TYPE, Some(is_token)) => {
            diagnostic = diagnostic.suggest(
                "compare with `==`",
                [Edit::replace(
                    span(file, is_token.text_range().into()),
                    "==",
                )],
                Applicability::Mechanical,
            );
        }
        _ => {
            let value = node
                .children()
                .next()
                .map(|value| value.text().to_string().trim().to_string())
                .unwrap_or_default();
            let values = tested.text().to_string().trim().to_string();
            diagnostic = diagnostic.help(format!(
                "pick out these values with `match`: `match ({value}) {{ {values} => …, else => …, }}`"
            ));
        }
    }
    analysis.diagnostics.push(diagnostic);
}

/// `(from as start: Square)`: external parameter labels are a possible
/// later feature; the parser accepts them so the error can explain.
fn parameter_label(analysis: &mut Analysis, file: FileId, rename: &SyntaxNode) {
    let local = rename
        .children()
        .find(|c| c.kind() == NAME)
        .map(|name| name_text(&name))
        .unwrap_or_default();
    analysis.diagnostics.push(
        Diagnostic::error("E0400", "parameters can't have a separate outside name yet")
            .primary(span(file, trimmed_range(rename)), "outside name `as` local name")
            .note("Parameter labels (one name for callers, another inside the function) may come later. For now a parameter has one name, used both by callers that name the argument and by the function's body.")
            .help(format!("use one name for both, such as `{local}`")),
    );
}

/// A member of a record type: a data field or function field, but not a
/// requirement (a function type taking `self`) or a hook.
fn is_data_field(field: &SyntaxNode) -> bool {
    let Some(name) = field.children().find(|c| c.kind() == NAME) else {
        return false;
    };
    if name_text(&name).starts_with('@') {
        return false;
    }
    let requirement = field
        .children()
        .find(|c| c.kind() == TYPE_ANNOTATION)
        .and_then(|annotation| annotation.children().find(|c| c.kind() == FUNCTION_TYPE))
        .and_then(|function| function.children().find(|c| c.kind() == PARAM_LIST))
        .and_then(|params| params.children().find(|c| c.kind() == PARAM))
        .is_some_and(|param| param.text().to_string().trim_start().starts_with("self"));
    !requirement
}

/// A top-level type's own fields and the names of the types it extends.
struct TypeShape {
    fields: Vec<(String, FileId, Range<usize>)>,
    parents: Vec<String>,
}

fn child_of_kind(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxNode> {
    node.children().find(|c| c.kind() == kind)
}

/// Every name on a type is one member: a field, a `self` function or an
/// associated declaration, including fields from the types it extends.
fn member_names(program: &Program, parsed: &[(FileId, Parse)], analysis: &mut Analysis) {
    let mut shapes: HashMap<String, Vec<(FileId, TypeShape)>> = HashMap::new();
    for (file, parse) in parsed {
        for decl in parse
            .syntax_node()
            .children()
            .filter(|c| c.kind() == TYPE_DECL)
        {
            let Some(name) = child_of_kind(&decl, NAME) else {
                continue;
            };
            let fields = child_of_kind(&decl, RECORD_TYPE)
                .map(|record| {
                    record
                        .children()
                        .filter(|c| c.kind() == RECORD_TYPE_FIELD && is_data_field(c))
                        .filter_map(|field| child_of_kind(&field, NAME))
                        .map(|name| (name_text(&name), *file, name_range(&name)))
                        .collect()
                })
                .unwrap_or_default();
            let parents = child_of_kind(&decl, EXTENDS_CLAUSE)
                .map(|clause| {
                    clause
                        .descendants()
                        .filter(|c| c.kind() == NAME_REF)
                        .map(|name| name_text(&name))
                        .collect()
                })
                .unwrap_or_default();
            shapes
                .entry(name_text(&name))
                .or_default()
                .push((*file, TypeShape { fields, parents }));
        }
    }
    let mut seen: HashMap<(String, String), (FileId, Range<usize>, &'static str)> = HashMap::new();
    let mut found = Vec::new();
    for def in &analysis.defs {
        if program.info(def.file).is_std {
            continue;
        }
        let (type_name, member, what) = match &def.kind {
            DefKind::SelfFunction { type_name, .. } if crate::collect::names_a_type(type_name) => {
                (type_name, def.name.clone(), "self function")
            }
            DefKind::Associated { type_name } => {
                let member = def
                    .name
                    .strip_prefix(&format!("{type_name}."))
                    .unwrap_or(&def.name)
                    .to_string();
                (type_name, member, "associated declaration")
            }
            _ => continue,
        };
        let here = (def.file, def.name_range.clone());
        let field = field_of(&shapes, def.file, type_name, &member);
        if let Some((file, range)) = field.clone() {
            found.push((
                here.clone(),
                type_name.clone(),
                member.clone(),
                what,
                "field",
                file,
                range,
            ));
        }
        match seen.get(&(type_name.clone(), member.clone())) {
            // One mistake, one message: a clash with the field is enough.
            Some((file, range, earlier)) if *earlier != what && field.is_none() => {
                found.push((
                    here,
                    type_name.clone(),
                    member,
                    what,
                    earlier,
                    *file,
                    range.clone(),
                ));
            }
            Some(_) => {}
            None => {
                seen.insert((type_name.clone(), member), (here.0, here.1, what));
            }
        }
    }
    for ((file, range), type_name, member, what, other, other_file, other_range) in found {
        let mut diagnostic = Diagnostic::error(
            "E0215",
            format!("`{type_name}` already has {} named `{member}`", with_article(other)),
        )
        .primary(span(file, range), format!("{} with the same name", with_article(what)))
        .secondary(span(other_file, other_range), format!("the {other}"))
        .note("Each name on a type means one thing: a field, a `self` function or an associated declaration. Otherwise `value.name` and `Type.name` would be ambiguous to read.");
        let suggestion = format!("get{}", capitalised(&member));
        diagnostic = diagnostic.help(if what == "self function" && other == "field" {
            format!("give the function a verb name, such as `{suggestion}`")
        } else {
            "rename one of them".to_string()
        });
        analysis.diagnostics.push(diagnostic);
    }
}

/// The field `member` of `type_name` (declared in `file`, where its
/// functions are) or of a type it extends. A name declared in several
/// files is looked up in `file` first.
fn field_of(
    shapes: &HashMap<String, Vec<(FileId, TypeShape)>>,
    file: FileId,
    type_name: &str,
    member: &str,
) -> Option<(FileId, Range<usize>)> {
    let mut queue = vec![type_name.to_string()];
    let mut visited = HashSet::new();
    while let Some(name) = queue.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        let Some(candidates) = shapes.get(&name) else {
            continue;
        };
        let Some((_, shape)) = candidates
            .iter()
            .find(|(declared, _)| *declared == file)
            .or_else(|| candidates.first())
        else {
            continue;
        };
        if let Some((_, file, range)) = shape.fields.iter().find(|(field, ..)| field == member) {
            return Some((*file, range.clone()));
        }
        queue.extend(shape.parents.iter().cloned());
    }
    None
}

fn with_article(what: &str) -> String {
    if what.starts_with('a') {
        format!("an {what}")
    } else {
        format!("a {what}")
    }
}

fn capitalised(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
