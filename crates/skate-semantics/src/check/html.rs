//! Markup templates: `` html`<li>{user.name}</li>` `` and
//! `` xml`<loc>{url}</loc>` ``, one checker for both.
//!
//! `skate_html` parses the template in its grammar and says where each
//! interpolation and placeholder sits. Here each interpolation's value is
//! checked against what its place accepts and lowered: the template's own
//! markup (`Html` in an `html` template, `Xml` in an `xml` one) in element
//! content is inserted as markup; anything else, the other's markup
//! included, is shown as text and escaped for its place (`Escape`). The
//! parser's errors are mapped back into the file.

use super::templates::{Language, Placeholders, Source, place, read_interpolation_value, sources};
use super::type_args::Boundary;
use super::*;
use crate::ir::{TemplatePart, Test};
use skate_diagnostics::{Applicability, Diagnostic, Edit};
use skate_html::{Context, Grammar, HtmlError, Item, Loc, Resource, Segment};

impl Checker<'_> {
    /// The markup language a template's label names: `@skate.html`'s
    /// `html` or `@skate.xml`'s `xml`.
    pub(super) fn find_markup_label(&self, label: &SyntaxNode) -> Option<Language> {
        let file = self.file();
        let Some(Resolution::Def(def)) = self.analysis.resolution(file, name_range(label).start)
        else {
            return None;
        };
        let def = self.analysis.def(*def);
        match (
            def.name.as_str(),
            self.program.info(def.file).module.as_str(),
        ) {
            ("html", "@skate.html") => Some(Language::Html),
            ("xml", "@skate.xml") => Some(Language::Xml),
            _ => None,
        }
    }

    /// An `html` or `xml` template (`language`).
    pub(super) fn markup_template(&mut self, node: &SyntaxNode, language: Language) -> Expr {
        let grammar = match language {
            Language::Xml => Grammar::Xml,
            _ => Grammar::Html,
        };
        let sources = sources(node);
        // Each interpolation's value is checked whatever the HTML around
        // it, so its own mistakes are reported alongside the template's.
        let mut values: Vec<Option<(SyntaxNode, Expr)>> = sources
            .iter()
            .map(|source| match source {
                Source::Interpolation(interpolation) => {
                    let value = read_interpolation_value(interpolation)?;
                    let expr = self.infer(&value);
                    Some((value, expr))
                }
                _ => None,
            })
            .collect();
        let segments: Vec<Segment<'_>> = sources
            .iter()
            .map(|source| match source {
                Source::Text { text, .. } => Segment::Text(text),
                _ => Segment::Interpolation,
            })
            .collect();
        let parsed = skate_html::parse(&segments, grammar);
        if !parsed.errors.is_empty() {
            // An interpolation that isn't one expression has its own error,
            // whose fix (`\{`) is usually what was meant: `<style>p { … }`
            // isn't an interpolation in CSS, so it isn't reported as one.
            let unparsed = |segment: usize| {
                matches!(sources[segment], Source::Interpolation(_)) && values[segment].is_none()
            };
            for error in parsed
                .errors
                .iter()
                .filter(|e| !unparsed(e.primary.segment))
            {
                let diagnostic = self.html_error(node, &sources, &values, error);
                self.analysis.diagnostics.push(diagnostic);
            }
            return self.error_expr(node);
        }
        let span = self.span(self.file(), trimmed_range(node));
        let mut parts: Vec<TemplatePart> = Vec::new();
        let mut params = Placeholders::default();
        let mut failed = false;
        for item in parsed.items {
            let interpolation = match item {
                Item::Markup(text) => {
                    parts.push(TemplatePart::Text(text));
                    continue;
                }
                Item::Interpolation(interpolation) => interpolation,
            };
            match &sources[interpolation.segment] {
                Source::Interpolation(_) => match values[interpolation.segment].take() {
                    Some((value, expr)) => match self.check_html_interpolation(
                        &value,
                        expr,
                        &interpolation,
                        &mut params,
                        language,
                    ) {
                        Some(part) => parts.push(part),
                        None => failed = true,
                    },
                    None => failed = true,
                },
                Source::Placeholder(child, name)
                    if interpolation.context == Context::JsonScript =>
                {
                    let file = self.file();
                    self.analysis
                        .diagnostics
                        .push(errors::placeholder_in_json_script(
                            file,
                            trimmed_range(child),
                            name,
                        ));
                    failed = true;
                }
                Source::Placeholder(child, name) => {
                    let ty = if interpolation.context.is_content() {
                        self.markup_or_text(language)
                    } else if let Some(resource) = self.find_required_resource_url(&interpolation) {
                        resource
                    } else {
                        self.displayable()
                    };
                    failed |= !self.merge_placeholder(&mut params, name, ty, child);
                    parts.push(TemplatePart::Placeholder(
                        name.clone(),
                        Some(interpolation.slot()),
                    ));
                }
                Source::Text { .. } => {}
            }
        }
        if failed {
            return self.error_expr(node);
        }
        let record = self.sig.types.intern(TypeKind::Record(params.sorted()));
        let ty = language.ty(&mut self.sig.types, record);
        if record == self.sig.types.empty_record {
            return self.joined(node, parts, span, ty);
        }
        self.make(node, ExprKind::Template(parts), ty)
    }

    /// An interpolation's value, checked for its place and lowered.
    fn check_html_interpolation(
        &mut self,
        node: &SyntaxNode,
        value: Expr,
        interpolation: &skate_html::Interpolation,
        params: &mut Placeholders,
        language: Language,
    ) -> Option<TemplatePart> {
        if self.sig.types.involves_error(value.ty) {
            return None;
        }
        if interpolation.context == Context::JsonScript {
            return self.check_json_script_interpolation(node, value, interpolation);
        }
        if let Some(resource) = self.find_required_resource_url(interpolation) {
            let null = self.sig.types.null;
            let members = self.sig.types.members(value.ty);
            if !members.iter().all(|&m| m == resource || m == null) {
                let file = self.file();
                let shown = self.sig.types.display(value.ty);
                let written = node.text().to_string();
                self.analysis.diagnostics.push(errors::resource_url_needed(
                    file,
                    trimmed_range(node),
                    &shown,
                    &interpolation.element,
                    interpolation.attribute.as_deref().unwrap_or_default(),
                    written.trim(),
                    interpolation.resource == Resource::Assumed,
                ));
                return None;
            }
        }
        let in_text = interpolation.context.is_content();
        match self.as_markup(value, language) {
            Ok((markup, open)) if in_text => {
                for field in self.sig.types.fields(open).unwrap_or_default() {
                    if !self.merge_placeholder(params, &field.name, field.ty, node) {
                        return None;
                    }
                }
                Some(TemplatePart::Value(markup))
            }
            Ok(_) => {
                self.markup_misplaced(node, interpolation, language);
                None
            }
            Err(value) => {
                let slot = interpolation.slot();
                let text = self.html_text(value, node, slot.whole.is_some())?;
                let string = self.sig.types.string;
                let span = text.span;
                Some(TemplatePart::Value(Expr {
                    kind: ExprKind::Escape(Box::new(text), Box::new(slot)),
                    ty: string,
                    span,
                }))
            }
        }
    }

    /// `ResourceUrl`, when the interpolation starts a URL the page loads as
    /// its own (`<script src="{url}">`, a `<link href>` whose `rel` loads),
    /// which only it may fill; `None` anywhere else.
    fn find_required_resource_url(
        &mut self,
        interpolation: &skate_html::Interpolation,
    ) -> Option<TypeId> {
        let decl = self.sig.types.resource_url_decl?;
        (interpolation.context == Context::UrlWhole && interpolation.resource != Resource::No)
            .then(|| self.sig.types.intern(TypeKind::Named(decl, Vec::new())))
    }

    /// An interpolation that is a JSON `<script>`'s whole body: plain data,
    /// written by `Json.encode` and then escaped for the script.
    fn check_json_script_interpolation(
        &mut self,
        node: &SyntaxNode,
        value: Expr,
        interpolation: &skate_html::Interpolation,
    ) -> Option<TemplatePart> {
        let ty = self.sig.types.widen(value.ty);
        if let Some(problem) = self.not_data(ty, false, Boundary::Json) {
            let file = self.file();
            let shown = self.sig.types.display(ty);
            self.analysis
                .diagnostics
                .push(errors::not_data_in_json_script(
                    file,
                    trimmed_range(node),
                    &shown,
                    &format!("isn't plain data: {problem}"),
                ));
            return None;
        }
        let (def, _) = self.analysis.defs_named("Json.encode").find(|(_, d)| {
            self.program.info(d.file).module == "@skate.json"
                && matches!(d.kind, DefKind::Associated { .. })
        })?;
        let callee = *self.functions.get(&def)?;
        let span = value.span;
        let string = self.sig.types.string;
        let encoded = Expr {
            kind: ExprKind::Call {
                callee,
                // Written as the type the interpolation holds, as
                // `Json.encode(Type, value)` writes it: no more fields
                // than the code holding the value can read.
                args: vec![
                    Expr {
                        kind: ExprKind::TypeArg(ty),
                        ty,
                        span,
                    },
                    value,
                ],
            },
            ty: string,
            span,
        };
        Some(TemplatePart::Value(Expr {
            kind: ExprKind::Escape(Box::new(encoded), Box::new(interpolation.slot())),
            ty: string,
            span,
        }))
    }

    /// A value given to an HTML or XML placeholder by `fill`, and whether
    /// it's markup.
    pub(super) fn html_filling(
        &mut self,
        value: Expr,
        node: &SyntaxNode,
        language: Language,
    ) -> Option<(Expr, bool)> {
        match self.as_markup(value, language) {
            Ok((markup, _)) => Some((markup, true)),
            // The slot decides at render whether a `boolean` or `null`
            // leaves out an attribute.
            Err(value) => self.html_text(value, node, true).map(|text| (text, false)),
        }
    }

    /// `language`'s markup (`Html` or `Xml`, or an array of it, or either
    /// or `null`) as markup with its open placeholders; any other value
    /// back, the other language's markup included.
    fn as_markup(&mut self, value: Expr, language: Language) -> Result<(Expr, TypeId), Expr> {
        let span = value.span;
        let null = self.sig.types.null;
        let members = self.sig.types.members(value.ty);
        let others: Vec<TypeId> = members.iter().copied().filter(|&m| m != null).collect();
        let [only] = others.as_slice() else {
            return Err(value);
        };
        let (html, joined) = match self.sig.types.kind(*only).clone() {
            TypeKind::Array(item) => (item, true),
            _ => (*only, false),
        };
        let Some((found, open)) = Language::of(&self.sig.types, html) else {
            return Err(value);
        };
        if found != language || !language.is_markup() {
            return Err(value);
        }
        let join = |checker: &mut Self, value: Expr| -> Expr {
            if !joined {
                return value;
            }
            let empty = checker.empty_string(span);
            Expr {
                kind: ExprKind::PrimOp(PrimOp::TemplateJoin, vec![value, empty]),
                ty: html,
                span,
            }
        };
        if members.len() == 1 {
            return Ok((join(self, value), open));
        }
        // Either or `null`: `null` inserts nothing.
        let temp = self.new_local("markup", value.ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: value.ty,
            span,
        };
        let present = join(
            self,
            Expr {
                kind: ExprKind::Downcast(Box::new(local.clone())),
                ty: *only,
                span,
            },
        );
        let chosen = self.null_or(local, self.empty_string(span), present, html);
        Ok((self.in_block(temp, value, chosen), open))
    }

    /// A value as the text an HTML slot writes: a `string`; for a whole
    /// attribute, a `boolean` or `null` as is, and `T | null` keeping
    /// its `null` (both leave the attribute out).
    fn html_text(&mut self, value: Expr, node: &SyntaxNode, whole: bool) -> Option<Expr> {
        let null = self.sig.types.null;
        let members = self.sig.types.members(value.ty);
        let flag = |kind: &TypeKind| {
            matches!(
                kind,
                TypeKind::Bool | TypeKind::Literal(Lit::Bool(_)) | TypeKind::Null
            )
        };
        if !whole
            || !members.contains(&null) && !members.iter().all(|&m| flag(self.sig.types.kind(m)))
        {
            return self.shown_as_text(value, node);
        }
        if members.iter().all(|&m| flag(self.sig.types.kind(m))) {
            return Some(value);
        }
        // `T | null`: the text of a `T`, or `null`.
        let span = value.span;
        let rest = self
            .sig
            .types
            .union(members.into_iter().filter(|&m| m != null));
        let temp = self.new_local("value", value.ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: value.ty,
            span,
        };
        let present = Expr {
            kind: ExprKind::Downcast(Box::new(local.clone())),
            ty: rest,
            span,
        };
        let shown = self.shown_as_text(present, node)?;
        let string = self.sig.types.string;
        let ty = self.sig.types.union([string, null]);
        let absent = Expr {
            kind: ExprKind::Null,
            ty: null,
            span,
        };
        let chosen = self.null_or(local, absent, shown, ty);
        Some(self.in_block(temp, value, chosen))
    }

    /// `if (value is null) absent else present`.
    fn null_or(&mut self, value: Expr, absent: Expr, present: Expr, ty: TypeId) -> Expr {
        let span = value.span;
        let boolean = self.sig.types.boolean;
        Expr {
            kind: ExprKind::If(
                Box::new(Expr {
                    kind: ExprKind::TypeTest(Box::new(value), Test::Null),
                    ty: boolean,
                    span,
                }),
                Box::new(absent),
                Box::new(present),
            ),
            ty,
            span,
        }
    }

    /// `{ let temp = value; body }`.
    fn in_block(&mut self, temp: LocalId, value: Expr, body: Expr) -> Expr {
        let (span, ty) = (body.span, body.ty);
        Expr {
            kind: ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, value)],
                },
                Box::new(body),
            ),
            ty,
            span,
        }
    }

    fn empty_string(&self, span: SpanId) -> Expr {
        Expr {
            kind: ExprKind::Const(Const::String(String::new())),
            ty: self.sig.types.string,
            span,
        }
    }

    /// What an HTML or XML placeholder in element content accepts: its
    /// language's markup, or anything shown as text.
    pub(super) fn markup_or_text(&mut self, language: Language) -> TypeId {
        let empty = self.sig.types.empty_record;
        let markup = language.ty(&mut self.sig.types, empty);
        let displayable = self.displayable();
        self.sig.types.union([markup, displayable])
    }

    /// Whether a placeholder of this type takes markup.
    pub(super) fn takes_markup(&self, ty: TypeId) -> bool {
        self.sig
            .types
            .members(ty)
            .iter()
            .any(|&m| matches!(self.sig.types.kind(m), TypeKind::Html(_) | TypeKind::Xml(_)))
    }

    /// `language`'s markup given to a placeholder of its template that
    /// holds text: reported. Returns whether it reported.
    pub(super) fn markup_refused(
        &mut self,
        given: TypeId,
        wanted: TypeId,
        arg: &SyntaxNode,
        name: &str,
        language: Language,
    ) -> bool {
        let own =
            |checker: &Self, ty: TypeId| {
                checker.sig.types.members(ty).iter().any(|&m| {
                    Language::of(&checker.sig.types, m).is_some_and(|(l, _)| l == language)
                })
            };
        if !own(self, given) || own(self, wanted) {
            return false;
        }
        let file = self.file();
        let shown = self.sig.types.display(given);
        self.analysis
            .diagnostics
            .push(errors::markup_in_placeholder(
                file,
                trimmed_range(arg),
                &shown,
                name,
                language == Language::Xml,
            ));
        true
    }

    /// `Html` or `Xml` in an interpolation of its own template that holds
    /// text.
    fn markup_misplaced(
        &mut self,
        node: &SyntaxNode,
        interpolation: &skate_html::Interpolation,
        language: Language,
    ) {
        let file = self.file();
        let at = trimmed_range(node);
        let ty = if language == Language::Xml {
            "Xml"
        } else {
            "Html"
        };
        let diagnostic = match &interpolation.attribute {
            Some(attribute) => errors::markup_in_attribute(file, at, attribute, ty),
            None => errors::markup_in_text_only(file, at, &interpolation.element),
        };
        self.analysis.diagnostics.push(diagnostic);
    }

    /// A parser error as a diagnostic in the file.
    fn html_error(
        &self,
        node: &SyntaxNode,
        sources: &[Source],
        values: &[Option<(SyntaxNode, Expr)>],
        error: &HtmlError,
    ) -> Diagnostic {
        let file = self.file();
        let at = |loc: &Loc| crate::collect::span(file, place(sources, loc.segment, &loc.range));
        let mut diagnostic = Diagnostic::error(error.code, error.message.clone())
            .primary(at(&error.primary), error.label.clone());
        for (loc, label) in &error.secondary {
            diagnostic = diagnostic.secondary(at(loc), label.clone());
        }
        for note in &error.notes {
            diagnostic = diagnostic.note(note.clone());
        }
        let rewritten = error
            .data_help
            .as_ref()
            .and_then(|help| self.data_help(node, sources, values, help))
            .or_else(|| {
                error
                    .trigger_help
                    .as_ref()
                    .and_then(|help| trigger_help(node, sources, help))
            });
        let kept = error.helps.len() - usize::from(rewritten.is_some());
        for help in &error.helps[..kept] {
            diagnostic = diagnostic.help(help.clone());
        }
        if let Some(help) = rewritten {
            diagnostic = diagnostic.help(help);
        }
        if let Some(fix) = &error.fix {
            // Where an end tag belongs is a guess; the other fixes keep
            // the meaning the template plainly has.
            let applicability = if error.code == "E0620" {
                Applicability::NeedsReview
            } else {
                Applicability::Mechanical
            };
            let edits = fix
                .edits
                .iter()
                .map(|(loc, text)| Edit::replace(at(loc), text.clone()));
            diagnostic = diagnostic.suggest(fix.message.clone(), edits, applicability);
        }
        diagnostic
    }

    /// The help that shows a start tag rewritten to read each interpolation
    /// a client library would run from a `data-*` attribute:
    /// `<button data-name="{name}" x-on:click="greet($el.dataset.name)">`.
    /// `None` unless each interpolation is a name or a field path, which
    /// names its attribute, holding a `string` or a number, which an
    /// attribute can carry.
    fn data_help(
        &self,
        node: &SyntaxNode,
        sources: &[Source],
        values: &[Option<(SyntaxNode, Expr)>],
        help: &skate_html::DataHelp,
    ) -> Option<String> {
        let source = node.ancestors().last()?.text().to_string();
        let span = |loc: &Loc| place(sources, loc.segment, &loc.range);
        let tag = span(&help.tag.0).start..span(&help.tag.1).end;
        let types = &self.sig.types;
        // The edits, by where they start in the file, and the `data-*`
        // attributes, each once.
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut attributes: Vec<(String, String)> = Vec::new();
        for read in &help.reads {
            let (from, to) = read.replace.as_ref()?;
            let (value, expr) = values.get(read.interpolation)?.as_ref()?;
            let name = path_end(value)?;
            let written = source
                .get(place(sources, read.interpolation, &(0..0)))?
                .to_string();
            let attribute = data_attribute(&name);
            match attributes.iter().find(|(a, _)| *a == attribute) {
                Some((_, other)) if *other != written => return None,
                Some(_) => {}
                // Taken, or a name htmx reads as code (`hxVals` would be
                // `data-hx-vals`).
                None if help.attributes.contains(&attribute)
                    || skate_html::is_library_attribute(&attribute) =>
                {
                    return None;
                }
                None => attributes.push((attribute.clone(), written)),
            }
            let key = dataset_key(&attribute["data-".len()..]);
            let read_text = format!("{}.{key}", read.dataset);
            let read_text = if expr.ty == types.string {
                read_text
            } else if expr.ty == types.integer || expr.ty == types.float {
                format!("Number({read_text})")
            } else {
                return None;
            };
            edits.push((span(from).start..span(to).end, read_text));
        }
        let insert = span(&help.insert).start;
        let added: String = attributes
            .iter()
            .map(|(attribute, written)| format!(" {attribute}=\"{written}\""))
            .collect();
        edits.push((insert..insert, added));
        for prefix in &help.script_prefixes {
            let at = span(prefix).start;
            edits.push((at..at, "js:".into()));
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let mut out = String::new();
        let mut at = tag.start;
        for (range, text) in edits {
            if range.start < at || range.end > tag.end {
                return None;
            }
            out.push_str(source.get(at..range.start)?);
            out.push_str(&text);
            at = range.end;
        }
        out.push_str(source.get(at..tag.end)?);
        let what = if help.reads.len() == 1 {
            "the value in a `data-*` attribute"
        } else {
            "each value in a `data-*` attribute"
        };
        Some(format!("pass {what} and read it there:\n{out}"))
    }
}

