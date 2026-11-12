//! Route patterns written as literals, checked when the program is:
//! `Route.create('/entries/:id', type { id: integer })` and
//! `pages.add('GET', '/entries/:id', handleEntry)`.
//!
//! The pattern's syntax (URL Pattern, path part), its names against the
//! parameters' type (the type argument, or the handler's
//! `Request<{ … }>`), each field's shape (a repeated parameter fills an
//! array, an optional one may be `null`), and, for a table written as one
//! chain of `add` calls, conflicts between its routes. The runtime checks
//! the same for patterns built while the program runs.

use super::*;
use crate::collect::span;
use skate_diagnostics::Diagnostic;
use skate_route::{Pattern, Relation};

/// Where a string literal's text is, for pointing into it: the literal's
/// range, and the offset of its first character when the text has no
/// escapes (so offsets in the value are offsets in the source).
fn literal_string(node: &SyntaxNode) -> Option<(String, Range<usize>, Option<usize>)> {
    if node.kind() != LITERAL {
        return None;
    }
    let text = node.text().to_string();
    let value = string_value(text.trim())?;
    let range = trimmed_range(node);
    let inner = (!text.contains('\\')).then_some(range.start + 1);
    Some((value, range, inner))
}

/// The arguments of a call node, in order.
fn call_args(call: &SyntaxNode) -> Vec<SyntaxNode> {
    call.children()
        .find(|c| c.kind() == ARG_LIST)
        .map(|list| {
            list.children()
                .filter(|c| is_expr(c.kind()) || c.kind() == NAMED_ARG)
                .collect()
        })
        .unwrap_or_default()
}

/// For a method call `base.name(…)`: the base and the name.
fn method_parts(call: &SyntaxNode) -> Option<(SyntaxNode, String)> {
    let field = call.children().find(|c| c.kind() == FIELD_EXPR)?;
    let base = field.children().find(|c| is_expr(c.kind()))?;
    let name = field.children().find(|c| c.kind() == NAME_REF)?;
    Some((base, name.text().to_string().trim().to_string()))
}

