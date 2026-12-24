//! Collects every file's top-level definitions and resolves imports,
//! building the scope each file's code starts from.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Mutex, OnceLock};

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};
use skate_syntax::SyntaxKind::*;
use skate_syntax::{Parse, SyntaxNode, trimmed_range};

use crate::{Analysis, Def, DefId, DefKind, Program, builtins};

/// Standard-library files whose names are built in, so they're never
/// imported.
pub const NEVER_IMPORTED: &[&str] = &[
    "@skate.array",
    "@skate.bytes",
    "@skate.iterator",
    "@skate.map",
    "@skate.number",
    "@skate.result",
    "@skate.secret",
    "@skate.set",
    "@skate.string",
];

pub(crate) fn span(file: FileId, range: Range<usize>) -> Span {
    Span {
        file,
        start: range.start,
        end: range.end,
    }
}

pub(crate) fn parse_all(program: &Program) -> Vec<(FileId, Parse)> {
    program
        .infos
        .iter()
        .map(|info| {
            let text = &program.files.get(info.id).text;
            let parse = if info.is_std {
                parse_std(text)
            } else {
                skate_syntax::parse(text)
            };
            (info.id, parse)
        })
        .collect()
}

/// A standard library file's parse, made once per process.
///
/// Every program includes the whole standard library, so a process that
/// checks many programs (a test harness, the language server) parsed
/// the same files again for each: a third of every check. A parse is a
/// function of the text alone, and its tree is shared rather than
/// copied, so it's kept by text and handed out again.
fn parse_std(text: &str) -> Parse {
    static PARSED: OnceLock<Mutex<HashMap<String, Parse>>> = OnceLock::new();
    let parsed = PARSED.get_or_init(Default::default);
    if let Some(parse) = parsed.lock().expect("the parse cache").get(text) {
        return parse.clone();
    }
    let parse = skate_syntax::parse(text);
    parsed
        .lock()
        .expect("the parse cache")
        .insert(text.to_string(), parse.clone());
    parse
}

/// The innermost node of `file` around the token starting at `at` that
/// `wanted` accepts: syntax found again from where it was, for state
/// kept without its trees (see [`crate::analyze`]).
pub(crate) fn find_node(
    parsed: &[(FileId, Parse)],
    file: FileId,
    at: usize,
    wanted: impl Fn(&SyntaxNode) -> bool,
) -> Option<SyntaxNode> {
    let (_, parse) = parsed.iter().find(|(id, _)| *id == file)?;
    let offset = rowan::TextSize::try_from(at).ok()?;
    let token = parse.syntax_node().token_at_offset(offset).right_biased()?;
    token.parent_ancestors().find(wanted)
}

/// What a file's code can refer to at the top level.
#[derive(Debug, Default, Clone)]
pub(crate) struct FileScope {
    /// Top-level plain names declared in the file and imported names,
    /// with the range where the name is introduced.
    pub names: HashMap<String, (DefId, Range<usize>)>,
    /// Self functions declared in the file, by name (not usable bare).
    pub self_functions: HashMap<String, DefId>,
    /// Names from imports that failed: already reported, so uses of them
    /// resolve silently (one mistake, one message).
    pub poisoned: std::collections::HashSet<String>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Tables {
    pub scopes: HashMap<FileId, FileScope>,
    pub module_files: HashMap<String, FileId>,
    /// The files each file imports (for reachability).
    pub imports: HashMap<FileId, Vec<FileId>>,
    /// For each top-level binding declaration with a value (by file and
    /// start offset), the definitions it declares.
    pub declared: HashMap<(FileId, usize), Vec<DefId>>,
    /// Self functions and associated declarations whose type must be
    /// declared in the same file, checked once every type is known.
    own_type_checks: Vec<OwnTypeCheck>,
}

#[derive(Debug, Clone)]
struct OwnTypeCheck {
    file: FileId,
    type_name: String,
    at: Range<usize>,
    /// What's declared: "a `self` function", "`Circle.zero`".
    what: String,
}

/// The key of a top-level declaration in [`Tables::declared`].
pub(crate) fn declaration_key(file: FileId, item: &SyntaxNode) -> (FileId, usize) {
    (file, item.text_range().start().into())
}

/// The text of a name token inside a `NAME` / `NAME_REF` node.
pub(crate) fn name_text(node: &SyntaxNode) -> String {
    node.children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| !token.kind().is_trivia())
        .map(|token| sigil_name(token.text()))
        .unwrap_or_default()
}

/// A `$Item` or `@add` token's name. The lexer reads `$ Item` as one token
/// after reporting the space (E0015), and it's the same name without it.
///
/// Like every name, it's read in its composed spelling (NFC), so `café`
/// typed as `e` plus an accent is the same name as with `é`.
pub(crate) fn sigil_name(text: &str) -> String {
    skate_syntax::names::normalized(&text.replace(' ', "")).into_owned()
}

/// The name a node spells (a `NAME_REF`, a pattern, a parameter), in
/// the composed spelling names are compared in. For a node that holds
/// more than a name, the same text with its names composed.
pub(crate) fn spelled(node: &SyntaxNode) -> String {
    let text = node.text().to_string();
    skate_syntax::names::normalized(text.trim()).into_owned()
}

pub(crate) fn name_range(node: &SyntaxNode) -> Range<usize> {
    trimmed_range(node)
}

