//! Code nothing uses: imports (L0001), local constants and private
//! top-level declarations (L0002), and loop variables changed but never
//! read (L0006). Found from the name resolutions: a name is used when
//! some other name resolves to it.

use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};
use skate_semantics::{Analysis, DefId, DefKind, Program, Resolution};
use skate_syntax::SyntaxKind::*;
use skate_syntax::{SyntaxNode, trimmed_range};

use crate::span;

/// "`a`", "`a` and `b`", "`a`, `b`, and `c`".
fn listed(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [first, last] => format!("{first} and {last}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Whether a name in `file` outside `except` refers to the definition.
fn def_used_in(
    analysis: &Analysis,
    file: Option<FileId>,
    id: DefId,
    except: &Range<usize>,
    except_file: FileId,
) -> bool {
    analysis.resolutions().any(|(f, r, resolution)| {
        *resolution == Resolution::Def(id)
            && file.is_none_or(|file| f == file)
            && !(f == except_file && except.start <= r.start && r.end <= except.end)
    })
}

/// L0001: imported names nothing in the file uses, one warning per
/// `import` (so the fixes of two unused names never overlap).
pub(crate) fn imports(
    program: &Program,
    analysis: &Analysis,
    file: FileId,
    root: &SyntaxNode,
) -> Vec<Diagnostic> {
    let text = root.text().to_string();
    let mut found = Vec::new();
    for decl in root.children().filter(|c| c.kind() == IMPORT_DECL) {
        let Some(list) = decl.children().find(|c| c.kind() == IMPORT_LIST) else {
            continue;
        };
        let Some(path) = decl.children().find(|c| c.kind() == IMPORT_PATH) else {
            continue;
        };
        let module: String = path.text().to_string().split_whitespace().collect();
        let Some(target) = program.infos.iter().find(|info| info.module == module) else {
            continue;
        };
        let items: Vec<SyntaxNode> = list
            .children()
            .filter(|c| c.kind() == IMPORT_ITEM)
            .collect();
        let mut unused: Vec<(String, Range<usize>)> = Vec::new();
        for item in &items {
            let Some(name_ref) = item.children().find(|c| c.kind() == NAME_REF) else {
                continue;
            };
            // Compared in the composed spelling declarations are kept in.
            let name =
                skate_syntax::names::normalized(name_ref.text().to_string().trim()).into_owned();
            // The imported declaration: `self` functions and associated
            // declarations can't be imported, so the name is unique.
            let Some(id) = analysis
                .defs
                .iter()
                .position(|d| {
                    d.file == target.id
                        && d.name == name
                        && !matches!(
                            d.kind,
                            DefKind::SelfFunction { .. } | DefKind::Associated { .. }
                        )
                })
                .map(|i| DefId(i as u32))
            else {
                continue;
            };
            // Operator hooks are used by operators, which no name shows.
            if analysis.def(id).kind == DefKind::Hook {
                continue;
            }
            let range = trimmed_range(item);
            if !def_used_in(analysis, Some(file), id, &range, file) {
                let shown = item.text().to_string().trim().to_string();
                unused.push((shown, range));
            }
        }
        if unused.is_empty() {
            continue;
        }
        let names: Vec<String> = unused.iter().map(|(name, _)| name.clone()).collect();
        let (is, them) = if names.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        let edit = if unused.len() == items.len() {
            // The whole line.
            let mut range = trimmed_range(&decl);
            if text[range.end..].starts_with('\n') {
                range.end += 1;
            }
            Edit::delete(span(file, range))
        } else {
            let kept: Vec<String> = items
                .iter()
                .map(|item| item.text().to_string().trim().to_string())
                .filter(|item| !names.contains(item))
                .collect();
            Edit::replace(
                span(file, trimmed_range(&list)),
                format!("[{}]", kept.join(", ")),
            )
        };
        let mut diagnostic = Diagnostic::warning(
            "L0001",
            format!("{} {is} imported but never used", listed(&names)),
        );
        for (i, (_, range)) in unused.iter().enumerate() {
            diagnostic = if i == 0 {
                diagnostic.primary(span(file, range.clone()), "not used in this file")
            } else {
                diagnostic.secondary(span(file, range.clone()), "not used either")
            };
        }
        found.push(
            diagnostic
                .note("An unused import makes readers look for the code that needs it, and often that code is gone.")
                .suggest(format!("remove {them}"), [edit], Applicability::Mechanical),
        );
    }
    found
}

/// The names a binding pattern declares.
fn declared_names(pattern: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut names: Vec<SyntaxNode> = pattern.descendants().filter(|n| n.kind() == NAME).collect();
    if pattern.kind() == NAME {
        names.push(pattern.clone());
    }
    names
}

/// Uses of the local declared at `range`, by where each is.
fn local_uses<'a>(
    analysis: &'a Analysis,
    file: FileId,
    range: &'a Range<usize>,
) -> impl Iterator<Item = &'a Range<usize>> + 'a {
    analysis
        .resolutions()
        .filter_map(move |(_, r, resolution)| match resolution {
            Resolution::Local {
                file: decl_file,
                range: decl,
            } if *decl_file == file && decl == range && r != range => Some(r),
            _ => None,
        })
}

/// L0002: local names nothing reads: constants and `mutable`s, names
/// destructured from a record, `is` and `match` bindings. Not
/// parameters, which belong to a signature that the caller often
/// dictates, nor names the syntax requires: a plain `for` variable, an
/// array pattern's elements (leaving one out changes the length
/// matched), or a record field named beside a rest, which is named so
/// the rest leaves it out.
pub(crate) fn locals(analysis: &Analysis, file: FileId, root: &SyntaxNode) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (_, range) in analysis.locals.iter().filter(|(f, _)| *f == file) {
        if local_uses(analysis, file, range).next().is_some() {
            continue;
        }
        // The declaring name: a `Name`, or the key of `{ id }`.
        let Some(name) = root
            .descendants()
            .find(|n| matches!(n.kind(), NAME | NAME_REF) && trimmed_range(n) == *range)
        else {
            continue;
        };
        let text = skate_syntax::names::normalized(&name.text().to_string()).into_owned();
        let Some(parent) = name.parent() else {
            continue;
        };
        let warning = Diagnostic::warning("L0002", format!("`{text}` is never used"))
            .primary(span(file, range.clone()), "declared here, never read");
        let diagnostic = match parent.kind() {
            IDENT_PAT => match parent.parent().map(|p| p.kind()) {
                Some(BINDING_DECL) => warning
                    .note("A value nobody reads is either left over from earlier code, or a sign that something meant to use it doesn't.")
                    .help(format!("remove `{text}`, or use it where it was meant to be used")),
                _ => continue,
            },
            // `admin: Admin` after `is` or in a `match` arm.
            BINDING_PAT => {
                let Some(ty) = parent.children().find(|c| c.kind() != NAME) else {
                    continue;
                };
                let ty = ty.text().to_string();
                warning.suggest(
                    format!("test the type without naming the value: `{ty}`"),
                    [Edit::replace(span(file, trimmed_range(&parent)), ty)],
                    Applicability::Mechanical,
                )
            }
            // `{ id }`, `{ id as key }` and `{ ...rest }` in a record pattern.
            RECORD_PAT_FIELD | RENAME | REST_PAT => {
                let field = if parent.kind() == RECORD_PAT_FIELD {
                    parent.clone()
                } else {
                    match parent.parent() {
                        Some(field) if field.kind() == RECORD_PAT_FIELD => field,
                        _ => continue,
                    }
                };
                let Some(pattern) = field.parent() else {
                    continue;
                };
                let fields: Vec<SyntaxNode> = pattern
                    .children()
                    .filter(|c| c.kind() == RECORD_PAT_FIELD)
                    .collect();
                let has_rest = |f: &SyntaxNode| f.children().any(|c| c.kind() == REST_PAT);
                // Named beside a rest so the rest leaves it out.
                if !has_rest(&field) && fields.iter().any(has_rest) {
                    continue;
                }
                let kept: Vec<String> = fields
                    .iter()
                    .filter(|f| **f != field)
                    .map(|f| f.text().to_string().trim().to_string())
                    .collect();
                if kept.is_empty() {
                    warning.help("nothing destructured here is used: remove the destructuring")
                } else {
                    warning.suggest(
                        format!("leave `{text}` out of the pattern"),
                        [Edit::replace(
                            span(file, trimmed_range(&pattern)),
                            format!("{{ {} }}", kept.join(", ")),
                        )],
                        Applicability::Mechanical,
                    )
                }
            }
            _ => continue,
        };
        found.push(diagnostic);
    }
    found
}

