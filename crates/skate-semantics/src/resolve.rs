//! Resolves every name in every body: walks the code with a stack of
//! scopes (parameters, blocks, loop variables, `is` bindings, `match`
//! arms), applies the no-shadowing rule, and records what each name refers
//! to.
//!
//! While resolving a top-level constant or function it also notes which
//! top-level constants it reads and which top-level functions it calls, for
//! the cycle check.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};
use skate_syntax::SyntaxKind::*;
use skate_syntax::{Parse, SyntaxNode, trimmed_range};

use crate::collect::{
    FileScope, SHADOWING_NOTE, Tables, close_enough, declaration_key, name_range, name_text,
    pattern_names, self_type, shadows_builtin, span,
};
use crate::{Analysis, DefId, DefKind, Program, Resolution, builtins};

/// What a top-level definition's code needs while it's being computed.
#[derive(Debug, Default, Clone)]
pub(crate) struct Needs {
    /// Top-level constants it reads, with where.
    pub reads: Vec<(DefId, Range<usize>)>,
    /// Top-level functions it calls, with where.
    pub calls: Vec<(DefId, Range<usize>)>,
}

/// Resolves the names in the files of `parsed`, adding what each of
/// their definitions needs to `needs`.
pub(crate) fn resolve(
    program: &Program,
    parsed: &[(FileId, Parse)],
    tables: &Tables,
    analysis: &mut Analysis,
    needs: &mut HashMap<DefId, Needs>,
) {
    for (file, parse) in parsed {
        let info = program.info(*file);
        let mut resolver = Resolver {
            program,
            tables,
            analysis,
            file: *file,
            is_std: info.is_std,
            import_at: import_position(&program.files.get(*file).text, parse),
            scope: &tables.scopes[file],
            stack: Vec::new(),
            hidden: Vec::new(),
            local_types: Vec::new(),
            local_self_functions: HashMap::new(),
            in_type_decl: false,
            recording_locals: true,
            current: Vec::new(),
            depth: 0,
            loops: vec![0],
            needs: &mut *needs,
        };
        for item in parse.syntax_node().children() {
            resolver.item(&item);
        }
    }
}

/// Where a new import goes: after the last import, or at the top.
fn import_position(text: &str, parse: &Parse) -> usize {
    parse
        .syntax_node()
        .children()
        .filter(|c| c.kind() == IMPORT_DECL)
        .last()
        .map_or(0, |last| {
            let end = trimmed_range(&last).end;
            text[end..]
                .find('\n')
                .map_or(end, |newline| end + newline + 1)
        })
}

struct Resolver<'a> {
    program: &'a Program,
    tables: &'a Tables,
    analysis: &'a mut Analysis,
    file: FileId,
    is_std: bool,
    /// Where a new import goes in this file.
    import_at: usize,
    scope: &'a FileScope,
    /// Local scopes, innermost last: name → where it was declared.
    stack: Vec<HashMap<String, Range<usize>>>,
    /// The local scopes around a field's default, which it can't see:
    /// a name found here is reported as such rather than as unknown.
    hidden: Vec<HashMap<String, Range<usize>>>,
    /// The types declared in each local scope, innermost last.
    local_types: Vec<HashSet<String>>,
    /// Local `self` functions, by where their name is declared: the
    /// type they belong to.
    local_self_functions: HashMap<usize, String>,
    in_type_decl: bool,
    /// Off while declaring parameters and local types, which aren't
    /// recorded in `Analysis::locals`.
    recording_locals: bool,
    /// The top-level definitions whose code is being walked, and the
    /// lambda depth at which their code runs when they're computed or
    /// called (0 for values, 1 for functions).
    current: Vec<DefId>,
    depth: u32,
    /// How many loops surround the code being walked, one count for
    /// each function it's in (the file's top level first): a lambda's
    /// body is outside the loops around the lambda.
    loops: Vec<u32>,
    needs: &'a mut HashMap<DefId, Needs>,
}