/// Adds the files of `parsed` to `tables`: their definitions, then
/// their imports. Imports only reach files added before or with them,
/// so the standard library is added first, on its own, and the
/// program's own files after it (see [`crate::analyze`]).
pub(crate) fn collect(
    program: &Program,
    parsed: &[(FileId, Parse)],
    analysis: &mut Analysis,
    tables: &mut Tables,
) {
    for (file, _) in parsed {
        tables
            .module_files
            .insert(program.info(*file).module.clone(), *file);
    }

    // Pass 1: every file's own top-level definitions.
    for (file, parse) in parsed {
        let mut scope = FileScope::default();
        let info = program.info(*file);
        for item in parse.syntax_node().children() {
            match item.kind() {
                TYPE_DECL => {
                    let Some(name) = item.children().find(|c| c.kind() == NAME) else {
                        continue;
                    };
                    let exported = has_token(&item, EXPORT_KW);
                    reject_file_segment(analysis, *file, &name);
                    let id = analysis.add_def(Def {
                        name: name_text(&name),
                        kind: DefKind::Type,
                        file: *file,
                        name_range: name_range(&name),
                        range: trimmed_range(&item),
                        exported,
                    });
                    declare(analysis, &mut scope, *file, id, info.is_std);
                    collect_getters(analysis, tables, &mut scope, *file, &item);
                }
                BINDING_DECL => {
                    reject_mutable(analysis, *file, info.is_test, &item);
                    collect_binding(analysis, tables, &mut scope, *file, info.is_std, &item)
                }
                IMPORT_DECL => {}
                // `x = 5;`: a value declared the Python or PHP way.
                ASSIGN_STMT
                    if item.children().next().is_some_and(|t| t.kind() == NAME_REF)
                        && item.children_with_tokens().any(|e| e.kind() == EQ) =>
                {
                    let at = trimmed_range(&item).start;
                    analysis.diagnostics.push(
                        Diagnostic::error(
                            "E0207",
                            "a file's top level declares values with `constant`",
                        )
                        .primary(span(*file, trimmed_range(&item)), "assignment, not a declaration")
                        .note("Assigning doesn't declare a name in Skate. A top-level constant is a `constant`, computed once when the program loads.")
                        .suggest(
                            "declare it as a constant",
                            [Edit::insert(span(*file, at..at), "constant ")],
                            Applicability::NeedsReview,
                        ),
                    );
                }
                // `return 1;` or `fail …;` with no function around it (in
                // test files too).
                EXPR_STMT
                    if let Some(keyword) = item
                        .first_child()
                        .and_then(|expr| expr.first_token())
                        .filter(|token| matches!(token.kind(), RETURN_KW | FAIL_KW)) =>
                {
                    let keyword = keyword.text().to_string();
                    analysis.diagnostics.push(
                        Diagnostic::error(
                            "E0207",
                            format!("`{keyword}` can only appear inside a function"),
                        )
                        .primary(span(*file, trimmed_range(&item)), "not inside a function")
                        .note(format!("`{keyword}` ends the function it's in. A file's top level holds `import`, `type`, and `constant` declarations, and isn't a function."))
                        .help("move this into the function it belongs to"),
                    );
                }
                // `break` or `continue` with no loop around it, reported
                // where loops are tracked.
                EXPR_STMT
                    if item
                        .first_child()
                        .is_some_and(|expr| matches!(expr.kind(), BREAK_EXPR | CONTINUE_EXPR)) => {}
                _ if info.is_test || info.is_std => {}
                _ => {
                    let label = if item
                        .first_child()
                        .is_some_and(|expr| expr.kind() == CALL_EXPR)
                    {
                        "a call, not a declaration"
                    } else {
                        "not a declaration"
                    };
                    analysis.diagnostics.push(
                        Diagnostic::error(
                            "E0207",
                            "only declarations can appear at the top level of a file",
                        )
                        .primary(span(*file, trimmed_range(&item)), label)
                        .note("A file's top level holds `import`, `type`, and `constant` declarations. Other code runs inside functions. Only test files (`*.test.sk8`) may make top-level calls.")
                        .help("move this into a function, or into a `*.test.sk8` file if it's a test"),
                    );
                }
            }
        }
        tables.scopes.insert(*file, scope);
    }
    for check in std::mem::take(&mut tables.own_type_checks) {
        check_own_type(program, analysis, check);
    }

    // Pass 2: imports, now that every file's exports are known.
    for (file, parse) in parsed {
        for item in parse
            .syntax_node()
            .children()
            .filter(|c| c.kind() == IMPORT_DECL)
        {
            resolve_import(program, analysis, tables, *file, &item);
        }
    }
}

/// The getters in a record type's body with a function, `getter label:
/// string = (self) => …`: each is a property of the type, declared by its
/// entry. A getter without a function is a requirement, lowered with the
/// type.
fn collect_getters(
    analysis: &mut Analysis,
    tables: &mut Tables,
    scope: &mut FileScope,
    file: FileId,
    type_decl: &SyntaxNode,
) {
    let Some(type_name) = type_decl
        .children()
        .find(|c| c.kind() == NAME)
        .map(|n| name_text(&n))
    else {
        return;
    };
    let exported = has_token(type_decl, EXPORT_KW);
    let Some(body) = type_decl.children().find(|c| c.kind() == RECORD_TYPE) else {
        return;
    };
    for getter in body.children().filter(|c| c.kind() == RECORD_TYPE_GETTER) {
        let Some(name_node) = getter.children().find(|c| c.kind() == NAME) else {
            continue;
        };
        if !getter.children().any(|c| c.kind() == LAMBDA_EXPR) {
            continue;
        }
        let name = name_text(&name_node);
        let id = analysis.add_def(Def {
            name: name.clone(),
            kind: DefKind::SelfFunction {
                type_name: type_name.clone(),
                property: true,
            },
            file,
            name_range: name_range(&name_node),
            range: trimmed_range(&getter),
            exported,
        });
        tables
            .declared
            .entry(declaration_key(file, &getter))
            .or_default()
            .push(id);
        scope.self_functions.insert(name, id);
    }
    // Setters: never called by name, so they join no scope.
    for setter in body.children().filter(|c| c.kind() == RECORD_TYPE_SETTER) {
        let Some(name_node) = setter.children().find(|c| c.kind() == NAME) else {
            continue;
        };
        if !setter.children().any(|c| c.kind() == LAMBDA_EXPR) {
            continue;
        }
        let id = analysis.add_def(Def {
            name: name_text(&name_node),
            kind: DefKind::Setter {
                type_name: type_name.clone(),
            },
            file,
            name_range: name_range(&name_node),
            range: trimmed_range(&setter),
            exported,
        });
        tables
            .declared
            .entry(declaration_key(file, &setter))
            .or_default()
            .push(id);
    }
}

/// A top-level binding must be `constant`: the top level is computed once
/// per load and shared by every request (or every test).
fn reject_mutable(analysis: &mut Analysis, file: FileId, is_test: bool, item: &SyntaxNode) {
    let Some(keyword) = item
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| token.kind() == MUTABLE_KW)
    else {
        return;
    };
    let range: Range<usize> = keyword.text_range().into();
    analysis.diagnostics.push(
        Diagnostic::error("E0212", "a file's top level can't declare `mutable` bindings")
            .primary(span(file, range.clone()), "top-level `mutable`")
            .note(if is_test {
                "Top-level constants are computed once and shared by every test, so a `mutable` there would be state that leaks between tests."
            } else {
                "Top-level constants are computed once per load and shared by every request, so a `mutable` there would be state that leaks between requests."
            })
            .suggest(
                "make it a `constant`, or move it into the function that changes it",
                [Edit::replace(span(file, range), "constant")],
                Applicability::NeedsReview,
            ),
    );
}

/// Whether a declaration is `property name = …` (`property` is lexed as a
/// name: it's a keyword only there).
pub(crate) fn is_property(item: &SyntaxNode) -> bool {
    item.children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| !token.kind().is_trivia() && token.kind() != EXPORT_KW)
        .is_some_and(|token| token.kind() == IDENT && token.text() == "property")
}