/// L0002: private top-level functions and constants nothing uses.
pub(crate) fn top_level(program: &Program, analysis: &Analysis) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (i, def) in analysis.defs.iter().enumerate() {
        let info = program.info(def.file);
        if info.is_std || def.exported || !matches!(def.kind, DefKind::Function | DefKind::Value) {
            continue;
        }
        let id = DefId(i as u32);
        // Uses inside its own declaration (recursion) don't count.
        if def_used_in(analysis, None, id, &def.range, def.file) {
            continue;
        }
        let what = if def.kind == DefKind::Function {
            "function"
        } else {
            "constant"
        };
        found.push(
            Diagnostic::warning("L0002", format!("the {what} `{}` is never used", def.name))
                .primary(
                    span(def.file, def.name_range.clone()),
                    "declared here, never used",
                )
                .note("It isn't exported, so only this file could use it, and nothing in it does.")
                .help(format!(
                    "remove `{}`, or `export` it if another file should use it",
                    def.name
                )),
        );
    }
    found
}

/// The name an assignment changes: the root of its target
/// (`item` in `item.price = 0`).
fn assigned_root(target: &SyntaxNode) -> Option<SyntaxNode> {
    let mut node = target.clone();
    loop {
        match node.kind() {
            NAME_REF => return Some(node),
            FIELD_EXPR | INDEX_EXPR | PAREN_EXPR => node = node.children().next()?,
            _ => return None,
        }
    }
}