impl Checker<'_> {
    /// Checks a call to `Route.create` or `Routes`'s `add` whose pattern
    /// is a literal. `params` is the parameters' type as bound for the
    /// call; `pattern_at` and `method_at` index `slots`.
    pub(super) fn check_route_call(
        &mut self,
        node: &SyntaxNode,
        callee: &str,
        slots: &[Option<SyntaxNode>],
        params: Option<TypeId>,
    ) {
        let (pattern_at, method_at) = match callee {
            "Route.create" => (0, None),
            "add" => (2, Some(1)),
            // A fixed path, answering `GET` (and with it `HEAD`).
            "addFile" => {
                self.check_file_type(slots);
                (1, None)
            }
            // A request's path: a pattern up to any `?`, its query after.
            "Request.create" => (1, None),
            _ => return,
        };
        let Some(Some(literal)) = slots.get(pattern_at) else {
            return;
        };
        let Some((mut source, range, inner)) = literal_string(literal) else {
            return;
        };
        if callee == "Request.create"
            && let Some(at) = source.find('?')
        {
            source.truncate(at);
        }
        let file = self.file();
        let pattern = match skate_route::parse(&source) {
            Ok(pattern) => pattern,
            Err(error) => {
                let at = inner.map_or(range.clone(), |start| {
                    let at = start + error.at;
                    at..(at + 1).min(range.end - 1).max(at)
                });
                self.analysis.diagnostics.push(
                    Diagnostic::error("E0690", format!("`{source}` isn't a route pattern"))
                        .primary(span(file, at), error.message)
                        .note("A route's pattern is URL Pattern syntax for the path: `/entries/:id`, `:id(\\d+)`, `*`, `{/:slug}?`, `:tag+`.")
                        .help("correct the pattern; `skate explain E0690` lists the syntax"),
                );
                return;
            }
        };
        if let Some(params) = params {
            self.check_route_names(&pattern, params, &range, callee);
        }
        if callee == "addFile" {
            if let Some(varying) = pattern.first_varying() {
                let part = &source[varying.clone()];
                let at = inner.map_or(range.clone(), |start| {
                    start + varying.start..start + varying.end
                });
                let file_arg = slots.get(2).and_then(|s| s.as_ref());
                let named = file_arg
                    .and_then(|arg| self.embedded_path(arg))
                    .and_then(|(path, _)| path.rsplit('/').next().map(str::to_string));
                let whole = match &named {
                    Some(name) => source.replacen(part, name, 1),
                    None => source.replacen(part, "site.css", 1),
                };
                let file_text = file_arg.map_or("file".to_string(), |a| {
                    a.text().to_string().trim().to_string()
                });
                let help = match named {
                    Some(_) => format!("write the whole path: `.addFile('{whole}', {file_text})`"),
                    None => format!(
                        "write the whole path, with the file's own name in place of `{part}`: `.addFile('{whole}', {file_text})`"
                    ),
                };
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0694",
                        format!("`addFile` serves one file at one path, and `{source}` has `{part}`, which matches more than one"),
                    )
                    .primary(span(file, at), "this part matches more than one path")
                    .note("A file added with `addFile` is served at exactly the path written. To choose what to send from part of the path, use `add` with a handler.")
                    .help(help),
                );
                return;
            }
            self.check_route_conflicts(node, "GET", &pattern, &range);
            return;
        }
        if let Some(method_at) = method_at {
            let method = slots
                .get(method_at)
                .and_then(|s| s.as_ref())
                .and_then(literal_string)
                .map(|(m, _, _)| m);
            if let Some(method) = method {
                self.check_route_conflicts(node, &method, &pattern, &range);
            }
        }
    }

    /// The pattern's names against the type's fields, each field shaped
    /// for its parameter.
    fn check_route_names(
        &mut self,
        pattern: &Pattern,
        params: TypeId,
        at: &Range<usize>,
        callee: &str,
    ) {
        if self.sig.types.involves_error(params) {
            return;
        }
        let file = self.file();
        let fields = self.sig.types.fields(params).unwrap_or_default();
        let shown = self.sig.types.display(params);
        let whose = if callee == "add" {
            format!("the handler's `Request<{shown}>`")
        } else {
            format!("`{shown}`")
        };
        let names = pattern.params();
        for param in &names {
            let Some(field) = fields.iter().find(|f| f.name == param.name) else {
                let have: Vec<String> = fields.iter().map(|f| format!("`{}`", f.name)).collect();
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0691",
                        format!("`{}` has `:{}`, and {whose} has no field `{}`", pattern.source, param.name, param.name),
                    )
                    .primary(span(file, at.clone()), format!("`:{}` names no field", param.name))
                    .note("Each `:name` in a route's pattern is read into the field of that name, so the two must agree.")
                    .help(if have.is_empty() {
                        format!("add `{}: string` (or the type it holds) to the parameters' type", param.name)
                    } else {
                        format!("rename `:{}` to one of {}, or add the field", param.name, have.join(", "))
                    }),
                );
                continue;
            };
            let ty = field.ty;
            let inner = self.without_null(ty);
            let array = matches!(self.sig.types.kind(inner), TypeKind::Array(_));
            let shape = if param.repeated && !array {
                Some(format!(
                    "`:{}` repeats, so `{}` must be an array, such as `{}: string[]`",
                    param.name, param.name, param.name
                ))
            } else if param.optional && !self.sig.types.fits(self.sig.types.null, ty) {
                Some(format!(
                    "`:{}` may be absent, so `{}` must allow `null`, such as `{}: {} | null`",
                    param.name,
                    param.name,
                    param.name,
                    self.sig.types.display(ty)
                ))
            } else {
                None
            };
            if let Some(why) = shape {
                self.analysis.diagnostics.push(
                    Diagnostic::error("E0691", format!("`{}`'s `{}` doesn't fit `:{}`", shown, param.name, param.name))
                        .primary(span(file, at.clone()), why.clone())
                        .note("A repeated parameter (`:tag+`, `:tag*`) gives every segment it matched, and an optional one (`:slug?`, or one in an optional group) may match nothing.")
                        .help(why),
                );
            }
        }
        for field in &fields {
            if !names.iter().any(|p| p.name == field.name) {
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0691",
                        format!("{whose} has `{}`, and `{}` has no `:{}`", field.name, pattern.source, field.name),
                    )
                    .primary(span(file, at.clone()), format!("no `:{}` here", field.name))
                    .note("Each field of a route's parameters is read from the `:name` of the same name, so a field the pattern doesn't name would never have a value.")
                    .help(format!("add `:{}` to the pattern, or remove the field", field.name)),
                );
            }
        }
    }

    fn without_null(&mut self, ty: TypeId) -> TypeId {
        match self.sig.types.kind(ty).clone() {
            TypeKind::Union(members) => {
                let null = self.sig.types.null;
                let rest: Vec<TypeId> = members.into_iter().filter(|&m| m != null).collect();
                match rest.as_slice() {
                    [only] => *only,
                    _ => ty,
                }
            }
            _ => ty,
        }
    }

    /// For `….add(method, pattern, …)` at the end of a chain of `add`
    /// calls with literal methods and patterns: whether this route
    /// conflicts with one before it for the same method.
    fn check_route_conflicts(
        &mut self,
        node: &SyntaxNode,
        method: &str,
        pattern: &Pattern,
        at: &Range<usize>,
    ) {
        let file = self.file();
        let Some((mut base, _)) = method_parts(node) else {
            return;
        };
        while base.kind() == CALL_EXPR {
            let Some((next, name)) = method_parts(&base) else {
                break;
            };
            let args = call_args(&base);
            // `addFile(path, file)` is a `GET` route at a fixed path.
            let (earlier_method, earlier) = match name.as_str() {
                "add" => (
                    args.first().and_then(literal_string).map(|(m, _, _)| m),
                    args.get(1).and_then(literal_string),
                ),
                "addFile" => (
                    Some("GET".to_string()),
                    args.first().and_then(literal_string),
                ),
                _ => break,
            };
            if let (Some(earlier_method), Some((source, range, _))) = (earlier_method, earlier)
                && earlier_method == method
                && let Ok(other) = skate_route::parse(&source)
                && pattern.relation(&other) == Relation::Conflict
            {
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0692",
                        format!("the routes `{method} {}` and `{method} {source}` conflict", pattern.source),
                    )
                    .primary(span(file, at.clone()), "this route")
                    .secondary(span(file, range), "and this one")
                    .note("A path both could take would have no clear winner: neither pattern is more specific (a literal segment beats a parameter, a parameter beats a wildcard), and two parameters of different kinds at one position conflict.")
                    .help("make one more specific, with a literal segment, or remove one"),
                );
                return;
            }
            base = next;
        }
    }
}