/// E0216: `property` on a declaration that isn't a `self` function.
fn not_a_property(
    file: FileId,
    at: Range<usize>,
    name: &str,
    value: Option<&SyntaxNode>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0216",
        format!("`{name}` is declared with `property`, but it isn't a `self` function"),
    )
    .primary(span(file, at), "declared as a property")
    .note("A property is read as `value.name`: it's a function whose only parameter is `self`, such as `property fullName = (self: User): string => …;`.");
    match value {
        Some(value) if value.kind() == LAMBDA_EXPR => diagnostic.help(
            "make `self` its first parameter, typed with the type it describes: `(self: User)`",
        ),
        _ => diagnostic.help("declare a value with `constant`, or make it a function of `self`"),
    }
}

fn has_token(node: &SyntaxNode, kind: skate_syntax::SyntaxKind) -> bool {
    node.children_with_tokens()
        .any(|element| element.kind() == kind)
}

/// The no-shadowing error for a declaration of a built-in name.
pub(crate) fn shadows_builtin(file: FileId, name: &str, range: Range<usize>) -> Diagnostic {
    Diagnostic::error(
        "E0208",
        format!("`{name}` is already declared, and Skate doesn't allow shadowing"),
    )
    .primary(span(file, range), "declared again here")
    .note(format!(
        "`{name}` is a built-in name, available in every file."
    ))
    .note(SHADOWING_NOTE)
    .help(format!(
        "choose another name, such as a more specific one than `{name}`"
    ))
}

pub(crate) const SHADOWING_NOTE: &str = "Each name means one thing wherever it's visible, so a name can't be declared again inside its scope, including as a lambda parameter.";

/// E0234: a top-level declaration named `sk8`, exported or not. A file's
/// documentation id is its import path then `.sk8`, so the name's id
/// would be its own file's. `name` is the declared name's node: a
/// `NAME`, or the `NAME_REF` of a shorthand record pattern (`{ sk8 }`),
/// which is renamed with `as` so that it still reads the field `sk8`.
fn reject_file_segment(analysis: &mut Analysis, file: FileId, name: &SyntaxNode) {
    if name_text(name) != crate::docs::FILE_SEGMENT {
        return;
    }
    let at = name_range(name);
    let renamed = if name.kind() == NAME_REF {
        "sk8 as sk8Version"
    } else {
        "sk8Version"
    };
    analysis.diagnostics.push(
        Diagnostic::error(
            "E0234",
            "`sk8` can't be a top-level name: a file's documentation id ends in `.sk8`, so it would name the file",
        )
        .primary(span(file, at.clone()), "declared at the top level as `sk8`")
        .note("A top-level name is one declared outside every function, exported or not. Links and pages find it by its id: the file's import path, then the name. A file's own id is its import path, then `.sk8`. So a top-level `sk8` would have the same id as its file.")
        .suggest(
            "rename it, such as to `sk8Version`, and its uses with it",
            [Edit::replace(span(file, at), renamed)],
            Applicability::NeedsReview,
        ),
    );
}

/// Adds a definition to the file scope, reporting duplicates.
fn declare(analysis: &mut Analysis, scope: &mut FileScope, file: FileId, id: DefId, in_std: bool) {
    let def = analysis.def(id).clone();
    // The standard library declares some built-in names (`Error`).
    if builtins::is_builtin(&def.name) && !in_std {
        analysis
            .diagnostics
            .push(shadows_builtin(file, &def.name, def.name_range.clone()));
    }
    if let Some((_, first)) = scope.names.get(&def.name) {
        analysis.diagnostics.push(
            Diagnostic::error(
                "E0203",
                format!("`{}` is declared more than once in this file", def.name),
            )
            .primary(span(file, def.name_range.clone()), "declared again here")
            .secondary(span(file, first.clone()), "first declared here")
            .note("Each name means one thing within a file: types, constants, and functions share one set of names (only `self` functions may share a name, if their types differ).")
            .help("rename one of them; an imported name can be renamed with `as`"),
        );
        return;
    }
    scope.names.insert(def.name.clone(), (id, def.name_range));
}

fn collect_binding(
    analysis: &mut Analysis,
    tables: &mut Tables,
    scope: &mut FileScope,
    file: FileId,
    in_std: bool,
    item: &SyntaxNode,
) {
    let exported = has_token(item, EXPORT_KW);
    let Some(pattern) = item.children().find(|c| c.kind().is_declaration_pattern()) else {
        return;
    };
    let value = item
        .children()
        .filter(|c| !c.kind().is_declaration_pattern() && c.kind() != TYPE_ANNOTATION)
        .last();
    let is_lambda = value.as_ref().is_some_and(|v| v.kind() == LAMBDA_EXPR);
    let range = trimmed_range(item);
    match pattern.kind() {
        IDENT_PAT => {
            let Some(name_node) = pattern.children().find(|c| c.kind() == NAME) else {
                return;
            };
            let name = name_text(&name_node);
            let property = is_property(item);
            let self_function = value.as_ref().and_then(self_type);
            if self_function.is_none() {
                reject_file_segment(analysis, file, &name_node);
            }
            if property && (self_function.is_none() || name.starts_with('@')) {
                analysis.diagnostics.push(not_a_property(
                    file,
                    name_range(&name_node),
                    &name,
                    value.as_ref(),
                ));
            }
            let kind = if name.starts_with('@') {
                DefKind::Hook
            } else if let Some(type_name) = self_function {
                DefKind::SelfFunction {
                    type_name,
                    property,
                }
            } else if is_lambda {
                DefKind::Function
            } else {
                DefKind::Value
            };
            let id = analysis.add_def(Def {
                name: name.clone(),
                kind: kind.clone(),
                file,
                name_range: name_range(&name_node),
                range,
                exported,
            });
            if value.is_some() {
                tables
                    .declared
                    .entry(declaration_key(file, item))
                    .or_default()
                    .push(id);
            }
            match kind {
                DefKind::Hook => {}
                DefKind::SelfFunction { type_name, .. } => {
                    if !in_std {
                        tables.own_type_checks.push(OwnTypeCheck {
                            file,
                            type_name: type_name.clone(),
                            at: name_range(&name_node),
                            what: String::from("a `self` function"),
                        });
                    }
                    scope.self_functions.insert(name, id);
                }
                _ => declare(analysis, scope, file, id, in_std),
            }
        }
        ASSOC_PAT => {
            let type_ref = pattern.children().find(|c| c.kind() == NAME_REF);
            let name_node = pattern.children().find(|c| c.kind() == NAME);
            let (Some(type_ref), Some(name_node)) = (type_ref, name_node) else {
                return;
            };
            let type_name = name_text(&type_ref);
            if !in_std {
                tables.own_type_checks.push(OwnTypeCheck {
                    file,
                    type_name: type_name.clone(),
                    at: name_range(&type_ref),
                    what: format!("`{type_name}.{}`", name_text(&name_node)),
                });
            }
            let id = analysis.add_def(Def {
                name: format!("{type_name}.{}", name_text(&name_node)),
                kind: DefKind::Associated { type_name },
                file,
                name_range: name_range(&name_node),
                range,
                exported,
            });
            if value.is_some() {
                tables
                    .declared
                    .entry(declaration_key(file, item))
                    .or_default()
                    .push(id);
            }
        }
        _ => {
            // Destructuring: every bound name is a value.
            for name_node in pattern_names(&pattern) {
                reject_file_segment(analysis, file, &name_node);
                let id = analysis.add_def(Def {
                    name: name_text(&name_node),
                    kind: DefKind::Value,
                    file,
                    name_range: name_range(&name_node),
                    range: range.clone(),
                    exported,
                });
                if value.is_some() {
                    tables
                        .declared
                        .entry(declaration_key(file, item))
                        .or_default()
                        .push(id);
                }
                declare(analysis, scope, file, id, in_std);
            }
        }
    }
}