impl Resolver<'_> {
    fn item(&mut self, item: &SyntaxNode) {
        match item.kind() {
            IMPORT_DECL => {}
            TYPE_DECL => {
                self.in_type_decl = true;
                for child in item.children().filter(|c| c.kind() != NAME) {
                    self.walk(&child);
                }
                self.in_type_decl = false;
            }
            BINDING_DECL => {
                self.current = self
                    .tables
                    .declared
                    .get(&declaration_key(self.file, item))
                    .cloned()
                    .unwrap_or_default();
                self.depth = 0;
                for child in item.children() {
                    if !child.kind().is_declaration_pattern() {
                        self.walk(&child);
                    }
                }
                self.current.clear();
            }
            _ => self.walk(item),
        }
    }

    /// The lambda depth at which the current definition's code runs.
    fn running_depth(&self) -> Option<u32> {
        let id = *self.current.first()?;
        match self.analysis.def(id).kind {
            DefKind::Value => Some(0),
            DefKind::Function => Some(1),
            _ => None,
        }
    }

    fn note_read(&mut self, target: DefId, range: Range<usize>, called: bool) {
        if self.running_depth() != Some(self.depth) {
            return;
        }
        let kind = self.analysis.def(target).kind.clone();
        for id in self.current.clone() {
            let entry = self.needs.entry(id).or_default();
            match (&kind, called) {
                (DefKind::Value, _) => entry.reads.push((target, range.clone())),
                (DefKind::Function, true) => entry.calls.push((target, range.clone())),
                _ => {}
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<Resolution> {
        for scope in self.stack.iter().rev() {
            if let Some(range) = scope.get(name) {
                return Some(Resolution::Local {
                    file: self.file,
                    range: range.clone(),
                });
            }
        }
        if let Some((id, _)) = self.scope.names.get(name) {
            return Some(Resolution::Def(*id));
        }
        if builtins::is_builtin(name)
            || self.scope.poisoned.contains(name)
            || (self.in_type_decl && name == "Self")
            || (self.is_std && name == "native")
        {
            return Some(Resolution::Builtin);
        }
        None
    }

    /// Declares a local name, reporting it if it shadows anything visible.
    fn declare(&mut self, name_node: &SyntaxNode) {
        let name = name_text(name_node);
        if name.starts_with('$') || name.is_empty() {
            return;
        }
        let range = name_range(name_node);
        let existing = self.lookup(&name);
        let same_scope = self
            .stack
            .last()
            .and_then(|scope| scope.get(&name))
            .cloned();
        if let Some(first) = same_scope {
            self.declared_twice(name_node, &name, first);
        } else if existing == Some(Resolution::Builtin) && builtins::is_builtin(&name) {
            self.analysis
                .diagnostics
                .push(shadows_builtin(self.file, &name, range.clone()));
        } else if let Some(existing) = existing {
            let mut diagnostic = Diagnostic::error(
                "E0208",
                format!("`{name}` is already declared, and Skate doesn't allow shadowing"),
            )
            .primary(span(self.file, range.clone()), "declared again here");
            diagnostic = match existing {
                Resolution::Local { file, range } => {
                    diagnostic.secondary(span(file, range), "first declared here")
                }
                Resolution::Def(id) => {
                    let def = self.analysis.def(id);
                    diagnostic.secondary(
                        span(def.file, def.name_range.clone()),
                        "already declared here",
                    )
                }
                // A name from a failed import, or `Self` in a type.
                Resolution::Builtin => diagnostic,
            };
            self.analysis
                .diagnostics
                .push(diagnostic.note(SHADOWING_NOTE).help(format!(
                    "choose another name, such as a more specific one than `{name}`"
                )));
        }
        if self.recording_locals && !self.is_std {
            self.analysis.locals.push((self.file, range.clone()));
        }
        if let Some(scope) = self.stack.last_mut() {
            scope.insert(name, range);
        }
    }

    /// A name declared again in the scope that declared it: not
    /// shadowing, just a second declaration. A name assigned before
    /// it's declared is in the scope too, at the assignment, which
    /// E0206 has already reported: declaring it after that is no second
    /// declaration.
    fn declared_twice(&mut self, second: &SyntaxNode, name: &str, first: Range<usize>) {
        let first = second
            .ancestors()
            .last()
            .and_then(|root| {
                root.descendants().find(|node| {
                    matches!(node.kind(), NAME | NAME_REF) && name_range(node) == first
                })
            })
            .expect("a local's declaration is in its file");
        if first.kind() == NAME_REF {
            return;
        }
        let in_params = |node: &SyntaxNode| node.ancestors().any(|a| a.kind() == PARAM);
        let first_binding = simple_binding(&first);
        let second_binding = simple_binding(second);
        let place = if in_params(&first) && in_params(second) {
            " in this parameter list"
        } else if first_binding.is_some() && second_binding.is_some() {
            " in this block"
        } else {
            ""
        };
        let mut diagnostic =
            Diagnostic::error("E0208", format!("`{name}` is declared twice{place}"))
                .primary(span(self.file, name_range(second)), "declared again here")
                .secondary(span(self.file, name_range(&first)), "first declared here")
                .note(
                    "Each name means one thing within its scope, so it's declared only once there.",
                )
                .help("choose another name for one of them");
        if let (Some((_, first_keyword)), Some((binding, second_keyword))) =
            (first_binding, second_binding)
        {
            // `constant x = 1; constant x = 2;` → `mutable x = 1; x = 2;`
            let mut edits = Vec::new();
            if first_keyword.kind() == CONSTANT_KW {
                edits.push(Edit::replace(
                    span(self.file, first_keyword.text_range().into()),
                    "mutable",
                ));
            }
            let declared_end = binding
                .children()
                .filter(|c| c.kind().is_declaration_pattern() || c.kind() == TYPE_ANNOTATION)
                .map(|c| trimmed_range(&c).end)
                .max()
                .unwrap_or(name_range(second).end);
            let start: usize = second_keyword.text_range().start().into();
            edits.push(Edit::replace(span(self.file, start..declared_end), name));
            diagnostic = diagnostic.suggest(
                "if the value changes, declare it once as `mutable` and assign to it",
                edits,
                Applicability::NeedsReview,
            );
        }
        self.analysis.diagnostics.push(diagnostic);
    }

    /// Declares a local pattern's names. `Type.name` only declares
    /// something at the top level of a file.
    fn declare_pattern(&mut self, pattern: &SyntaxNode) {
        for assoc in pattern
            .descendants()
            .filter(|node| node.kind() == ASSOC_PAT)
        {
            self.local_assoc(&assoc);
        }
        for name in pattern_names(pattern) {
            self.declare(&name);
        }
    }

    /// Declares a parameter's names, or a pattern's. A parameter belongs
    /// to a signature, which the caller often dictates, so it isn't a
    /// local the lint for unread names asks about.
    fn declare_parameter(&mut self, node: &SyntaxNode, pattern: bool) {
        let recording = std::mem::replace(&mut self.recording_locals, false);
        if pattern {
            self.declare_pattern(node);
        } else {
            self.declare(node);
        }
        self.recording_locals = recording;
    }

    fn local_assoc(&mut self, assoc: &SyntaxNode) {
        // `Row.make` in the block that declares the local type `Row`.
        if let Some(type_ref) = assoc.children().find(|c| c.kind() == NAME_REF)
            && self.is_local_type_here(&name_text(&type_ref))
        {
            self.name_ref(&type_ref, false);
            return;
        }
        let range = trimmed_range(assoc);
        let text = assoc.text().to_string();
        let type_name = assoc
            .children()
            .find(|c| c.kind() == NAME_REF)
            .map(|t| name_text(&t))
            .unwrap_or_default();
        let mut diagnostic = crate::collect::not_next_to_type(
            self.file,
            range.clone(),
            &format!("`{}`", text.trim()),
            &type_name,
            crate::collect::TypeHome::Block,
        );
        if let Some(name) = assoc.children().find(|c| c.kind() == NAME) {
            let name = name_text(&name);
            diagnostic = diagnostic.suggest(
                format!("use a plain name for a local value: `{name}`"),
                [Edit::replace(span(self.file, range), name)],
                Applicability::NeedsReview,
            );
        }
        self.analysis.diagnostics.push(diagnostic);
    }

    fn push(&mut self) {
        self.stack.push(HashMap::new());
        self.local_types.push(HashSet::new());
    }

    fn pop(&mut self) {
        self.stack.pop();
        self.local_types.pop();
    }

    /// Whether `name` is a type declared in the innermost local scope.
    fn is_local_type_here(&self, name: &str) -> bool {
        self.local_types
            .last()
            .is_some_and(|types| types.contains(name))
    }

    /// A `type` declared in a block: a local name, scoped like any other.
    fn local_type(&mut self, node: &SyntaxNode) {
        let Some(name) = node.children().find(|c| c.kind() == NAME) else {
            return;
        };
        // Declared before its body, so the type can refer to itself.
        let recording = std::mem::replace(&mut self.recording_locals, false);
        self.declare(&name);
        self.recording_locals = recording;
        if let Some(types) = self.local_types.last_mut() {
            types.insert(name_text(&name));
        }
        let saved = std::mem::replace(&mut self.in_type_decl, true);
        for child in node.children().filter(|c| c.kind() != NAME) {
            self.walk(&child);
        }
        self.in_type_decl = saved;
    }

    /// A local `constant name = (self: Type, …) => …`: like a top-level
    /// `self` function, it belongs where its type is declared.
    fn local_self_function(&mut self, node: &SyntaxNode, type_name: &str) {
        let Some(name) = node
            .children()
            .find(|c| c.kind() == IDENT_PAT)
            .and_then(|pattern| pattern.children().find(|c| c.kind() == NAME))
        else {
            return;
        };
        if self.is_local_type_here(type_name) {
            self.local_self_functions
                .insert(name_range(&name).start, type_name.to_string());
            return;
        }
        if crate::collect::type_variable(type_name).is_some() {
            self.analysis
                .diagnostics
                .push(crate::collect::generic_self_in_block(
                    self.file,
                    name_range(&name),
                    &name_text(&name),
                    type_name,
                ));
            return;
        }
        // An unknown type is reported where the annotation names it.
        if self.lookup(type_name).is_none() {
            return;
        }
        self.analysis
            .diagnostics
            .push(crate::collect::not_next_to_type(
                self.file,
                name_range(&name),
                "a `self` function",
                type_name,
                crate::collect::TypeHome::Block,
            ));
    }

    fn record(&mut self, range: Range<usize>, resolution: Resolution) {
        self.analysis.resolve(self.file, range, resolution);
    }

    /// Resolves a name reference; `called` when it's the callee of a call.
    fn name_ref(&mut self, node: &SyntaxNode, called: bool) {
        let name = name_text(node);
        let range = name_range(node);
        match self.lookup(&name) {
            // A local `self` function, like a top-level one, is only
            // called on a value.
            Some(Resolution::Local {
                range: declared, ..
            }) if self.local_self_functions.contains_key(&declared.start) => {
                let type_name = self.local_self_functions[&declared.start].clone();
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0211",
                        format!("`{name}` is a `self` function and can only be called on a value"),
                    )
                    .primary(span(self.file, range), "used as a plain name")
                    .secondary(span(self.file, declared), format!("declared with `self: {type_name}`"))
                    .note("A function whose first parameter is `self` is called with a dot: `value.name(…)`.")
                    .help(format!("call it on {}: `value.{name}(…)`", crate::check_errors::a_value(&type_name))),
                );
            }
            Some(resolution) => {
                if let Resolution::Def(id) = resolution {
                    self.note_read(id, range.clone(), called);
                }
                self.record(range, resolution);
            }
            None => self.unknown(node, &name, range),
        }
    }

    /// `total = 0;`: assigning to a name that was never declared (Python
    /// and PHP declare by assigning) is reported once, as such, and the
    /// name is then treated as declared so its other uses stay quiet.
    fn assignment(&mut self, node: &SyntaxNode) {
        let target = node
            .children()
            .next()
            .filter(|target| target.kind() == NAME_REF);
        let Some(target) = target else {
            return self.walk_children(node);
        };
        let name = name_text(&target);
        if self.lookup(&name).is_some() || self.scope.self_functions.contains_key(&name) {
            return self.walk_children(node);
        }
        for child in node.children().skip(1) {
            self.walk(&child);
        }
        // At the top level, the "only declarations" error covers it.
        let Some(scope) = self.stack.last_mut() else {
            return;
        };
        let range = name_range(&target);
        scope.insert(name.clone(), range.clone());
        let plain = node
            .children_with_tokens()
            .any(|element| element.kind() == EQ);
        let mut diagnostic = Diagnostic::error(
            "E0206",
            format!("`{name}` isn't declared: assigning doesn't declare a name in Skate"),
        )
        .primary(span(self.file, range.clone()), "assigned before it's declared")
        .note("Declare a name with `mutable` before assigning to it, or with `constant` if it never changes.");
        if plain {
            let at = trimmed_range(node).start;
            diagnostic = diagnostic.suggest(
                "declare it here",
                [Edit::insert(span(self.file, at..at), "mutable ")],
                Applicability::NeedsReview,
            );
        }
        self.analysis.diagnostics.push(diagnostic);
    }

    fn unknown(&mut self, node: &SyntaxNode, name: &str, range: Range<usize>) {
        if let Some(declared) = self.hidden.iter().rev().find_map(|scope| scope.get(name)) {
            self.analysis
                .diagnostics
                .push(crate::check::defaults::default_reads_local(
                    self.file,
                    node,
                    name,
                    declared.clone(),
                ));
            return;
        }
        if crate::check::defaults::reads_field(node, name) {
            if let Some(diagnostic) =
                crate::check::defaults::default_reads_field(self.file, node, name)
            {
                self.analysis.diagnostics.push(diagnostic);
            }
            return;
        }
        // A habit from another language (`set` for `Set`) says more than
        // a built-in type's `self` function of the same name.
        let habit = builtins::foreign(name).is_some();
        // A property elsewhere (`socket.request`) isn't offered: it's
        // read, not called, and a bare `request` is far more often a
        // parameter left out.
        let self_function = self.scope.self_functions.get(name).copied().or_else(|| {
            self.analysis
                .defs_named(name)
                .find(|(_, def)| {
                    matches!(
                        def.kind,
                        DefKind::SelfFunction {
                            property: false,
                            ..
                        }
                    )
                })
                .map(|(id, _)| id)
                .filter(|_| !habit)
        });
        if let Some(id) = self_function {
            let def = self.analysis.def(id).clone();
            let type_name = match &def.kind {
                DefKind::SelfFunction { type_name, .. } => type_name.clone(),
                _ => String::new(),
            };
            let mut diagnostic = Diagnostic::error(
                "E0211",
                format!("`{name}` is a `self` function and can only be called on a value"),
            )
            .primary(span(self.file, range), "used as a plain name")
            .secondary(
                span(def.file, def.name_range),
                format!("declared with `self: {type_name}`"),
            )
            .note(
                "A function whose first parameter is `self` is called with a dot: `value.name(…)`.",
            );
            let call = node
                .parent()
                .filter(|p| p.kind() == CALL_EXPR && p.first_child().as_ref() == Some(node));
            diagnostic = match (&call, call.as_ref().and_then(|c| self.method_call(c, name))) {
                (Some(call), Some(rewritten)) => diagnostic.suggest(
                    format!("call it on the first argument: `{rewritten}`"),
                    [Edit::replace(span(self.file, trimmed_range(call)), rewritten)],
                    Applicability::Mechanical,
                ),
                (Some(_), None) => {
                    diagnostic.help(format!("call it on {}: `value.{name}(…)`", crate::check_errors::a_value(&type_name)))
                }
                (None, _) => diagnostic.help(format!(
                    "a `self` function isn't a value; wrap it in a lambda: `(value: {type_name}) => value.{name}()`"
                )),
            };
            self.analysis.diagnostics.push(diagnostic);
            return;
        }
        let mut diagnostic = Diagnostic::error("E0206", format!("unknown name `{name}`"))
            .primary(span(self.file, range.clone()), "not declared or imported");
        // A declared name that reads the same, with a letter from another
        // script: the two are very hard to tell apart, so the message says
        // it.
        let visible: Vec<(&String, &Range<usize>)> = self
            .stack
            .iter()
            .flat_map(|scope| scope.iter())
            .chain(self.scope.names.iter().map(|(name, (_, at))| (name, at)))
            .collect();
        if let Some(other) =
            crate::lookalikes::lookalike(name, visible.iter().map(|(name, _)| name.as_str()))
            && let Some((_, at)) = visible.iter().find(|(n, _)| n.as_str() == other)
        {
            self.analysis.diagnostics.push(
                diagnostic
                    .secondary(
                        span(self.file, (*at).clone()),
                        format!(
                            "this is `{other}`: {}",
                            crate::lookalikes::what_differs(other, name)
                        ),
                    )
                    .note("The two look the same but are different names.")
                    .help(if skate_syntax::names::is_emoji_name(name) {
                        format!("write `{other}` here, or change the declaration to `{name}`")
                    } else {
                        format!(
                            "retype the declaration with the letters typed here, so it's `{name}`, or write `{other}` here"
                        )
                    }),
            );
            return;
        }
        // `x => …` in a `match`: the Rust habit of a catch-all binding.
        let arm_pattern = node
            .ancestors()
            .skip_while(|n| n.kind() != TYPE_PAT)
            .nth(1)
            .is_some_and(|n| n.kind() == MATCH_ARM);
        if arm_pattern && !name.starts_with(char::is_uppercase) {
            self.analysis.diagnostics.push(
                diagnostic
                    .note("A bare name in a `match` arm is a type the value is tested against. To match anything, write `else =>`; to test a type and name the value, write `name: Type =>`.")
                    .help("for any other value, write `else =>`. To use the value itself in the arm, refer to the `match`'s subject"),
            );
            return;
        }
        if let Some(label) = self.text_label(node, name) {
            self.analysis.diagnostics.push(
                diagnostic
                    .note("Bare backticks are the text template; there is no `text` label.")
                    .suggest(
                        "remove `text`",
                        [Edit::delete(span(self.file, label))],
                        Applicability::Mechanical,
                    ),
            );
            return;
        }
        let candidates = self.exporters(name);
        match candidates.as_slice() {
            [module] => {
                let at = self.import_at;
                diagnostic = diagnostic.suggest(
                    format!("import it from `{module}`"),
                    [Edit::insert(
                        span(self.file, at..at),
                        format!("import {module} [{name}];\n"),
                    )],
                    Applicability::Mechanical,
                );
            }
            [] => {
                let renamed = builtins::renamed_top_level(name)
                    .map(|(module, new)| (module, new, builtins::renamed_note(name, new)))
                    .or_else(|| builtins::renamed_type_anywhere(name));
                if let Some((module, new, note)) = renamed {
                    diagnostic = diagnostic.note(note);
                    let mut edits = Vec::new();
                    // Imported under the new name already, or not at all.
                    if self.lookup(new).is_none() {
                        let at = self.import_at;
                        edits.push(Edit::insert(
                            span(self.file, at..at),
                            format!("import {module} [{new}];\n"),
                        ));
                    }
                    edits.push(Edit::replace(span(self.file, range.clone()), new));
                    diagnostic = diagnostic.suggest(
                        format!("write `{new}`"),
                        edits,
                        Applicability::Mechanical,
                    );
                } else if let Some(foreign) = builtins::foreign(name) {
                    diagnostic = diagnostic.note(foreign.note);
                    if let Some((replacement, safe)) = foreign.replacement {
                        let applicability = if safe {
                            Applicability::Mechanical
                        } else {
                            Applicability::NeedsReview
                        };
                        diagnostic = diagnostic.suggest(
                            format!("write `{replacement}`"),
                            [Edit::replace(span(self.file, range.clone()), replacement)],
                            applicability,
                        );
                    }
                } else if let Some(similar) = self.similar(name) {
                    diagnostic = diagnostic.help(format!("did you mean `{similar}`?"));
                } else {
                    // A capitalised name is usually a type. A script
                    // without case doesn't say, so both are offered.
                    let first = name.chars().next().unwrap_or('_');
                    let declaration = if first.is_uppercase() {
                        format!("type {name} = {{ … }};")
                    } else if first.is_lowercase() || first == '_' {
                        format!("constant {name} = …;")
                    } else {
                        format!("constant {name} = …;` or `type {name} = {{ … }};")
                    };
                    diagnostic = diagnostic.help(format!(
                        "declare it before this use (`{declaration}`), or import it from the file that exports it: `import lib.file [{name}];`"
                    ));
                }
            }
            many => {
                diagnostic = diagnostic.help(format!(
                    "`{name}` is exported by several files; import it from one of: {}",
                    many.iter()
                        .map(|m| format!("`{m}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        self.analysis.diagnostics.push(
            diagnostic
                .note("Every name in a file is declared in it, imported by name, or built in."),
        );
    }

    /// `area(c, rest…)` written as `c.area(rest…)`, when `c` is simple
    /// enough that putting `.area(…)` after it can't change how it parses.
    fn method_call(&self, call: &SyntaxNode, name: &str) -> Option<String> {
        let args = call.children().find(|c| c.kind() == ARG_LIST)?;
        let first = args.children().next()?;
        let simple = match first.kind() {
            NAME_REF | PAREN_EXPR | CALL_EXPR | FIELD_EXPR | INDEX_EXPR | ARRAY_EXPR => true,
            // Not numbers: `1.area()` would read as a fraction.
            LITERAL => first
                .children_with_tokens()
                .any(|element| element.kind() == STRING),
            _ => false,
        };
        if !simple {
            return None;
        }
        let text = &self.program.files.get(self.file).text;
        let first_range = trimmed_range(&first);
        let tokens: Vec<_> = args
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .collect();
        let close = tokens.iter().rev().find(|token| token.kind() == R_PAREN)?;
        let comma = tokens.iter().find(|token| {
            token.kind() == COMMA && usize::from(token.text_range().start()) >= first_range.end
        });
        let rest = comma.map_or("", |comma| {
            text[usize::from(comma.text_range().end())..usize::from(close.text_range().start())]
                .trim()
                .trim_end_matches(',')
                .trim_end()
        });
        Some(format!("{}.{name}({rest})", &text[first_range]))
    }

    /// For `` text`…` ``, the label and any space up to the backtick:
    /// what removing the label deletes.
    fn text_label(&self, node: &SyntaxNode, name: &str) -> Option<Range<usize>> {
        let template = node.parent().filter(|p| p.kind() == TEMPLATE_LITERAL)?;
        if name != "text" {
            return None;
        }
        let start = template
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .find(|token| token.kind() == TEMPLATE_START)?;
        let range = name_range(node).start..usize::from(start.text_range().start());
        let between = &self.program.files.get(self.file).text[name_range(node).end..range.end];
        between.trim().is_empty().then_some(range)
    }

    /// The import paths of the files, other than this one, that export
    /// `name`.
    fn exporters(&self, name: &str) -> Vec<String> {
        let mut modules: Vec<String> = self
            .analysis
            .defs_named(name)
            .map(|(_, def)| def)
            .filter(|def| def.file != self.file)
            .filter(|def| def.exported || self.program.info(def.file).is_std)
            .filter(|def| {
                !matches!(
                    def.kind,
                    DefKind::SelfFunction { .. } | DefKind::Associated { .. }
                )
            })
            .map(|def| self.program.info(def.file).module.clone())
            .collect();
        modules.sort();
        modules.dedup();
        modules
    }

    fn similar(&self, name: &str) -> Option<String> {
        let mut visible: Vec<String> = self.stack.iter().flat_map(|s| s.keys().cloned()).collect();
        visible.extend(self.scope.names.keys().cloned());
        visible.extend(
            builtins::TYPES
                .iter()
                .chain(builtins::VALUES)
                .map(|s| s.to_string()),
        );
        visible.sort();
        visible
            .into_iter()
            .find(|candidate| close_enough(candidate, name))
    }

    fn walk_children(&mut self, node: &SyntaxNode) {
        for child in node.children() {
            self.walk(&child);
        }
    }

    fn walk(&mut self, node: &SyntaxNode) {
        match node.kind() {
            NAME_REF => self.name_ref(node, false),
            // An interpolation that isn't one expression was reported by
            // the parser, with `\{` as the fix: its words are likely CSS or
            // JSON, not names (the checker skips it too).
            TEMPLATE_INTERPOLATION if node.children().any(|c| c.kind() == ERROR) => {}
            ASSIGN_STMT => self.assignment(node),
            LAMBDA_EXPR => self.lambda(node),
            BLOCK_EXPR => {
                self.push();
                self.walk_children(node);
                self.pop();
            }
            TYPE_DECL => self.local_type(node),
            BINDING_DECL => {
                if let Some(type_name) = node
                    .children()
                    .find(|c| c.kind() == LAMBDA_EXPR)
                    .and_then(|value| self_type(&value))
                {
                    self.local_self_function(node, &type_name);
                }
                // A local declaration: its value can't see its own names.
                let patterns: Vec<SyntaxNode> = node
                    .children()
                    .filter(|c| c.kind().is_declaration_pattern())
                    .collect();
                for child in node.children() {
                    if !patterns.contains(&child) {
                        self.walk(&child);
                    }
                }
                for pattern in patterns {
                    self.declare_pattern(&pattern);
                }
            }
            IF_STMT | WHILE_STMT => {
                let looping = node.kind() == WHILE_STMT;
                // An `is` binding in the condition is visible in the block.
                self.push();
                self.enter_loop(looping);
                for child in node.children().filter(|c| c.kind() != ELSE_BRANCH) {
                    self.walk(&child);
                }
                self.leave_loop(looping);
                self.pop();
                if let Some(branch) = node.children().find(|c| c.kind() == ELSE_BRANCH) {
                    self.walk(&branch);
                }
            }
            FOR_STMT => {
                // Two when a Go habit wrote an index and an item
                // (`constant i, line`), which the parser reported: both
                // are declared, so their uses aren't reported again.
                let patterns: Vec<SyntaxNode> = node
                    .children()
                    .filter(|c| c.kind().is_declaration_pattern())
                    .collect();
                for child in node
                    .children()
                    .filter(|c| c.kind() != BLOCK_EXPR && !patterns.contains(c))
                {
                    self.walk(&child);
                }
                self.push();
                for pattern in &patterns {
                    self.declare_pattern(pattern);
                }
                if let Some(block) = node.children().find(|c| c.kind() == BLOCK_EXPR) {
                    self.enter_loop(true);
                    self.walk(&block);
                    self.leave_loop(true);
                }
                self.pop();
            }
            BREAK_EXPR | CONTINUE_EXPR => {
                if self.loops.last() == Some(&0) {
                    self.outside_loop(node);
                }
                self.walk_children(node);
            }
            TERNARY_EXPR => {
                let parts: Vec<SyntaxNode> = node.children().collect();
                self.push();
                for part in parts.iter().take(2) {
                    self.walk(part);
                }
                self.pop();
                for part in parts.iter().skip(2) {
                    self.walk(part);
                }
            }
            MATCH_EXPR => {
                for child in node.children() {
                    if child.kind() == MATCH_ARM {
                        self.push();
                        self.walk_children(&child);
                        self.pop();
                    } else {
                        self.walk(&child);
                    }
                }
            }
            BINDING_PAT => {
                for child in node.children().filter(|c| c.kind() != NAME) {
                    self.walk(&child);
                }
                if let Some(name) = node.children().find(|c| c.kind() == NAME) {
                    self.declare(&name);
                }
            }
            ARRAY_PAT | IDENT_PAT | REST_PAT
                if node.parent().is_some_and(|p| p.kind() == MATCH_ARM) =>
            {
                self.declare_pattern(node);
            }
            CALL_EXPR => {
                let mut children = node.children();
                if let Some(callee) = children.next() {
                    if callee.kind() == NAME_REF {
                        self.name_ref(&callee, true);
                    } else {
                        self.walk(&callee);
                    }
                }
                for child in children {
                    self.walk(&child);
                }
            }
            FIELD_EXPR => {
                // Only the object; the field name needs types.
                if let Some(object) = node.children().next() {
                    self.walk(&object);
                }
            }
            NAMED_ARG => {
                for child in node.children().skip(1) {
                    self.walk(&child);
                }
            }
            OBJECT_FIELD => {
                let has_value = node.children_with_tokens().any(|e| e.kind() == COLON);
                let mut children = node.children();
                if has_value {
                    children.next(); // the key
                }
                for child in children {
                    self.walk(&child);
                }
            }
            // A getter's function is code, run as the type's property: it
            // reads names as any function does, and `Self` has a meaning
            // only in the type's body, not in its code.
            RECORD_TYPE_GETTER | RECORD_TYPE_SETTER => {
                let saved_current = std::mem::replace(
                    &mut self.current,
                    self.tables
                        .declared
                        .get(&declaration_key(self.file, node))
                        .cloned()
                        .unwrap_or_default(),
                );
                let saved_depth = std::mem::replace(&mut self.depth, 0);
                for child in node.children().filter(|c| c.kind() != NAME) {
                    let in_code = child.kind() != TYPE_ANNOTATION;
                    let in_type = !in_code && self.in_type_decl;
                    let saved = std::mem::replace(&mut self.in_type_decl, in_type);
                    self.walk(&child);
                    self.in_type_decl = saved;
                }
                self.depth = saved_depth;
                self.current = saved_current;
            }
            RECORD_TYPE_FIELD | GENERIC_PARAM_LIST => {
                for child in node.children().filter(|c| c.kind() != NAME) {
                    if child.kind() == DEFAULT {
                        self.field_default(&child);
                    } else {
                        self.walk(&child);
                    }
                }
            }
            _ => self.walk_children(node),
        }
    }

    /// A field's default, `theme: string = 'light'`: code run wherever a
    /// value of the type is built or decoded without the field, so it
    /// sees the file's top level and nothing local to where the type is
    /// written.
    fn field_default(&mut self, node: &SyntaxNode) {
        let stack = std::mem::take(&mut self.stack);
        let hidden = std::mem::replace(&mut self.hidden, stack.clone());
        let in_type_decl = std::mem::replace(&mut self.in_type_decl, false);
        let current = std::mem::take(&mut self.current);
        let depth = std::mem::replace(&mut self.depth, 1);
        self.loops.push(0);
        self.push();
        self.walk_children(node);
        self.pop();
        self.loops.pop();
        self.depth = depth;
        self.current = current;
        self.in_type_decl = in_type_decl;
        self.hidden = hidden;
        self.stack = stack;
    }

    fn enter_loop(&mut self, looping: bool) {
        if looping && let Some(loops) = self.loops.last_mut() {
            *loops += 1;
        }
    }

    fn leave_loop(&mut self, looping: bool) {
        if looping && let Some(loops) = self.loops.last_mut() {
            *loops -= 1;
        }
    }

    /// E0519: `break` or `continue` with no loop around it, in a function
    /// or at a file's top level.
    fn outside_loop(&mut self, node: &SyntaxNode) {
        let keyword = if node.kind() == BREAK_EXPR {
            "break"
        } else {
            "continue"
        };
        let in_function = self.loops.len() > 1;
        let diagnostic = Diagnostic::error(
            "E0519",
            format!("`{keyword}` can only appear inside a loop"),
        )
        .primary(span(self.file, trimmed_range(node)), "not inside a loop")
        .note("`break` leaves the loop it's in and `continue` starts the loop's next iteration, so each needs a `for` or `while` around it. A lambda's body is a function of its own, outside any loop around the lambda.");
        self.analysis.diagnostics.push(if in_function {
            diagnostic
                .help("move it into the loop it belongs to, or use `return` to leave the function")
        } else {
            diagnostic.help("move it into the loop it belongs to")
        });
    }

    fn lambda(&mut self, node: &SyntaxNode) {
        self.depth += 1;
        self.loops.push(0);
        self.push();
        if let Some(params) = node.children().find(|c| c.kind() == PARAM_LIST) {
            for param in params.children().filter(|c| c.kind() == PARAM) {
                for child in param.children() {
                    match child.kind() {
                        TYPE_ANNOTATION | DEFAULT => self.walk(&child),
                        RENAME => {
                            if let Some(name) = child.children().find(|c| c.kind() == NAME) {
                                self.declare_parameter(&name, false);
                            }
                        }
                        _ => {}
                    }
                }
                let renamed = param.children().any(|c| c.kind() == RENAME);
                if !renamed
                    && let Some(pattern) =
                        param.children().find(|c| c.kind().is_declaration_pattern())
                {
                    self.declare_parameter(&pattern, true);
                }
            }
        }
        for child in node.children().filter(|c| c.kind() != PARAM_LIST) {
            self.walk(&child);
        }
        self.pop();
        self.loops.pop();
        self.depth -= 1;
    }
}

/// For the name in `constant x = …` / `mutable x = …` (a plain name,
/// not a pattern), the declaration and its keyword.
fn simple_binding(name: &SyntaxNode) -> Option<(SyntaxNode, skate_syntax::SyntaxToken)> {
    let pattern = name.parent().filter(|p| p.kind() == IDENT_PAT)?;
    let binding = pattern.parent().filter(|p| p.kind() == BINDING_DECL)?;
    let tokens = || {
        binding
            .children_with_tokens()
            .filter_map(|element| element.into_token())
    };
    if !tokens().any(|token| token.kind() == EQ) {
        return None;
    }
    let keyword = tokens().find(|token| matches!(token.kind(), CONSTANT_KW | MUTABLE_KW))?;
    Some((binding, keyword))
}

/// Notes project files nothing runs: the entrypoint never imports them
/// (directly or not), nor does a script, declared or one that exports
/// `main` for `skate run` to call from a checkout.
pub(crate) fn report_unreachable(program: &Program, tables: &Tables, analysis: &mut Analysis) {
    let Some(entry) = program.entrypoint else {
        return;
    };
    let mut reached: HashSet<FileId> = HashSet::new();
    let mut queue = vec![entry];
    queue.extend(program.scripts.iter().map(|(_, file)| *file));
    queue.extend(
        analysis
            .defs
            .iter()
            .filter(|def| def.name == "main" && def.exported)
            .map(|def| def.file),
    );
    while let Some(file) = queue.pop() {
        if reached.insert(file) {
            queue.extend(tables.imports.get(&file).into_iter().flatten().copied());
        }
    }
    for info in &program.infos {
        if info.is_std || info.is_test || reached.contains(&info.id) {
            continue;
        }
        let entry_name = program.files.get(entry).name.clone();
        analysis.diagnostics.push(
            Diagnostic::notice(
                "N0200",
                format!("`{}` isn't used: nothing imports it from the entrypoint", info.module),
            )
            .primary(span(info.id, 0..0), "not reachable")
            .note(format!(
                "Only files imported (directly or indirectly) from the entrypoint `{entry_name}` or a script are compiled by `skate serve` and built into a `.sk8r` by `skate build`; a script is a file that exports `main`, run by `skate run`."
            )),
        );
    }
}
