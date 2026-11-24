//! E0772: a function written with the context first, where it now comes
//! last (decisions: *Fewer parameters, and the context last*).
//!
//! Every function the server calls is given the context last, so one
//! that doesn't need it leaves it off. Code written for the old order
//! would otherwise be an E0304 between two function types, or, for a
//! lambda whose parameters take their types from their place, errors
//! inside its body about a `Request` with no `db`. This says the
//! context moved, and the fix moves it: the parameters of the function
//! (and the arguments of each direct call to it), or the arguments of a
//! call written in the old order. A reorder isn't always provably safe,
//! so the fix is for review, never applied by `--write`.

use super::*;
use crate::collect::span;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// The parameter name that marks a function type as taking the context
/// last: every one the server calls says `context`.
const CONTEXT: &str = "context";

/// The function type among `ty`'s members (`(…) => …` or `((…) => …) |
/// null`) that takes the context last, after one parameter or more.
fn context_last(types: &crate::types::Types, ty: TypeId) -> Option<FnType> {
    types
        .members(ty)
        .into_iter()
        .find_map(|m| match types.kind(m) {
            TypeKind::Function(f)
                if f.params.len() >= 2
                    && f.params.last().is_some_and(|p| p.name == CONTEXT)
                    && f.params[0].name != CONTEXT =>
            {
                Some(f.clone())
            }
            _ => None,
        })
}

/// Whether `given`, of as many parameters as `wanted`, takes first the
/// `context` that `wanted` passes last: written in the old order.
pub(super) fn takes_context_first(given: &FnType, wanted: &FnType) -> bool {
    let n = wanted.params.len();
    n >= 2
        && given.params.len() == n
        && wanted.params[n - 1].name == CONTEXT
        && wanted.params[0].name != CONTEXT
        && given.params[0].name == CONTEXT
        && given.params[n - 1].name != CONTEXT
}

/// Edits that move the first of `nodes` to the end: each place takes the
/// text of the one after it, so what's between them stays.
fn rotate(file: FileId, nodes: &[SyntaxNode]) -> Vec<Edit> {
    let texts: Vec<String> = nodes.iter().map(|n| n.text().to_string()).collect();
    nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            Edit::replace(
                span(file, trimmed_range(node)),
                texts[(i + 1) % texts.len()].trim().to_string(),
            )
        })
        .collect()
}

/// The positional arguments of a call, when it has no named one.
fn positional(call: &SyntaxNode) -> Option<Vec<SyntaxNode>> {
    let list = call.children().find(|c| c.kind() == ARG_LIST)?;
    let args: Vec<SyntaxNode> = list.children().filter(|c| is_expr(c.kind())).collect();
    let named = list.children().any(|c| c.kind() == NAMED_ARG);
    (!named).then_some(args)
}

