//! Route patterns written as literals, checked when the program is:
//! `Route.create('/entries/:id', type { id: integer })` and
//! `pages.add('GET', '/entries/:id', handleEntry)`.
//!
//! The pattern's syntax (URL Pattern, path part), its names against the
//! parameters' type (the type argument, or the handler's
//! `Request<{ … }>`), each field's shape (a repeated parameter fills an
//! array, an optional one takes its field's default), a group's prefix, and, for a
//! table the checker can read, conflicts between its routes. The runtime
//! checks the same for patterns built while the program runs.
//!
//! A table is read from its code: a chain of `add`, `addFile`, `addStep`
//! and `addRoutes` calls from `Routes.create`, where a group is written
//! in place or is the name of a top-level constant (in this file or
//! imported) whose value is one. The reader stops at anything else, and
//! what it read is what the conflict check judges and what `skate routes`
//! lists.

use super::*;
use crate::collect::span;
use crate::{ReadRoute, RouteTable};
use skate_diagnostics::{Applicability, Diagnostic, Edit};
use skate_route::{Pattern, PrefixProblem, Relation};

/// A table as read so far: its routes, and the steps a route added now
/// runs inside, outermost first.
#[derive(Debug, Default, Clone)]
struct Reading {
    routes: Vec<ReadRoute>,
    steps: Vec<Option<String>>,
    unread: Option<(FileId, Range<usize>)>,
    /// Whether the chain starts at `Routes.create`, so it's a table.
    created: bool,
}

/// The argument for a parameter, written in its place or by name.
fn argument(args: &[SyntaxNode], index: usize, name: &str) -> Option<SyntaxNode> {
    let named = args.iter().find_map(|arg| {
        (arg.kind() == NAMED_ARG
            && arg
                .children()
                .find(|c| c.kind() == NAME_REF)
                .is_some_and(|key| name_text(&key) == name))
        .then(|| arg.children().filter(|c| is_expr(c.kind())).last())
        .flatten()
    });
    named.or_else(|| {
        args.iter()
            .filter(|arg| arg.kind() != NAMED_ARG)
            .nth(index)
            .cloned()
    })
}

/// A function written by name, as a listing shows it.
fn written_name(node: &SyntaxNode) -> Option<String> {
    (node.kind() == NAME_REF).then(|| crate::collect::spelled(node))
}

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
pub(super) fn method_parts(call: &SyntaxNode) -> Option<(SyntaxNode, String)> {
    let field = call.children().find(|c| c.kind() == FIELD_EXPR)?;
    let base = field.children().find(|c| is_expr(c.kind()))?;
    let name = field.children().filter(|c| c.kind() == NAME_REF).last()?;
    Some((base, crate::collect::spelled(&name)))
}

