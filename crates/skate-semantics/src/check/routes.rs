//! Route patterns written as literals, checked when the program is:
//! `Route.create('/entries/:id', type { id: integer })` and
//! `pages.add('GET', '/entries/:id', handleEntry)`.
//!
//! The pattern's syntax (URL Pattern, path part), its names against the
//! parameters' type (the type argument, or the handler's
//! `Request<{ … }>`), each field's shape (a repeated parameter fills an
//! array, an optional one takes its field's default), and a group's
//! prefix: each a check of one call's own arguments. The runtime checks
//! the same for patterns built while the program runs. Whether two
//! routes of a table conflict is `finish`'s to say, as the program
//! loads, for every table however it was built.

use super::*;
use crate::collect::span;
use skate_diagnostics::{Applicability, Diagnostic, Edit};
use skate_route::{Pattern, PrefixProblem};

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

/// For a method call `base.name(…)`: the base and the name.
pub(super) fn method_parts(call: &SyntaxNode) -> Option<(SyntaxNode, String)> {
    let field = call.children().find(|c| c.kind() == FIELD_EXPR)?;
    let base = field.children().find(|c| is_expr(c.kind()))?;
    let name = field.children().filter(|c| c.kind() == NAME_REF).last()?;
    Some((base, crate::collect::spelled(&name)))
}

impl Checker<'_> {
    /// A route's path as the checker can read it: a string literal, as
    /// [`literal_string`] reads it, or a text template whose every
    /// interpolation is an embedded file's `name`, `path` or
    /// `toHashedPath(…)` (`` `/{css.name}` ``, `` `{css.toHashedPath()}` ``),
    /// which is known when the program is compiled and so is folded
    /// here. A folded template has no offsets into its text.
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
                TEMPLATE_INTERPOLATION => {
                    let value = templates::read_interpolation_value(&child)?;
                    if value.kind() == CALL_EXPR {
                        path.push_str(&self.hashed_path(file, &value)?);
                        continue;
                    }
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
    /// call; `pattern_at` indexes `slots`.
    pub(super) fn check_route_call(
        &mut self,
        callee: &str,
        slots: &[Option<SyntaxNode>],
        params: Option<TypeId>,
    ) {
        let pattern_at = match callee {
            "Route.create" => 0,
            "add" => 2,
            // A fixed path, answering `GET` (and with it `HEAD`).
            "addFile" => {
                self.check_file_type(callee, slots);
                1
            }
            // A request's path: a pattern up to any `?`, its query after.
            "Request.create" => 1,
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
                let written = literal.text().to_string().trim().to_string();
                let help = match named {
                    // A folded template has the file's name in it
                    // already: the part comes out, with its segment's `/`.
                    Some(_) if literal.kind() == TEMPLATE_LITERAL && written.contains(part) => {
                        let segment = format!("/{part}");
                        let fixed = if written.contains(&segment) {
                            written.replacen(&segment, "", 1)
                        } else {
                            written.replacen(part, "", 1)
                        };
                        format!(
                            "remove `{part}`, so the path is fixed: `.addFile({fixed}, {file_text})`"
                        )
                    }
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

    /// `routes.addRoutes(group, prefix = …)`: the prefix, when it's a
    /// literal.
    pub(super) fn check_group_call(&mut self, node: &SyntaxNode, slots: &[Option<SyntaxNode>]) {
        let Some(written) = slots.get(2).and_then(Option::as_ref) else {
            return;
        };
        let Some((prefix, range, inner)) = literal_string(written) else {
            return;
        };
        if let Err(problem) = skate_route::check_prefix(&prefix) {
            let diagnostic = self.prefix_refusal(node, &prefix, &problem, range, inner);
            self.analysis.diagnostics.push(diagnostic);
        }
    }
    /// `routes.addFiles(prefix, files, folder, …)`: the prefix (E0765) and
    /// the folder (E0781), each when it's a literal, in the words the
    /// runtime uses for one it's given while the program runs.
    pub(super) fn check_files_call(&mut self, slots: &[Option<SyntaxNode>]) {
        let file = self.file();
        let literal = |at: usize| {
            slots
                .get(at)
                .and_then(Option::as_ref)
                .and_then(literal_string)
        };
        if let Some((prefix, range, inner)) = literal(1)
            && let Err(problem) = skate_route::files::check_files_prefix(&prefix)
        {
            let (reason, help) = skate_route::files::describe_prefix_problem(&prefix, &problem);
            let at = match (&problem, inner) {
                (PrefixProblem::Varying(part), Some(start)) => start + part.start..start + part.end,
                _ => range,
            };
            let headline = if prefix.is_empty() {
                "`addFiles`' prefix can't be empty".to_string()
            } else {
                format!("`{prefix}` can't be a prefix: {reason}")
            };
            self.analysis.diagnostics.push(
                Diagnostic::error("E0765", headline)
                    .primary(span(file, at), reason)
                    .note("A prefix is the fixed start of every file's route: `/`, or fixed segments that start with `/` and don't end with one.")
                    .help(help),
            );
        }
        if let Some((folder, range, _)) = literal(3)
            && let Err(problem) = skate_route::files::check_folder(&folder)
        {
            let (reason, help) = problem.describe(&folder);
            let headline = if folder.is_empty() {
                "`addFiles`' folder can't be empty".to_string()
            } else {
                format!("`{folder}` can't be `addFiles`' folder: {reason}")
            };
            self.analysis.diagnostics.push(
                Diagnostic::error("E0781", headline)
                    .primary(span(file, range), reason)
                    .note("A file's route is its path with the folder and a `/` cut from the front, so the folder is written as the paths start.")
                    .help(help),
            );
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
}