/// L0006: a `for (mutable item in items)` variable that the body only
/// writes to: each iteration's changes are thrown away.
pub(crate) fn loop_variables(
    analysis: &Analysis,
    file: FileId,
    root: &SyntaxNode,
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for stmt in root.descendants().filter(|n| n.kind() == FOR_STMT) {
        if !stmt.children_with_tokens().any(|e| e.kind() == MUTABLE_KW) {
            continue;
        }
        let Some(pattern) = stmt
            .children()
            .find(|c| matches!(c.kind(), IDENT_PAT | RECORD_PAT | ARRAY_PAT))
        else {
            continue;
        };
        // Each assignment: the name it changes, and the whole statement.
        let assignments: Vec<(Range<usize>, Range<usize>)> = stmt
            .descendants()
            .filter(|n| n.kind() == ASSIGN_STMT)
            .filter_map(|assign| {
                let root = assign.children().next().and_then(|t| assigned_root(&t))?;
                Some((trimmed_range(&root), trimmed_range(&assign)))
            })
            .collect();
        let collection = stmt
            .children()
            .filter(|c| !matches!(c.kind(), IDENT_PAT | RECORD_PAT | ARRAY_PAT | BLOCK_EXPR))
            .last()
            .map(|c| c.text().to_string().trim().to_string())
            .unwrap_or_default();
        for name in declared_names(&pattern) {
            let range = trimmed_range(&name);
            let uses: Vec<Range<usize>> = local_uses(analysis, file, &range).cloned().collect();
            let changes: Vec<&(Range<usize>, Range<usize>)> = assignments
                .iter()
                .filter(|(root, _)| uses.contains(root))
                .collect();
            // A read counts unless it only feeds a change to the same
            // variable (`item = item.trim()`).
            let read = uses.iter().any(|u| {
                !changes
                    .iter()
                    .any(|(_, assign)| assign.start <= u.start && u.end <= assign.end)
            });
            if changes.is_empty() || read {
                continue;
            }
            let text = skate_syntax::names::normalized(&name.text().to_string()).into_owned();
            found.push(
                Diagnostic::warning("L0006", format!("the changes to `{text}` are lost"))
                    .primary(span(file, range), "changed in the loop, never read")
                    .secondary(span(file, changes[0].0.clone()), "changed here")
                    .note(format!("Values are copied: `{text}` is a copy of each item, so changing it doesn't change `{collection}`, and nothing reads the copy afterwards."))
                    .help(format!("make the changed items with `{collection}.map(({text}) => …)` and keep the array it gives")),
            );
        }
    }
    found
}