impl Checker<'_> {
    /// Whether `given` would fit `wanted` with its first parameter moved
    /// to the end, where it doesn't as written. A variable `wanted` still
    /// has open fits anything here: it's bound from the argument itself.
    fn fits_rotated(&mut self, given: &FnType, wanted: &FnType) -> bool {
        let n = wanted.params.len();
        if given.params.len() != n {
            return false;
        }
        // Named in the old order: the order is the mistake to report
        // first, whatever else is wrong with the function.
        let named = takes_context_first(given, wanted);
        let types = &mut self.sig.types;
        let mut fits =
            |want: TypeId, has: TypeId| !types.params_in(want).is_empty() || types.fits(want, has);
        let rest = (0..n - 1).all(|i| fits(wanted.params[i].ty, given.params[i + 1].ty));
        let context = named || fits(wanted.params[n - 1].ty, given.params[0].ty);
        let as_written = (0..n).all(|i| fits(wanted.params[i].ty, given.params[i].ty));
        let returns = named
            || wanted.ret == types.void
            || !types.params_in(wanted.ret).is_empty()
            || types.fits(given.ret, wanted.ret);
        // `{}` takes anything, so a context of `{}` can fit as written:
        // the names say which order it is.
        returns && rest && context && (!as_written || named)
    }

    /// E0772 in place of E0304, for a function given where one taking
    /// the context last is expected, which takes it first.
    pub(super) fn context_order_mismatch(
        &mut self,
        node: &SyntaxNode,
        found: TypeId,
        expected: TypeId,
    ) -> Option<Diagnostic> {
        let wanted = context_last(&self.sig.types, expected)?;
        let TypeKind::Function(given) = self.sig.types.kind(found).clone() else {
            return None;
        };
        if self.sig.types.involves_error(found) || !self.fits_rotated(&given, &wanted) {
            return None;
        }
        self.context_first_function(node, &given)
    }

    /// E0772 for a generic function given by name, in the old order,
    /// whose variables the type it's given where can't fix as written.
    pub(super) fn context_first_generic(
        &mut self,
        node: &SyntaxNode,
        given: TypeId,
        wanted: TypeId,
    ) -> Option<Diagnostic> {
        let TypeKind::Function(given) = self.sig.types.kind(given).clone() else {
            return None;
        };
        let TypeKind::Function(wanted) = self.sig.types.kind(wanted).clone() else {
            return None;
        };
        if !takes_context_first(&given, &wanted) {
            return None;
        }
        self.context_first_function(node, &given)
    }

    /// E0772 for `node`, a function that takes `given`'s parameters.
    fn context_first_function(&mut self, node: &SyntaxNode, given: &FnType) -> Option<Diagnostic> {
        let file = self.file();
        let at = trimmed_range(node);
        let written = node.text().to_string().trim().to_string();
        let first = &given.params[0];
        let takes = format!("{}: {}", first.name, self.sig.types.display(first.ty));
        let mut edits = Vec::new();
        let mut name = None;
        let mut called = false;
        if node.kind() == LAMBDA_EXPR {
            edits = self.rotated_params(file, node)?;
        } else if node.kind() == NAME_REF
            && let Some(Resolution::Def(id)) = self
                .analysis
                .resolution(file, name_range(node).start)
                .cloned()
        {
            let def = self.analysis.def(id).clone();
            if self.program.info(def.file).is_std {
                return None;
            }
            let lambda = self
                .decl(&def)?
                .children()
                .find(|c| c.kind() == LAMBDA_EXPR)?;
            edits = self.rotated_params(def.file, &lambda)?;
            let calls = self.rotated_calls(id, &def, given.params.len());
            called = !calls.is_empty();
            edits.extend(calls);
            name = Some(written.clone());
        } else if node.kind() == NAME_REF
            && let Some(Resolution::Local { range, .. }) = self
                .analysis
                .resolution(file, name_range(node).start)
                .cloned()
        {
            // A function bound in a block: `constant greet = (…) => …;`.
            // Its calls are found once it's fixed, as calls in the old
            // order.
            let root = node.ancestors().last()?;
            let declared = root
                .descendants()
                .find(|n| n.kind() == NAME && name_range(n) == range)?;
            let binding = declared.parent()?.parent()?;
            if binding.kind() != PARAM
                && let Some(lambda) = binding.children().find(|c| c.kind() == LAMBDA_EXPR)
            {
                edits = self.rotated_params(file, &lambda)?;
            }
            name = Some(written.clone());
        }
        let shown = name
            .as_ref()
            .map_or_else(|| "this function".to_string(), |name| format!("`{name}`"));
        let order: Vec<String> = given.params[1..]
            .iter()
            .chain(std::iter::once(first))
            .map(|p| p.name.clone())
            .collect();
        let diagnostic = Diagnostic::error(
            "E0772",
            format!("the context comes last now, but {shown} takes it first"),
        )
        .primary(span(file, at), format!("{shown} takes `{takes}` first"))
        .note("A function the server calls is given the context last, so one that doesn't use it can leave it off.");
        Some(if edits.is_empty() {
            diagnostic.help(format!("take the parameters as `({})`", order.join(", ")))
        } else {
            diagnostic.suggest(
                format!(
                    "take the context last, `({})`{}",
                    order.join(", "),
                    if called {
                        format!(", and pass it last where {shown} is called")
                    } else {
                        String::new()
                    }
                ),
                edits,
                Applicability::NeedsReview,
            )
        })
    }

    /// The edits that move a lambda's first parameter to the end, when
    /// it has two or more.
    fn rotated_params(&self, file: FileId, lambda: &SyntaxNode) -> Option<Vec<Edit>> {
        let list = lambda.children().find(|c| c.kind() == PARAM_LIST)?;
        let params: Vec<SyntaxNode> = list.children().filter(|c| c.kind() == PARAM).collect();
        (params.len() >= 2).then(|| rotate(file, &params))
    }

    /// The edits that move the first argument to the end in each direct
    /// call to `id` with `count` arguments, in any file of the project.
    fn rotated_calls(&self, id: DefId, def: &crate::Def, count: usize) -> Vec<Edit> {
        let mut roots: HashMap<FileId, SyntaxNode> = HashMap::new();
        for ((file, _), decl) in &self.decls {
            if !self.program.info(*file).is_std {
                roots
                    .entry(*file)
                    .or_insert_with(|| decl.ancestors().last().unwrap_or(decl.clone()));
            }
        }
        let uses: Vec<(FileId, Range<usize>)> = self
            .analysis
            .resolutions()
            .filter(|(_, range, r)| **r == Resolution::Def(id) && **range != def.name_range)
            .map(|(file, range, _)| (file, range.clone()))
            .collect();
        let mut edits = Vec::new();
        for (file, range) in uses {
            let Some(root) = roots.get(&file) else {
                continue;
            };
            let Some(name) = root
                .descendants()
                .find(|n| n.kind() == NAME_REF && trimmed_range(n) == range)
            else {
                continue;
            };
            let Some(call) = name.parent().filter(|c| c.kind() == CALL_EXPR) else {
                continue;
            };
            if let Some(args) = positional(&call).filter(|args| args.len() == count) {
                edits.extend(rotate(file, &args));
            }
        }
        edits
    }

    /// E0772 for a call written in the old order: its function takes the
    /// context last, and the first argument is the context. `params` are
    /// the parameters the arguments are for, with what's known of the
    /// call's variables put in. Reported, and the arguments checked
    /// loosely, when it is.
    pub(super) fn context_first_call(
        &mut self,
        callee: &str,
        params: &[FnParam],
        args: &[SyntaxNode],
    ) -> bool {
        let n = params.len();
        if n < 2
            || args.len() != n
            || params[n - 1].name != CONTEXT
            || params[0].name == CONTEXT
            || args.iter().any(|a| a.kind() == NAMED_ARG)
            || !matches!(
                args[0].kind(),
                NAME_REF | FIELD_EXPR | CALL_EXPR | OBJECT_EXPR
            )
        {
            return false;
        }
        let (first, context) = (params[0].ty, params[n - 1].ty);
        if !self.sig.types.params_in(first).is_empty() {
            return false;
        }
        let Some(given) = self.peek_type(&args[0]) else {
            return false;
        };
        // A record written out is a record of its own fields until it's
        // given a type, which only its place in the call would give it.
        let open = !self.sig.types.params_in(context).is_empty() || args[0].kind() == OBJECT_EXPR;
        if self.sig.types.involves_error(given)
            || self.sig.types.fits(given, first)
            || !(open || self.sig.types.fits(given, context))
        {
            return false;
        }
        let file = self.file();
        let names: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
        let callee = callee.trim();
        let diagnostic = Diagnostic::error(
            "E0772",
            format!("the context comes last now, but this call to `{callee}` passes it first"),
        )
        .primary(
            span(file, trimmed_range(&args[0])),
            format!(
                "the context, where the `{}: {}` goes",
                params[0].name,
                self.sig.types.display(first)
            ),
        )
        .note("A function the server calls is given the context last, so one that doesn't use it can leave it off.")
        .suggest(
            format!("pass the context last: `{callee}({})`", names.join(", ")),
            rotate(file, args),
            Applicability::NeedsReview,
        );
        self.analysis.diagnostics.push(diagnostic);
        for arg in args {
            let _ = self.infer(arg);
        }
        true
    }

    /// For a lambda whose parameters take their types from where it's
    /// given, written in the old order (`(context, request, response) =>
    /// …` where the context comes last): E0772, and the types its
    /// parameters would have in the new order, so its body is checked as
    /// meant rather than with a `Request` called `context`.
    pub(super) fn context_first_lambda(
        &mut self,
        node: &SyntaxNode,
        expected: &FnType,
    ) -> Option<Vec<TypeId>> {
        let n = expected.params.len();
        if n < 2 || expected.params[n - 1].name != CONTEXT || expected.params[0].name == CONTEXT {
            return None;
        }
        let list = node.children().find(|c| c.kind() == PARAM_LIST)?;
        let params: Vec<SyntaxNode> = list.children().filter(|c| c.kind() == PARAM).collect();
        if params.len() != n
            || params
                .iter()
                .any(|p| p.children().any(|c| c.kind() == TYPE_ANNOTATION))
        {
            return None;
        }
        let name = |p: &SyntaxNode| {
            p.children()
                .find(|c| c.kind().is_declaration_pattern())
                .map(|p| crate::collect::spelled(&p))
                .unwrap_or_default()
        };
        if name(&params[0]) != CONTEXT || name(&params[n - 1]) == CONTEXT {
            return None;
        }
        let file = self.file();
        let order: Vec<String> = params[1..]
            .iter()
            .chain(std::iter::once(&params[0]))
            .map(name)
            .collect();
        let diagnostic = Diagnostic::error(
            "E0772",
            "the context comes last now, but this function takes it first",
        )
        .primary(
            span(file, trimmed_range(&params[0])),
            format!(
                "`context` is where the `{}` is passed",
                expected.params[0].name
            ),
        )
        .note("A function the server calls is given the context last, so one that doesn't use it can leave it off.")
        .suggest(
            format!("take the context last: `({})`", order.join(", ")),
            rotate(file, &params),
            Applicability::NeedsReview,
        );
        self.analysis.diagnostics.push(diagnostic);
        Some(
            (0..n)
                .map(|i| expected.params[(i + n - 1) % n].ty)
                .collect(),
        )
    }
}