/// For a lambda whose first parameter is `self`, the name of the type it
/// belongs to, or the `self` type as written when it isn't a name.
pub(crate) fn self_type(value: &SyntaxNode) -> Option<String> {
    if value.kind() != LAMBDA_EXPR {
        return None;
    }
    let params = value.children().find(|c| c.kind() == PARAM_LIST)?;
    let first = params.children().find(|c| c.kind() == PARAM)?;
    let pattern = first.children().find(|c| c.kind() == IDENT_PAT)?;
    let name = pattern.children().find(|c| c.kind() == NAME)?;
    if name_text(&name) != "self" {
        return None;
    }
    // `self: User` belongs to `User` (or to a built-in type). Any other
    // `self` type (`$Item[]`, `User | null`) is matched against values by
    // type; it's kept as written, which is never a type's name.
    let ty = first
        .children()
        .find(|c| c.kind() == TYPE_ANNOTATION)
        .and_then(|annotation| annotation.children().find(|c| c.kind().is_type()))?;
    if ty.kind() == PATH_TYPE {
        let name = ty.children().find(|c| c.kind() == NAME_REF)?;
        return Some(name_text(&name));
    }
    Some(ty.text().to_string().trim().to_string())
}

/// Whether a `self` function's type name is a type's name rather than a
/// structural `self` type such as `$Item[]`.
pub(crate) fn names_a_type(type_name: &str) -> bool {
    type_name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Self functions and associated declarations belong in their type's own
/// file. (Built-in types' functions live in the standard library.)
fn check_own_type(program: &Program, analysis: &mut Analysis, check: OwnTypeCheck) {
    let OwnTypeCheck {
        file,
        type_name,
        at,
        what,
    } = check;
    // A declaration in *this* file is the one being extended, whatever
    // else shares the name. Taking the first match would let a standard
    // library type's name shadow the project's own, because the standard
    // library is loaded first: a project declaring its own `Json` -- or
    // `Timestamp`, a far likelier name -- was told `Json` "isn't
    // declared in this project" while looking straight at it.
    //
    // `self: $E extends Entity` belongs to `Entity`, so it's `Entity` that
    // has to be here.
    let named = crate::forms::self_type_name(&type_name)
        .unwrap_or(&type_name)
        .to_string();
    let mut declared: Vec<FileId> = analysis
        .defs_named(&named)
        .filter(|(_, def)| def.kind == DefKind::Type)
        .map(|(_, def)| def.file)
        .collect();
    if declared.contains(&file) {
        return;
    }
    // Among the rest, a file of the program says more than a standard
    // library file: "declared in `other.sk8`" is actionable, "a
    // standard-library type" gives the reader nothing to act on.
    declared.sort_by_key(|&id| program.info(id).is_std);
    let declaring_file = declared.first().copied();
    let home = if !names_a_type(&named) {
        TypeHome::NotAType
    } else {
        match declaring_file {
            // An unknown type: the unknown-name error on the annotation
            // says what's wrong.
            None if !builtins::is_builtin(&named) => return,
            Some(declaring) if !program.info(declaring).is_std => {
                TypeHome::File(program.files.get(declaring).name.clone())
            }
            _ if builtins::is_builtin(&named) => TypeHome::Fixed("a built-in type"),
            _ => TypeHome::Fixed("a standard-library type"),
        }
    };
    let name = program.files.get(file).text[at.clone()].to_string();
    let diagnostic = match type_variable(&type_name) {
        Some(variable) => generic_self_elsewhere(file, at, &name, &type_name, variable, home),
        None => not_next_to_type(file, at, &what, &type_name, home),
    };
    analysis.diagnostics.push(diagnostic);
}

/// The variable of `$T` or `$T extends Bound`; not of `$Item[]`, which is
/// an array of one.
pub(crate) fn type_variable(written: &str) -> Option<&str> {
    let variable = written.split(" extends ").next()?.trim();
    (variable.starts_with('$') && names_a_type(&variable[1..])).then_some(variable)
}

/// How to keep a function where it is, for E0204 on a generic `self`.
fn ordinary_generic(name: &str, written: &str) -> String {
    format!(
        "or keep it here as an ordinary function, called as `{name}(value)`: `constant {name} = (value: {written}, …) => …;`, with `value` in place of `self` in its body"
    )
}

/// E0204 for `self: $T` and `self: $T extends Bound`, when `Bound` isn't
/// declared here or there's no bound at all. These are the forms someone
/// reaches for without having met the rule, so each says what the form
/// means as well as why it's refused here.
fn generic_self_elsewhere(
    file: FileId,
    at: Range<usize>,
    name: &str,
    written: &str,
    variable: &str,
    home: TypeHome,
) -> Diagnostic {
    let ordinary = ordinary_generic(name, written);
    let Some((_, bound)) = written.split_once(" extends ") else {
        return Diagnostic::error(
            "E0204",
            format!("`{name}` can't be a `self` function for every type"),
        )
        .primary(span(file, at), format!("`self: {written}` could be any type at all"))
        .note(format!(
            "`{variable}` is a type variable: it stands for whichever type the function is called on. With nothing limiting it, `{name}` would appear on every value in the program, strings and numbers included, so a `self` function has to say which types it belongs to."
        ))
        .help(format!(
            "to give it to one type and the types that extend it, limit `{variable}` to a type declared in this file: `self: {variable} extends YourType`"
        ))
        .help(ordinary);
    };
    let bound = bound.trim();
    let meaning = format!(
        "`self: {written}` gives `{name}` to `{bound}` and to every type that extends `{bound}`, and `{variable}` stands for whichever one it's called on."
    );
    match home {
        TypeHome::File(path) => Diagnostic::error(
            "E0204",
            format!("`{name}` must be declared in the same file as `{bound}`"),
        )
        .primary(span(file, at), format!("`{bound}` is declared in `{path}`"))
        .note(format!(
            "{meaning} Such a function is declared beside its type, at the top level of the type's file. So every value of those types can call it with a dot without importing anything."
        ))
        .help(format!("move `{name}` into `{path}`"))
        .help(ordinary),
        TypeHome::Fixed(kind) => Diagnostic::error(
            "E0204",
            format!("`{bound}` is {kind}, so `{name}` can't be a `self` function for it"),
        )
        .primary(span(file, at), format!("`{bound}` isn't declared in this project"))
        .note(format!(
            "{meaning} Only types declared in your own project can be given new `self` functions."
        ))
        .help(ordinary.replacen("or keep it here as", "keep it here as", 1)),
        TypeHome::Block | TypeHome::NotAType => Diagnostic::error(
            "E0204",
            format!("`{name}`'s `self` must be limited to one type declared in this file"),
        )
        .primary(span(file, at), format!("`self: {written}`"))
        .note(meaning)
        .help(format!(
            "limit `{variable}` to a single type declared in this file: `self: {variable} extends YourType`"
        ))
        .help(ordinary),
    }
}

/// E0204 for a generic `self` inside a block. Giving a function to a type
/// and everything that extends it is for the top level of a file; a block
/// names the one local type it means.
pub(crate) fn generic_self_in_block(
    file: FileId,
    at: Range<usize>,
    name: &str,
    written: &str,
) -> Diagnostic {
    let bound = crate::forms::self_type_name(written);
    let mut diagnostic = Diagnostic::error(
        "E0204",
        format!("`{name}` can't be a `self` function for a family of types inside a block"),
    )
    .primary(span(file, at), format!("`self: {written}` is declared inside a block"))
    .note(format!(
        "`self: {written}` would give `{name}` to a type and to every type that extends it. That form belongs at the top level of a file. Inside a block, `self` names one type declared in that same block."
    ));
    if let Some(bound) = bound {
        diagnostic = diagnostic.help(format!(
            "if only `{bound}` needs it and `{bound}` is declared in this block, write `self: {bound}`; if `{bound}` is declared at the top level of this file, move `{name}` up there"
        ));
    }
    diagnostic.help(ordinary_generic(name, written))
}

/// Where a type is declared, as E0204 says it.
pub(crate) enum TypeHome {
    /// In this file of the project.
    File(String),
    /// Not in this block: the type is declared elsewhere.
    Block,
    /// A built-in or standard-library type, which can't be extended.
    Fixed(&'static str),
    /// `self: $Item[]`: not a type's name at all.
    NotAType,
}

/// E0204: a `self` function or `Type.name` declaration that isn't next
/// to its type. `what` is "a `self` function" or "`Circle.zero`".
pub(crate) fn not_next_to_type(
    file: FileId,
    at: Range<usize>,
    what: &str,
    type_name: &str,
    home: TypeHome,
) -> Diagnostic {
    let ordinary = format!(
        "write an ordinary function that takes {} as a parameter, called as `name(value)`",
        crate::check_errors::a_value(type_name)
    );
    let rule = "Functions tied to a type (`self` functions and `Type.name` declarations) are declared next to the type: at the top level of its file, or in the block that declares a local type. So any value of the type can use them, without imports.";
    // "`Circle.zero` must be …" already names the type.
    let message = if what.starts_with('`') {
        format!("{what} must be declared next to `{type_name}`")
    } else {
        format!("{what} for `{type_name}` must be declared next to `{type_name}`")
    };
    match home {
        TypeHome::File(path) => Diagnostic::error("E0204", message)
            .primary(span(file, at), format!("`{type_name}` is declared in `{path}`"))
            .note(rule)
            .help(format!("move it into `{path}`, or {ordinary}")),
        TypeHome::Block => Diagnostic::error("E0204", message)
            .primary(span(file, at), format!("`{type_name}` isn't declared in this block"))
            .note(rule)
            .help(format!("move it next to `{type_name}`, or {ordinary}")),
        TypeHome::Fixed(kind) => Diagnostic::error(
            "E0204",
            format!("`{type_name}` is {kind}, so it can't be given {what}"),
        )
        .primary(span(file, at), format!("`{type_name}` isn't declared in this project"))
        .note(format!("{rule} The built-in and standard-library types can't be extended."))
        .help(ordinary),
        TypeHome::NotAType => Diagnostic::error(
            "E0204",
            format!("{what}'s `self` must be a type declared next to it, not `{type_name}`"),
        )
        .primary(span(file, at), format!("`self: {type_name}`"))
        .note(format!("{rule} `{type_name}` isn't a declared type: arrays, unions, and other built-in types get their `self` functions from the standard library."))
        .help(ordinary),
    }
}

/// The `NAME` nodes a destructuring pattern binds.
pub(crate) fn pattern_names(pattern: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut names = Vec::new();
    match pattern.kind() {
        IDENT_PAT | REST_PAT => names.extend(pattern.children().filter(|c| c.kind() == NAME)),
        RECORD_PAT => {
            for field in pattern.children().filter(|c| c.kind() == RECORD_PAT_FIELD) {
                if let Some(rename) = field.children().find(|c| c.kind() == RENAME) {
                    names.extend(rename.children().filter(|c| c.kind() == NAME));
                } else if let Some(rest) = field.children().find(|c| c.kind() == REST_PAT) {
                    names.extend(pattern_names(&rest));
                } else if let Some(key) = field.children().find(|c| c.kind() == NAME_REF) {
                    // `{ id }` binds `id`: the key is also the name.
                    names.push(key);
                }
            }
        }
        ARRAY_PAT => {
            for child in pattern.children() {
                names.extend(pattern_names(&child));
            }
        }
        _ => {}
    }
    names
}

/// The import path of the file an import names: `@skate.http` and a project
/// file's path as written; `@acme.billing.invoice` checked against the
/// importer's dependencies and the package's `exports`; and a bare path in
/// a package's file qualified by its package. A refusal is a diagnostic
/// waiting for its span.
type Refusal = Box<dyn FnOnce(Span) -> Diagnostic>;

fn package_module(program: &Program, file: FileId, path: &[String]) -> Result<String, Refusal> {
    let importer = program.info(file).package.clone();
    let written = path.join(".");
    let Some(first) = path.first() else {
        return Ok(written);
    };
    if !first.starts_with('@') {
        return Ok(match importer {
            Some(package) => format!("{package}.{written}"),
            None => written,
        });
    }
    if first == "@skate" || path.len() < 2 {
        return Ok(written);
    }
    let package = format!("{}.{}", path[0], path[1]);
    let local = if path.len() == 2 {
        "index".to_string()
    } else {
        path[2..].join(".")
    };
    let visible = match &importer {
        None => &program.dependencies,
        Some(name) => match program.package(name) {
            Some(info) => &info.dependencies,
            None => return Ok(written),
        },
    };
    if !visible.contains(&package) {
        let who = match &importer {
            None => "this project".to_string(),
            Some(name) => format!("`{name}`"),
        };
        let listed = importer.is_none();
        return Err(Box::new(move |at| {
            let diagnostic = Diagnostic::error(
                "E0200",
                format!("`{package}` isn't a dependency of {who}"),
            )
            .primary(at, "not in `[dependencies]`")
            .note("A package's files can import only the packages its own `skate.toml` lists, so every package a project uses is one it chose.");
            if listed {
                diagnostic.help(format!(
                    "add it with `skate package add {package} <git url> <version>`"
                ))
            } else {
                diagnostic.help(format!(
                    "the package itself must list `{package}` among its dependencies"
                ))
            }
        }));
    }
    let Some(info) = program.package(&package) else {
        return Ok(format!("{package}.{local}"));
    };
    if path.len() == 3 && path[2] == "index" {
        let short = package.clone();
        return Err(Box::new(move |at| {
            Diagnostic::error("E0200", format!("`{short}.index` is written `{short}`"))
                .primary(at, "the package's `index`")
                .note("A package's `index` file is imported by the package's name alone, so each file has one name.")
                .suggest(
                    format!("import `{short}`"),
                    [Edit::replace(at, short.clone())],
                    Applicability::Mechanical,
                )
        }));
    }
    if !info.exports.contains(&local) {
        let exports = info.exports.clone();
        let wanted = if local == "index" {
            package.clone()
        } else {
            format!("{package}.{local}")
        };
        return Err(Box::new(move |at| {
            let listed = exports
                .iter()
                .map(|e| {
                    if e == "index" {
                        format!("`{package}`")
                    } else {
                        format!("`{package}.{e}`")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            Diagnostic::error(
                "E0200",
                format!("`{package}` doesn't export `{wanted}`"),
            )
            .primary(at, "not exported")
            .note(format!(
                "A package's `exports` list the files dependents may import; the rest are private to the package. `{package}` exports {listed}."
            ))
            .help("import one of its exported files")
        }));
    }
    Ok(format!("{package}.{local}"))
}

fn resolve_import(
    program: &Program,
    analysis: &mut Analysis,
    tables: &mut Tables,
    file: FileId,
    item: &SyntaxNode,
) {
    let Some(path_node) = item.children().find(|c| c.kind() == IMPORT_PATH) else {
        return;
    };
    let path: Vec<String> = path_node
        .children()
        .filter(|c| c.kind() == NAME)
        .map(|n| name_text(&n))
        .collect();
    // A malformed package path (`@skate`, `lib.@x`) was reported by the
    // parser; looking it up would only add a second error.
    let malformed = (path.len() == 1 && path[0].starts_with('@'))
        || path.iter().skip(1).any(|segment| segment.starts_with('@'));
    if malformed {
        poison_import(tables, file, item);
        return;
    }
    let path_range = trimmed_range(&path_node);
    let module = match package_module(program, file, &path) {
        Ok(module) => module,
        Err(diagnostic) => {
            analysis
                .diagnostics
                .push(diagnostic(span(file, path_range.clone())));
            poison_import(tables, file, item);
            return;
        }
    };
    let Some(&target) = tables.module_files.get(&module) else {
        let mut similar: Vec<&String> = tables
            .module_files
            .keys()
            .filter(|m| close_enough(m, &module) && !NEVER_IMPORTED.contains(&m.as_str()))
            .collect();
        // The map has no order; suggest the same file every time.
        similar.sort();
        let diagnostic = Diagnostic::error(
            "E0200",
            if module.starts_with('@') {
                format!("there's no package `{module}` to import")
            } else {
                format!("there's no file `{module}` to import")
            },
        )
        .primary(
            span(file, path_range.clone()),
            if module.starts_with('@') {
                "no such package"
            } else {
                "no such file"
            },
        );
        if let Some(corrected) = path_habit(program, tables, file, &path) {
            analysis.diagnostics.push(
                diagnostic
                    .note(
                        "Import paths are dotted, start at the source root, and leave out `.sk8`.",
                    )
                    .suggest(
                        format!("import `{corrected}`"),
                        [Edit::replace(span(file, path_range), corrected)],
                        Applicability::Mechanical,
                    ),
            );
            poison_import(tables, file, item);
            return;
        }
        // `std.http`: how many languages name their standard library.
        if let [first, rest @ ..] = path.as_slice()
            && first == "std"
            && !rest.is_empty()
        {
            let corrected = format!("@skate.{}", rest.join("."));
            if tables.module_files.contains_key(&corrected) {
                analysis.diagnostics.push(
                    diagnostic
                        .note("The standard library is the `@skate` packages: `@skate.http`, `@skate.sql`, `@skate.html`, `@skate.test`.")
                        .suggest(
                            format!("import `{corrected}`"),
                            [Edit::replace(span(file, path_range), corrected)],
                            Applicability::Mechanical,
                        ),
                );
                poison_import(tables, file, item);
                return;
            }
        }
        let note = if module.starts_with("@skate.") {
            let mut packages: Vec<&str> = tables
                .module_files
                .keys()
                .filter(|m| m.starts_with("@skate.") && !NEVER_IMPORTED.contains(&m.as_str()))
                .map(String::as_str)
                .collect();
            packages.sort();
            format!(
                "The standard library's packages are {}.",
                packages
                    .iter()
                    .map(|p| format!("`{p}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else if module.starts_with('@') {
            "A dependency's files are read from the package cache, and this one isn't there: run `skate package fetch`.".to_string()
        } else {
            format!(
                "Import paths start at the source root: `{module}` would be `{}.sk8` there. Packages start with `@`, as in `@skate.http`.",
                module.replace('.', "/")
            )
        };
        let mut diagnostic = diagnostic.note(note);
        if let Some(first) = similar.first() {
            diagnostic = diagnostic.help(format!("did you mean `{first}`?"));
        }
        analysis.diagnostics.push(diagnostic);
        poison_import(tables, file, item);
        return;
    };
    if program.info(target).is_test {
        analysis.diagnostics.push(
            Diagnostic::error(
                "E0200",
                format!("test files can't be imported (`{module}`)"),
            )
            .primary(span(file, path_range), "a test file")
            .help("move shared helpers into an ordinary file and import that"),
        );
        poison_import(tables, file, item);
        return;
    }
    tables.imports.entry(file).or_default().push(target);

    let Some(list) = item.children().find(|c| c.kind() == IMPORT_LIST) else {
        return;
    };
    for import in list.children().filter(|c| c.kind() == IMPORT_ITEM) {
        let Some(name_ref) = import.children().find(|c| c.kind() == NAME_REF) else {
            continue;
        };
        let name = name_text(&name_ref);
        let local = import
            .children()
            .find(|c| c.kind() == RENAME)
            .and_then(|rename| rename.children().find(|c| c.kind() == NAME));
        let local_name = local.as_ref().map_or(name.clone(), name_text);
        let local_range = local.as_ref().map_or(name_range(&name_ref), name_range);
        let target_scope = &tables.scopes[&target];
        let found = target_scope
            .names
            .get(&name)
            .map(|(id, _)| *id)
            .filter(|id| {
                // Imported names in the target file aren't re-exported.
                analysis.def(*id).file == target
            });
        let hook = analysis
            .defs_named(&name)
            .find(|(_, def)| def.file == target && def.kind == DefKind::Hook)
            .map(|(id, _)| id);
        let poison = |tables: &mut Tables| {
            tables
                .scopes
                .get_mut(&file)
                .expect("scope for every file")
                .poisoned
                .insert(local_name.clone());
        };
        // A standard-library name that moved to another file: imported
        // from there instead, and reported with the fix that moves it.
        let moved = if found.or(hook).is_none() && program.info(target).is_std {
            builtins::moved(&module, &name).and_then(|(to, why)| {
                let owner = *tables.module_files.get(to)?;
                tables.scopes[&owner]
                    .names
                    .get(&name)
                    .map(|(id, _)| *id)
                    .filter(|id| analysis.def(*id).file == owner)
                    .map(|id| (to, why, id))
            })
        } else {
            None
        };
        if let Some((to, why, _)) = moved {
            let at = name_range(&name_ref);
            analysis.diagnostics.push(
                Diagnostic::error("E0202", format!("`{module}` has no `{name}` to import"))
                    .primary(span(file, at), format!("moved to `{to}`"))
                    .note(format!("`{name}` is in `{to}` now, {why}."))
                    .suggest(
                        format!("import `{name}` from `{to}`"),
                        [Edit::replace(
                            span(file, trimmed_range(item)),
                            split_moved_import(item, &module),
                        )],
                        Applicability::Mechanical,
                    ),
            );
        }
        let Some(id) = found.or(hook).or(moved.map(|(_, _, id)| id)) else {
            let is_std = program.info(target).is_std;
            let at = name_range(&name_ref);
            let mut diagnostic =
                Diagnostic::error("E0202", format!("`{module}` has no `{name}` to import"))
                    .primary(span(file, at.clone()), "not found");
            let exports = importable_names(
                analysis,
                target_scope,
                target,
                is_std && program.info(file).is_std,
            );
            if let Some(new) = builtins::renamed(&module, &name).filter(|_| is_std) {
                diagnostic = diagnostic.note(builtins::renamed_note(&name, new)).suggest(
                    format!("import `{new}`"),
                    [Edit::replace(span(file, at), new)],
                    Applicability::Mechanical,
                );
            } else if let Some((new, note)) =
                builtins::renamed_type(&module, &name).filter(|_| is_std)
            {
                diagnostic = diagnostic.note(note).suggest(
                    format!("import `{new}`"),
                    [Edit::replace(span(file, at), new)],
                    Applicability::Mechanical,
                );
            } else if target_scope.self_functions.contains_key(&name) {
                diagnostic = diagnostic.note(format!(
                    "`{name}` is a `self` function: it comes with its type, so any value of the type can call it as `value.{name}()` without importing it."
                ));
            } else {
                diagnostic = diagnostic.note(if exports.is_empty() {
                    format!(
                        "`{module}` doesn't export anything yet: only declarations marked `export` can be imported."
                    )
                } else {
                    let listed: Vec<String> =
                        exports.iter().map(|name| format!("`{name}`")).collect();
                    format!("`{module}` exports {}.", listed.join(", "))
                });
                diagnostic = match exports.iter().find(|known| close_enough(known, &name)) {
                    Some(similar) => diagnostic.suggest(
                        format!("did you mean `{similar}`?"),
                        [Edit::replace(span(file, at), similar.clone())],
                        Applicability::NeedsReview,
                    ),
                    None if is_std => diagnostic.help("import one of the names it exports"),
                    None if exports.is_empty() => diagnostic.help(format!(
                        "declare `{name}` in `{module}` and mark it `export`: `export constant {name} = …`"
                    )),
                    None => diagnostic.help(format!(
                        "import one of those, or declare `{name}` in `{module}` and mark it `export`"
                    )),
                };
            }
            analysis.diagnostics.push(diagnostic);
            poison(tables);
            continue;
        };
        let def = analysis.def(id).clone();
        // The standard library's files share helpers with one another
        // without exporting them; a program sees only what they export.
        if !def.exported && !(program.info(target).is_std && program.info(file).is_std) {
            let diagnostic = Diagnostic::error(
                    "E0201",
                    format!("`{name}` isn't exported from `{module}`"),
                )
                .primary(span(file, name_range(&name_ref)), "not exported")
                .secondary(span(def.file, def.name_range.clone()), "declared here without `export`")
                .note("Only declarations marked `export` can be imported; everything else is private to its file.");
            // The standard library can't be edited from a program: point at
            // what it does export rather than offering to change it.
            let diagnostic = if program.info(target).is_std {
                diagnostic.help(format!(
                    "remove `{name}` from the import list: `{module}` keeps it for its own use"
                ))
            } else {
                diagnostic.suggest(
                    format!("export `{name}` from `{module}`"),
                    [Edit::insert(
                        span(def.file, def.range.start..def.range.start),
                        "export ",
                    )],
                    Applicability::NeedsReview,
                )
            };
            analysis.diagnostics.push(diagnostic);
            poison(tables);
            continue;
        }
        if def.kind == DefKind::Hook {
            analysis.diagnostics.push(
                Diagnostic::error("E0217", format!("`{name}` can't be imported"))
                    .primary(span(file, name_range(&name_ref)), "a hook")
                    .secondary(span(def.file, def.name_range.clone()), "declared here")
                    .note("Hooks are never called by name and never imported. A hook belongs to a type it works on and is declared in that type's own file, so importing one could not change what an operator, a `for` loop, or an index does.")
                    .help(format!("remove `{name}` from the import list")),
            );
            poison(tables);
            continue;
        }
        // Without `as`, the declaration itself was already reported.
        if local.is_some() && builtins::is_builtin(&local_name) {
            analysis
                .diagnostics
                .push(shadows_builtin(file, &local_name, local_range.clone()));
        }
        let scope = tables.scopes.get_mut(&file).expect("scope for every file");
        if let Some((first_id, first)) = scope.names.get(&local_name) {
            let first = span(file, first.clone());
            let rename = format!(
                "`import {module} [{name} as other{}]`",
                capitalised(&local_name)
            );
            let diagnostic = if *first_id == id {
                let text = &program.files.get(file).text;
                Diagnostic::error("E0203", format!("`{local_name}` is imported twice"))
                    .primary(span(file, local_range), "imported again here")
                    .secondary(first, "first imported here")
                    .note("One import is enough: it makes the name available to the whole file.")
                    .suggest(
                        "remove the second import",
                        [Edit::delete(span(file, import_removal(text, &import)))],
                        Applicability::Mechanical,
                    )
            } else if analysis.def(*first_id).file == file {
                Diagnostic::error(
                    "E0203",
                    format!("`{local_name}` is both imported and declared in this file"),
                )
                .primary(span(file, local_range), "imported here")
                .secondary(first, "declared here")
                .note("Each name means one thing within a file, so an imported name can't also be declared.")
                .help(format!(
                    "rename the import with `as`: {rename}, or rename the declaration"
                ))
            } else {
                Diagnostic::error(
                    "E0203",
                    format!("two imports in this file are called `{local_name}`"),
                )
                .primary(span(file, local_range), "imported here")
                .secondary(first, "also imported here")
                .note("Each name means one thing within a file, so two imports can't bring in the same name.")
                .help(format!("rename one of the imports with `as`: {rename}"))
            };
            analysis.diagnostics.push(diagnostic);
            continue;
        }
        scope.names.insert(local_name, (id, local_range));
    }
}

/// An import path written with the source directory in front
/// (`src.lib.users`) or the extension at the end (`lib.users.sk8`): the
/// path as it should be, when that file exists.
fn path_habit(program: &Program, tables: &Tables, file: FileId, path: &[String]) -> Option<String> {
    let mut path = path;
    if let [first, rest @ ..] = path
        && !rest.is_empty()
        && source_dir(program, file).as_deref() == Some(first.as_str())
    {
        path = rest;
    }
    if let [rest @ .., last] = path
        && !rest.is_empty()
        && last == "sk8"
    {
        path = rest;
    }
    let corrected = path.join(".");
    let target = tables.module_files.get(&corrected)?;
    (!program.info(*target).is_test).then_some(corrected)
}

/// The name of the directory imports start from (`src`), worked out from
/// where `file` is and its import path.
fn source_dir(program: &Program, file: FileId) -> Option<String> {
    let info = program.info(file);
    let shown = program.files.get(file).name.replace('\\', "/");
    let own = format!("{}.sk8", info.module.replace('.', "/"));
    let root = shown.strip_suffix(&own)?.trim_end_matches('/');
    let name = root.rsplit('/').next()?;
    (!name.is_empty()).then(|| name.to_string())
}

/// An import from `module` with its moved names imported from the files
/// that have them now: `import @skate.http [Request, Status];` becomes
/// `import @skate.http [Request];` and `import @skate.http.status
/// [Status];`, each name written as it was (`Status as Code`). Every
/// moved name in one import gets this same edit, so applying one applies
/// them all.
fn split_moved_import(item: &SyntaxNode, module: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut moved: Vec<(&'static str, Vec<String>)> = Vec::new();
    for import in item.descendants().filter(|c| c.kind() == IMPORT_ITEM) {
        let written = import.text().to_string().trim().to_string();
        let name = import
            .children()
            .find(|c| c.kind() == NAME_REF)
            .map(|n| name_text(&n))
            .unwrap_or_default();
        match builtins::moved(module, &name) {
            Some((to, _)) => match moved.iter_mut().find(|(file, _)| *file == to) {
                Some((_, names)) => names.push(written),
                None => moved.push((to, vec![written])),
            },
            None => kept.push(written),
        }
    }
    let mut lines = Vec::new();
    if !kept.is_empty() {
        lines.push(format!("import {module} [{}];", kept.join(", ")));
    }
    for (to, names) in moved {
        lines.push(format!("import {to} [{}];", names.join(", ")));
    }
    lines.join("\n")
}

/// What deleting one imported name removes: the name and a comma next
/// to it, or the whole `import` line when it's the only name.
fn import_removal(text: &str, import: &SyntaxNode) -> Range<usize> {
    let items: Vec<SyntaxNode> = import
        .parent()
        .into_iter()
        .flat_map(|list| list.children().filter(|c| c.kind() == IMPORT_ITEM))
        .collect();
    let index = items.iter().position(|item| item == import);
    let own = trimmed_range(import);
    match index {
        Some(index) if index > 0 => trimmed_range(&items[index - 1]).end..own.end,
        Some(0) if items.len() > 1 => own.start..trimmed_range(&items[1]).start,
        _ => {
            let declaration = import
                .ancestors()
                .find(|a| a.kind() == IMPORT_DECL)
                .map_or(own, |decl| trimmed_range(&decl));
            let line_start = text[..declaration.start].rfind('\n').map_or(0, |at| at + 1);
            let rest = &text[declaration.end..];
            let line_end = rest.find('\n').map(|at| declaration.end + at + 1);
            match line_end {
                Some(end)
                    if text[line_start..declaration.start].trim().is_empty()
                        && text[declaration.end..end].trim().is_empty() =>
                {
                    line_start..end
                }
                _ => declaration,
            }
        }
    }
}

/// Marks every name an import would have introduced as poisoned.
fn poison_import(tables: &mut Tables, file: FileId, item: &SyntaxNode) {
    let scope = tables.scopes.get_mut(&file).expect("scope for every file");
    for import in item.descendants().filter(|c| c.kind() == IMPORT_ITEM) {
        let local = import
            .children()
            .find(|c| c.kind() == RENAME)
            .and_then(|rename| rename.children().find(|c| c.kind() == NAME))
            .or_else(|| import.children().find(|c| c.kind() == NAME_REF));
        if let Some(local) = local {
            scope.poisoned.insert(name_text(&local));
        }
    }
}

pub(crate) fn capitalised(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What another file can import from `target`, in the order it's
/// declared: never the names `target` imported itself, since imports
/// aren't passed on. Its exports, or, between the standard library's own
/// files, everything.
fn importable_names(
    analysis: &Analysis,
    scope: &FileScope,
    target: FileId,
    within_std: bool,
) -> Vec<String> {
    let mut defs: Vec<&Def> = scope
        .names
        .values()
        .map(|(id, _)| analysis.def(*id))
        .filter(|def| def.file == target && (def.exported || within_std))
        .collect();
    defs.sort_by_key(|def| def.name_range.start);
    defs.into_iter().map(|def| def.name.clone()).collect()
}

/// Whether `a` is a near miss for the unknown name `b`. Any one- or
/// two-letter name is one edit from many others, so a short name only
/// matches when it differs in case alone.
pub(crate) fn close_enough(a: &str, b: &str) -> bool {
    let length = b.chars().count();
    if length < 3 {
        return a != b && a.to_lowercase() == b.to_lowercase();
    }
    let limit = if length <= 4 { 1 } else { 2 };
    a != b && edit_distance(a, b) <= limit
}

pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(ca != *cb);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}