impl Checker<'_> {
    /// A route's path as the checker can read it: a string literal, as
    /// [`literal_string`] reads it, or a text template whose every hole
    /// is an embedded file's `name` or `path` (`` `/{css.name}` ``), which
    /// is known when the program is compiled and so is folded here. A
    /// folded template has no offsets into its text.
    fn route_path(
        &self,
        file: FileId,
        node: &SyntaxNode,
    ) -> Option<(String, Range<usize>, Option<usize>)> {
        if node.kind() != TEMPLATE_LITERAL {
            return literal_string(node);
        }
        let mut path = String::new();
        for child in node.children() {
            match child.kind() {
                TEMPLATE_FRAGMENT => path.push_str(&templates::unescape(&child.text().to_string())),
                TEMPLATE_HOLE => {
                    let value = templates::hole_value(&child)?;
                    if value.kind() != FIELD_EXPR {
                        return None;
                    }
                    let base = value.children().find(|c| is_expr(c.kind()))?;
                    let property = value.children().filter(|c| c.kind() == NAME_REF).last()?;
                    let (embedded, _) = self.embedded_path_in(file, &base)?;
                    match name_text(&property).as_str() {
                        "path" => path.push_str(&embedded),
                        "name" => path.push_str(embedded.rsplit('/').next().unwrap_or(&embedded)),
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        Some((path, trimmed_range(node), None))
    }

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
        let Some((mut source, range, inner)) = self.route_path(self.file(), literal) else {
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
            } else if param.optional && field.default.is_none() {
                // Left out of the values when it matches nothing, so the
                // field takes its default.
                let shown = self.sig.types.display(ty);
                let example = if param.repeated {
                    format!("{}: {shown} = []", param.name)
                } else if self.sig.types.fits(self.sig.types.null, ty) {
                    format!("{}: {shown} = null", param.name)
                } else {
                    format!("{}: {shown} | null = null", param.name)
                };
                Some(format!(
                    "`:{}` may match nothing, so `{}` needs a default, such as `{example}`",
                    param.name, param.name,
                ))
            } else {
                None
            };
            if let Some(why) = shape {
                self.analysis.diagnostics.push(
                    Diagnostic::error("E0691", format!("`{}`'s `{}` doesn't fit `:{}`", shown, param.name, param.name))
                        .primary(span(file, at.clone()), why.clone())
                        .note("A repeated parameter (`:tag+`, `:tag*`) gives every segment it matched, and an optional one (`:slug?`, or one in an optional group) may match nothing, which leaves its field to take its default.")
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

    /// For `….add(method, pattern, …)` (or `addFile`) on a table the
    /// checker can read: whether this route conflicts with one already
    /// in it for the same method, a group's included.
    fn check_route_conflicts(
        &mut self,
        node: &SyntaxNode,
        method: &str,
        pattern: &Pattern,
        at: &Range<usize>,
    ) {
        let file = self.file();
        let Some((base, _)) = method_parts(node) else {
            return;
        };
        let before = self.read_table(file, &base, 0);
        // The nearest first, as the routes were added.
        for other in before.routes.iter().rev() {
            if other.method == method
                && let Ok(parsed) = skate_route::parse(&other.pattern)
                && pattern.relation(&parsed) == Relation::Conflict
            {
                let diagnostic = Diagnostic::error(
                    "E0692",
                    format!(
                        "the routes `{method} {}` and `{method} {}` conflict",
                        pattern.source, other.pattern
                    ),
                )
                .primary(span(file, at.clone()), "this route")
                .secondary(span(other.file, other.range.clone()), "and this one");
                let diagnostic = with_groups(diagnostic, other);
                self.analysis
                    .diagnostics
                    .push(conflict_advice(diagnostic, !other.via.is_empty()));
                return;
            }
        }
    }

    /// `routes.addRoutes(group, prefix = …)`: the prefix, when it's a
    /// literal, and, for tables the checker can read, each of the
    /// group's routes against the routes already here.
    pub(super) fn check_group_call(&mut self, node: &SyntaxNode, slots: &[Option<SyntaxNode>]) {
        let file = self.file();
        let prefix = match slots.get(2).and_then(Option::as_ref) {
            None => String::new(),
            Some(written) => {
                let Some((prefix, range, inner)) = literal_string(written) else {
                    return;
                };
                if let Err(problem) = skate_route::check_prefix(&prefix) {
                    let diagnostic = self.prefix_refusal(node, &prefix, &problem, range, inner);
                    self.analysis.diagnostics.push(diagnostic);
                    return;
                }
                prefix
            }
        };
        let Some(group_arg) = slots.get(1).and_then(Option::as_ref) else {
            return;
        };
        let Some((base, _)) = method_parts(node) else {
            return;
        };
        let before = self.read_table(file, &base, 0);
        let group = self.read_table(file, group_arg, 0);
        let group_name = written_name(group_arg);
        for route in &group.routes {
            let joined = skate_route::join_prefix(&prefix, &route.pattern);
            let Ok(pattern) = skate_route::parse(&joined) else {
                continue;
            };
            let Some(other) = before.routes.iter().rev().find(|other| {
                other.method == route.method
                    && skate_route::parse(&other.pattern)
                        .is_ok_and(|parsed| pattern.relation(&parsed) == Relation::Conflict)
            }) else {
                continue;
            };
            let method = &route.method;
            let adds = match &group_name {
                Some(name) => format!("`{name}` adds `{method} {joined}`"),
                None => format!("this group adds `{method} {joined}`"),
            };
            let added = if prefix.is_empty() {
                "from this route".to_string()
            } else {
                format!("from this route, under `{prefix}`")
            };
            let diagnostic = Diagnostic::error(
                "E0692",
                format!(
                    "the routes `{method} {}` and `{method} {joined}` conflict",
                    other.pattern
                ),
            )
            .primary(span(file, trimmed_range(group_arg)), adds)
            .secondary(
                span(other.file, other.range.clone()),
                "conflicting with this one",
            );
            let diagnostic = with_groups(diagnostic, other)
                .secondary(span(route.file, route.range.clone()), added);
            self.analysis
                .diagnostics
                .push(conflict_advice(diagnostic, true));
        }
    }

    /// E0765 for a prefix that isn't fixed segments starting with `/`.
    fn prefix_refusal(
        &self,
        node: &SyntaxNode,
        prefix: &str,
        problem: &PrefixProblem,
        range: Range<usize>,
        inner: Option<usize>,
    ) -> Diagnostic {
        let file = self.file();
        let note = "A prefix is the fixed start of every path in the group: it starts with `/`, doesn't end with one, and has no `:name`, `*` or `{…}`, since each route's parameters are checked where the route is added.";
        // The `, prefix = …` argument, from the comma before it.
        let whole_argument = || {
            let argument = node
                .descendants()
                .find(|d| d.kind() == NAMED_ARG && trimmed_range(d).contains(&range.start))?;
            let start = trimmed_range(&argument).start;
            let text = &self.program.files.get(file).text;
            let comma = text[..start].rfind(',')?;
            Some(comma..trimmed_range(&argument).end)
        };
        let replace = |fixed: &str, why: &str| {
            Diagnostic::error("E0765", format!("`{prefix}` can't be a prefix: {why}"))
                .primary(span(file, range.clone()), why.to_string())
                .note(note)
                .suggest(
                    format!("write `'{fixed}'`"),
                    [Edit::replace(
                        span(file, range.clone()),
                        format!("'{fixed}'"),
                    )],
                    Applicability::NeedsReview,
                )
        };
        let leave_out = |headline: String, label: &str| {
            let diagnostic = Diagnostic::error("E0765", headline)
                .primary(span(file, range.clone()), label.to_string())
                .note(note);
            match whole_argument() {
                Some(at) => diagnostic.suggest(
                    "leave `prefix` out to add the routes at their own paths",
                    [Edit::delete(span(file, at))],
                    Applicability::Mechanical,
                ),
                None => diagnostic.help("leave `prefix` out to add the routes at their own paths"),
            }
        };
        match problem {
            PrefixProblem::Empty => leave_out(
                "an empty prefix adds the routes at their own paths".to_string(),
                "no prefix",
            ),
            PrefixProblem::TrailingSlash if prefix.trim_end_matches('/').is_empty() => leave_out(
                format!("`{prefix}` can't be a prefix: it adds nothing but a `/`"),
                "only a `/`",
            ),
            PrefixProblem::NoLeadingSlash => {
                replace(&format!("/{prefix}"), "it doesn't start with `/`")
            }
            PrefixProblem::TrailingSlash => {
                replace(prefix.trim_end_matches('/'), "it ends with `/`")
            }
            PrefixProblem::Varying(at) => {
                let part = &prefix[at.clone()];
                let at = inner.map_or(range.clone(), |start| start + at.start..start + at.end);
                Diagnostic::error(
                    "E0765",
                    format!("`{prefix}` can't be a prefix: it has `{part}`, which matches more than one segment"),
                )
                .primary(span(file, at), format!("`{part}` here"))
                .note(note)
                .help(format!(
                    "write `{part}` in the pattern of each route in the group instead, `'{prefix}/…'`, and add the group with no prefix"
                ))
            }
            PrefixProblem::Invalid(error) => Diagnostic::error(
                "E0765",
                format!("`{prefix}` can't be a prefix: {}", error.message),
            )
            .primary(span(file, range.clone()), "not fixed segments")
            .note(note)
            .help("write the prefix as fixed segments, such as `'/admin'`"),
        }
    }

    /// Reads the table `expr` builds, in `file`, as far as its code can
    /// be followed without running it.
    fn read_table(&self, file: FileId, expr: &SyntaxNode, depth: usize) -> Reading {
        let unread = |node: &SyntaxNode| Reading {
            unread: Some((file, trimmed_range(node))),
            ..Reading::default()
        };
        // A constant can't hold itself, but a mistake in one shouldn't
        // loop here.
        if depth > 64 {
            return unread(expr);
        }
        match expr.kind() {
            PAREN_EXPR => {
                return match expr.children().find(|c| is_expr(c.kind())) {
                    Some(inner) => self.read_table(file, &inner, depth + 1),
                    None => unread(expr),
                };
            }
            NAME_REF => {
                let Some(Resolution::Def(id)) = self
                    .analysis
                    .resolution(file, name_range(expr).start)
                    .cloned()
                else {
                    return unread(expr);
                };
                let def = self.analysis.def(id).clone();
                if def.kind != DefKind::Value {
                    return unread(expr);
                }
                let value = self
                    .decl(&def)
                    .and_then(|decl| decl.children().filter(|c| is_expr(c.kind())).last());
                return match value {
                    Some(value) => self.read_table(def.file, &value, depth + 1),
                    None => unread(expr),
                };
            }
            CALL_EXPR => {}
            _ => return unread(expr),
        }
        let Some((base, name)) = method_parts(expr) else {
            return unread(expr);
        };
        if name == "create" && base.kind() == NAME_REF && name_text(&base) == "Routes" {
            return Reading {
                created: true,
                ..Reading::default()
            };
        }
        if !matches!(name.as_str(), "add" | "addFile" | "addStep" | "addRoutes") {
            return unread(expr);
        }
        let mut table = self.read_table(file, &base, depth + 1);
        let args = call_args(expr);
        // Where reading stopped: the argument that isn't a literal, or
        // the call when one is missing.
        let stop = |table: &mut Reading, argument: Option<&SyntaxNode>| {
            let at = argument.unwrap_or(expr);
            table.unread.get_or_insert((file, trimmed_range(at)));
        };
        match name.as_str() {
            "add" => {
                let method_arg = argument(&args, 0, "method");
                let pattern_arg = argument(&args, 1, "pattern");
                let method = method_arg.as_ref().and_then(literal_string);
                let pattern = pattern_arg.as_ref().and_then(literal_string);
                let handler = argument(&args, 2, "handler");
                match (method, pattern) {
                    (None, _) => stop(&mut table, method_arg.as_ref()),
                    (_, None) => stop(&mut table, pattern_arg.as_ref()),
                    (Some((method, _, _)), Some((pattern, range, _))) => {
                        table.routes.push(ReadRoute {
                            method,
                            pattern,
                            handler: handler.as_ref().and_then(written_name),
                            steps: table.steps.clone(),
                            file,
                            range,
                            via: Vec::new(),
                        });
                    }
                }
            }
            // A `GET` route at a fixed path, answered with the file.
            "addFile" => match argument(&args, 0, "path")
                .as_ref()
                .map(|p| (p, self.route_path(file, p)))
            {
                Some((_, Some((pattern, range, _)))) => table.routes.push(ReadRoute {
                    method: "GET".to_string(),
                    pattern,
                    handler: argument(&args, 1, "file")
                        .map(|file| file.text().to_string().trim().to_string()),
                    steps: table.steps.clone(),
                    file,
                    range,
                    via: Vec::new(),
                }),
                Some((path, None)) => stop(&mut table, Some(path)),
                None => stop(&mut table, None),
            },
            "addStep" => {
                let step = argument(&args, 0, "step");
                table.steps.push(step.as_ref().and_then(written_name));
            }
            _ => {
                let prefix_arg = argument(&args, 1, "prefix");
                let prefix = match &prefix_arg {
                    None => Some(String::new()),
                    Some(written) => literal_string(written)
                        .map(|(prefix, _, _)| prefix)
                        .filter(|prefix| skate_route::check_prefix(prefix).is_ok()),
                };
                let Some(group_arg) = argument(&args, 0, "group") else {
                    stop(&mut table, None);
                    return table;
                };
                let Some(prefix) = prefix else {
                    stop(&mut table, prefix_arg.as_ref());
                    return table;
                };
                let group = self.read_table(file, &group_arg, depth + 1);
                if let Some(unread) = group.unread {
                    table.unread.get_or_insert(unread);
                }
                for route in group.routes {
                    let mut via = route.via;
                    via.push((file, trimmed_range(&group_arg), prefix.clone()));
                    table.routes.push(ReadRoute {
                        pattern: skate_route::join_prefix(&prefix, &route.pattern),
                        steps: table.steps.iter().cloned().chain(route.steps).collect(),
                        via,
                        ..route
                    });
                }
            }
        }
        table
    }

    /// Every top-level route table in the program's own code, read: for
    /// `skate routes`.
    pub(super) fn collect_route_tables(&mut self) {
        let mut tables = Vec::new();
        for def in &self.analysis.defs {
            let info = self.program.info(def.file);
            if def.kind != DefKind::Value || info.is_std || info.is_test {
                continue;
            }
            let Some(value) = self
                .decl(def)
                .and_then(|decl| decl.children().filter(|c| is_expr(c.kind())).last())
            else {
                continue;
            };
            let read = self.read_table(def.file, &value, 0);
            if read.created {
                tables.push(RouteTable {
                    name: def.name.clone(),
                    file: def.file,
                    routes: read.routes,
                    unread: read.unread,
                });
            }
        }
        self.analysis.route_tables = tables;
    }
}

/// A label on each `addRoutes` a route came through.
fn with_groups(diagnostic: Diagnostic, route: &ReadRoute) -> Diagnostic {
    route
        .via
        .iter()
        .fold(diagnostic, |diagnostic, (file, range, prefix)| {
            let label = if prefix.is_empty() {
                "added with its group here".to_string()
            } else {
                format!("added under `{prefix}` here")
            };
            diagnostic.secondary(span(*file, range.clone()), label)
        })
}

/// E0692's note and fix, saying why groups don't keep their routes
/// apart when one of the two came through a group.
fn conflict_advice(diagnostic: Diagnostic, across_groups: bool) -> Diagnostic {
    let groups = if across_groups {
        " A group's routes join the table they're added to, so this holds across groups."
    } else {
        ""
    };
    diagnostic
        .note(format!("A path both could take would have no clear winner: neither pattern is more specific (a literal segment beats a parameter, a parameter beats a wildcard), and two parameters of different kinds at one position conflict.{groups}"))
        .help("make one more specific, with a literal segment, or remove one")
}