/// The help that shows the start tag as written, twice, with its
/// `hx-trigger` value replaced by fixed text, choosing between them:
/// ``(isFast) ? html`<div hx-get="/clock" hx-trigger="every 1s">…</div>` : …``.
fn trigger_help(
    node: &SyntaxNode,
    sources: &[Source],
    help: &skate_html::TriggerHelp,
) -> Option<String> {
    let source = node.ancestors().last()?.text().to_string();
    let span = |loc: &Loc| place(sources, loc.segment, &loc.range);
    let (tag, value) = (
        span(&help.tag.0).start..span(&help.tag.1).end,
        span(&help.value.0).start..span(&help.value.1).end,
    );
    let before = source.get(tag.start..value.start)?;
    let after = source.get(value.end..tag.end)?;
    let write = |trigger: &str| format!("html`{before}{trigger}{after}{}`", help.rest);
    Some(format!(
        "write the trigger as fixed text, choosing between whole templates if it varies:\n(isFast) ? {} : {}",
        write("every 1s"),
        write("every 10s")
    ))
}

/// The last name of an interpolation that is a name or a field path
/// (`user.firstName`), which names its `data-*` attribute.
fn path_end(value: &SyntaxNode) -> Option<String> {
    match value.kind() {
        NAME_REF => Some(name_text(value)),
        FIELD_EXPR => {
            let mut children = value.children();
            let base = children.next()?;
            let name = children.next()?;
            let tokens_ok = value
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .all(|token| token.kind() == DOT || token.kind().is_trivia());
            if !tokens_ok || name.kind() != NAME_REF || children.next().is_some() {
                return None;
            }
            path_end(&base)?;
            Some(name_text(&name))
        }
        _ => None,
    }
}

/// A `data-*` attribute's name for a Skate name: `firstName` is
/// `data-first-name`.
fn data_attribute(name: &str) -> String {
    let mut out = String::from("data-");
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// What `dataset` calls a `data-*` attribute, from the name after
/// `data-`, as the HTML standard says: a `-` before a lowercase letter
/// is dropped and the letter uppercased (`first-name` is `firstName`).
fn dataset_key(name: &str) -> String {
    let mut out = String::new();
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '-' && next.is_ascii_lowercase() => {
                out.push(next.to_ascii_uppercase());
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}
