//! Templates: `` `Hello {name}` `` with interpolations, and `{$name}`
//! placeholders filled later by `.fill({ … })`.
//!
//! The template languages share this: a language parses its template
//! and decides what each interpolation and placeholder accepts (text here,
//! HTML in `html.rs`); interpolations, `+` and `join` merge unfilled
//! placeholders by name, and `fill` fills them.
//!
//! A text template with no unfilled placeholders is a `string` (`Text<{}>`),
//! built by joining its text and its interpolations' values as text. One
//! with placeholders is a `Text<{ … }>` value the VM keeps in parts until
//! it's rendered. HTML is the same with `Html<{ … }>`, and XML with
//! `Xml<{ … }>`.

use super::*;
use crate::ir::{Filling, TemplatePart};
use crate::types::Types;
use skate_syntax::names;

/// The template languages the compiler knows: bare backticks,
/// `@skate.html`'s `html`, `@skate.xml`'s `xml`, and `@skate.sql`'s
/// `sql`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Language {
    Text,
    Html,
    Xml,
    Sql,
}

impl Language {
    /// The language of a template type, and its unfilled placeholders.
    pub(super) fn of(types: &Types, ty: TypeId) -> Option<(Language, TypeId)> {
        match types.kind(ty) {
            TypeKind::Text(params) => Some((Language::Text, *params)),
            TypeKind::Html(params) => Some((Language::Html, *params)),
            TypeKind::Xml(params) => Some((Language::Xml, *params)),
            TypeKind::Sql(params) => Some((Language::Sql, *params)),
            _ => None,
        }
    }

    /// The type of this language's templates with these placeholders.
    pub(super) fn ty(self, types: &mut Types, params: TypeId) -> TypeId {
        match self {
            Language::Text => types.intern(TypeKind::Text(params)),
            Language::Html => types.intern(TypeKind::Html(params)),
            Language::Xml => types.intern(TypeKind::Xml(params)),
            Language::Sql => types.intern(TypeKind::Sql(params)),
        }
    }

    /// Whether its templates are markup, whose own language goes in as
    /// markup and every other is shown as text and escaped.
    pub(super) fn is_markup(self) -> bool {
        matches!(self, Language::Html | Language::Xml)
    }

    /// The label its templates are written with (`html`), or `` for
    /// bare backticks.
    pub(super) fn label(self) -> &'static str {
        match self {
            Language::Text => "",
            Language::Html => "html",
            Language::Xml => "xml",
            Language::Sql => "sql",
        }
    }

    /// What a template of this language is called in a message.
    pub(super) fn noun(self) -> &'static str {
        match self {
            Language::Text => "text",
            Language::Html => "HTML",
            Language::Xml => "XML",
            Language::Sql => "query",
        }
    }
}

/// A template's unfilled placeholders while they're merged by name, each
/// with where it came from, for a clash to point at both.
#[derive(Default)]
pub(super) struct Placeholders {
    pub fields: Vec<Field>,
    from: Vec<SyntaxNode>,
}

impl Placeholders {
    /// The placeholders in name order, as a template type holds them.
    pub(super) fn sorted(mut self) -> Vec<Field> {
        self.fields.sort_by(|a, b| a.name.cmp(&b.name));
        self.fields
    }
}

impl Checker<'_> {
    /// A text template.
    pub(super) fn text_template(&mut self, node: &SyntaxNode) -> Expr {
        let span = self.span(self.file(), trimmed_range(node));
        let string = self.sig.types.string;
        let mut parts: Vec<TemplatePart> = Vec::new();
        let mut params = Placeholders::default();
        let mut failed = false;
        for child in node.children() {
            match child.kind() {
                TEMPLATE_FRAGMENT => {
                    let raw = child.text().to_string();
                    let file = self.file();
                    let start = usize::from(child.text_range().start());
                    for (offset, letter) in string_escapes(&raw) {
                        let at = start + offset..start + offset + 2;
                        self.analysis
                            .lints
                            .push(crate::check_lints::template_backslash(file, at, letter));
                    }
                    parts.push(TemplatePart::Text(unescape(&raw)));
                }
                TEMPLATE_PLACEHOLDER => {
                    let name = child.text().to_string();
                    let name = name.trim_start_matches('{').trim_end_matches('}');
                    let name = names::normalized(name.trim_start_matches('$')).into_owned();
                    let displayable = self.displayable();
                    failed |= !self.merge_placeholder(&mut params, &name, displayable, &child);
                    parts.push(TemplatePart::Placeholder(name, None));
                }
                TEMPLATE_INTERPOLATION => {
                    let Some(value) = read_interpolation_value(&child) else {
                        continue;
                    };
                    let lowered = self.infer(&value);
                    // A text template in an interpolation is still being
                    // built, so its placeholders become this one's. A
                    // template of another language isn't: it is a finished
                    // thing being shown, so it has to be finished, and
                    // `shown_as_text` shows it as its own text. (A query's
                    // placeholders in particular are values it will bind,
                    // not text to insert.)
                    let language = Language::of(&self.sig.types, lowered.ty).map(|(l, _)| l);
                    if language == Some(Language::Text)
                        && let Some(open) = self.open_placeholders(lowered.ty)
                    {
                        for field in open {
                            failed |=
                                !self.merge_placeholder(&mut params, &field.name, field.ty, &value);
                        }
                        parts.push(TemplatePart::Value(lowered));
                        continue;
                    }
                    match self.shown_as_text(lowered, &value) {
                        Some(shown) => parts.push(TemplatePart::Value(shown)),
                        None => failed = true,
                    }
                }
                _ => {}
            }
        }
        if failed {
            return self.error_expr(node);
        }
        if params.fields.is_empty() {
            return self.joined_text(node, parts, span);
        }
        let record = self.sig.types.intern(TypeKind::Record(params.sorted()));
        let ty = self.sig.types.intern(TypeKind::Text(record));
        let _ = string;
        self.make(node, ExprKind::Template(parts), ty)
    }

    /// A template with no unfilled placeholders: its parts joined into a
    /// `string` (or, for `ty` `Html`, its markup).
    pub(super) fn joined_text(
        &mut self,
        node: &SyntaxNode,
        parts: Vec<TemplatePart>,
        span: SpanId,
    ) -> Expr {
        let string = self.sig.types.string;
        self.joined(node, parts, span, string)
    }

    pub(super) fn joined(
        &mut self,
        node: &SyntaxNode,
        parts: Vec<TemplatePart>,
        span: SpanId,
        ty: TypeId,
    ) -> Expr {
        let mut pieces: Vec<Expr> = Vec::new();
        let mut text = String::new();
        for part in parts {
            match part {
                TemplatePart::Text(t) => text.push_str(&t),
                TemplatePart::Value(value) => {
                    if !text.is_empty() {
                        pieces.push(self.string_const(std::mem::take(&mut text), span));
                    }
                    pieces.push(value);
                }
                // Only templates with no placeholders are joined, and a
                // selection is chosen by placeholders.
                TemplatePart::Placeholder(..)
                | TemplatePart::Select(_)
                | TemplatePart::Format { .. }
                | TemplatePart::Wrap(..) => {}
            }
        }
        if !text.is_empty() || pieces.is_empty() {
            pieces.push(self.string_const(text, span));
        }
        let mut pieces = pieces.into_iter();
        let first = pieces.next().expect("a piece");
        let joined = pieces.fold(first, |left, right| Expr {
            kind: ExprKind::PrimOp(PrimOp::Add, vec![left, right]),
            ty,
            span,
        });
        self.make(node, joined.kind, ty)
    }

    /// The type an unfilled placeholder has unless an annotation says more:
    /// anything a template can show, `{ @toString }`.
    pub(super) fn displayable(&mut self) -> TypeId {
        let void = self.sig.types.void;
        self.sig.types.intern(TypeKind::Record(vec![Field {
            name: "@toString".to_string(),
            ty: void,
            default: None,
        }]))
    }

    /// A template's unfilled placeholders, if it has any.
    pub(super) fn open_placeholders(&mut self, ty: TypeId) -> Option<Vec<Field>> {
        match Language::of(&self.sig.types, ty) {
            Some((_, params)) if params != self.sig.types.empty_record => {
                self.sig.types.fields(params)
            }
            _ => None,
        }
    }

    /// Adds a placeholder from `node`, merging one of the same name into
    /// one placeholder. Only a placeholder whose type no annotation gave
    /// (what its language accepts in general) gives way, to the other's
    /// type; two that were given different types clash (E0601), however
    /// the two types relate, since picking either would quietly change
    /// what the other's author declared. Returns whether it merged.
    pub(super) fn merge_placeholder(
        &mut self,
        params: &mut Placeholders,
        name: &str,
        ty: TypeId,
        node: &SyntaxNode,
    ) -> bool {
        let Some(index) = params.fields.iter().position(|f| f.name == name) else {
            params.fields.push(Field {
                name: name.to_string(),
                ty,
                default: None,
            });
            params.from.push(node.clone());
            return true;
        };
        let existing = params.fields[index].ty;
        if existing == ty {
            return true;
        }
        // A message's markup takes a template it puts its words in; a
        // placeholder of any other type would take one and leave its
        // `content` open, so the two can't be one placeholder.
        let wrapping = self.sig.types.is_wrapping(existing) || self.sig.types.is_wrapping(ty);
        let (old_general, new_general) = (
            self.general_placeholder(existing),
            self.general_placeholder(ty),
        );
        let merged = if wrapping {
            None
        } else if old_general && new_general {
            // Both are what HTML accepts in general, one in text and one in
            // an attribute: the attribute's, which can't take markup, wins.
            Some(if self.takes_markup(existing) {
                ty
            } else {
                existing
            })
        } else if new_general {
            self.sig.types.fits(existing, ty).then_some(existing)
        } else if old_general {
            self.sig.types.fits(ty, existing).then_some(ty)
        } else {
            None
        };
        if let Some(merged) = merged {
            if merged != existing {
                params.fields[index].ty = merged;
                params.from[index] = node.clone();
            }
            return true;
        }
        let (first, second) = (self.sig.types.display(existing), self.sig.types.display(ty));
        let first_at = trimmed_range(&params.from[index]);
        let file = self.file();
        self.analysis.diagnostics.push(errors::placeholder_clash(
            file,
            trimmed_range(node),
            first_at,
            name,
            &first,
            &second,
        ));
        false
    }

    /// Whether `ty` is an `html` template whose only placeholder is
    /// `content`, in element text, where a message's words can go.
    fn wraps_content(&mut self, ty: TypeId) -> bool {
        let Some((Language::Html, params)) = Language::of(&self.sig.types, ty) else {
            return false;
        };
        match self.sig.types.fields(params).as_deref() {
            Some([content]) => content.name == "content" && self.takes_markup(content.ty),
            _ => false,
        }
    }

    /// Whether a placeholder's type is the one no annotation gave: what
    /// its language accepts in general.
    fn general_placeholder(&mut self, ty: TypeId) -> bool {
        ty == self.displayable()
            || ty == self.markup_or_text(Language::Html)
            || ty == self.markup_or_text(Language::Xml)
            || ty == self.bindable_values()
    }

    /// The unfilled placeholders of a template of `language` (for HTML, also
    /// an array of pages, or either or `null`, as an interpolation takes
    /// them), or `None` when `ty` isn't one.
    fn same_language_open(&mut self, language: Language, ty: TypeId) -> Option<Vec<Field>> {
        let null = self.sig.types.null;
        let members: Vec<TypeId> = self
            .sig
            .types
            .members(ty)
            .into_iter()
            .filter(|&m| m != null)
            .collect();
        let [only] = members.as_slice() else {
            return None;
        };
        let template = match (language, self.sig.types.kind(*only).clone()) {
            (Language::Html | Language::Xml, TypeKind::Array(item)) => item,
            _ => *only,
        };
        match Language::of(&self.sig.types, template) {
            Some((found, params)) if found == language => {
                Some(self.sig.types.fields(params).unwrap_or_default())
            }
            _ => None,
        }
    }

    /// `ty` with each template in it finished: its placeholders taken
    /// away, to check it against what a placeholder was declared to take.
    fn finished_form(&mut self, ty: TypeId) -> TypeId {
        let empty = self.sig.types.empty_record;
        let members: Vec<TypeId> = self.sig.types.members(ty);
        let finished: Vec<TypeId> = members
            .into_iter()
            .map(|m| match self.sig.types.kind(m).clone() {
                TypeKind::Array(item) => match Language::of(&self.sig.types, item) {
                    Some((language, _)) => {
                        let item = language.ty(&mut self.sig.types, empty);
                        self.sig.types.intern(TypeKind::Array(item))
                    }
                    None => m,
                },
                _ => match Language::of(&self.sig.types, m) {
                    Some((language, _)) => language.ty(&mut self.sig.types, empty),
                    None => m,
                },
            })
            .collect();
        self.sig.types.union(finished)
    }

    /// A template with unfilled placeholders where one without is wanted:
    /// reported with the `fill` it needs. Returns whether it reported.
    pub(super) fn unrendered(&mut self, node: &SyntaxNode, found: TypeId, wanted: TypeId) -> bool {
        let finished = match Language::of(&self.sig.types, wanted) {
            Some((language, params)) if params == self.sig.types.empty_record => {
                Language::of(&self.sig.types, found).is_some_and(|(l, _)| l == language)
            }
            _ => false,
        };
        if !finished {
            return false;
        }
        let Some(open) = self.open_placeholders(found) else {
            return false;
        };
        let file = self.file();
        let names: Vec<String> = open.into_iter().map(|f| f.name).collect();
        let at = trimmed_range(node);
        let fill = fill_record(node).map(|record| record_insertion(&record, &names));
        // A page from `Page.create` is finished by `finish`, not by
        // filling `head` by hand.
        let finish =
            names.iter().any(|n| n == "head") && self.find_self_function(found, "finish").is_some();
        self.analysis
            .diagnostics
            .push(errors::unrendered(file, at, &names, fill, finish));
        true
    }

    /// `a + b` where either is a template with unfilled placeholders.
    pub(super) fn join_templates(
        &mut self,
        node: &SyntaxNode,
        left: Expr,
        right: Expr,
        right_node: &SyntaxNode,
    ) -> Expr {
        let mut params = Placeholders::default();
        let left_node = node
            .children()
            .find(|c| super::is_expr(c.kind()))
            .unwrap_or_else(|| node.clone());
        for (value, from) in [(&left, &left_node), (&right, right_node)] {
            for field in self.open_placeholders(value.ty).unwrap_or_default() {
                if !self.merge_placeholder(&mut params, &field.name, field.ty, from) {
                    return self.error_expr(node);
                }
            }
        }
        let record = self.sig.types.intern(TypeKind::Record(params.sorted()));
        let language = Language::of(&self.sig.types, left.ty).map_or(Language::Text, |(l, _)| l);
        let ty = language.ty(&mut self.sig.types, record);
        let kind = match language {
            Language::Sql => ExprKind::Sql(vec![
                crate::ir::SqlPart::Fragment(left),
                crate::ir::SqlPart::Fragment(right),
            ]),
            _ => ExprKind::Template(vec![TemplatePart::Value(left), TemplatePart::Value(right)]),
        };
        self.make(node, kind, ty)
    }

    /// `template.fill({ … })`: the placeholders it names given values they
    /// accept, each shown as text, and the rest left open. Given every
    /// one, the result is finished: a `string`, or a query or page with
    /// nothing left to fill. Whether it had to be finished is the type of
    /// where it goes, which reports what's still open (E0604).
    pub(super) fn fill_call(
        &mut self,
        node: &SyntaxNode,
        template: Expr,
        args: &[SyntaxNode],
    ) -> Expr {
        let function = "fill";
        let file = self.file();
        let language =
            Language::of(&self.sig.types, template.ty).map_or(Language::Text, |(l, _)| l);
        let open = self.open_placeholders(template.ty).unwrap_or_default();
        let [arg] = args else {
            self.check_args_loosely(args);
            let shape = open
                .iter()
                .map(|f| format!("{}: …", f.name))
                .collect::<Vec<_>>()
                .join(", ");
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &errors::Signature::new(function, &[("", &format!("{{ {shape} }}"))])
                    .called_as(super::callee_text(node, function)),
                args.len(),
                &[],
            ));
            return self.error_expr(node);
        };
        let values = self.infer(arg);
        let Some(given) = self.sig.types.fields(values.ty) else {
            if !self.sig.types.involves_error(values.ty) {
                let found = self.sig.types.display(values.ty);
                self.analysis.diagnostics.push(errors::render_needs_record(
                    file,
                    trimmed_range(arg),
                    &found,
                    &open.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
                ));
            }
            return self.error_expr(node);
        };
        let extra: Vec<String> = given
            .iter()
            .filter(|g| !open.iter().any(|p| p.name == g.name))
            .map(|g| g.name.clone())
            .collect();
        if !extra.is_empty() {
            self.analysis
                .diagnostics
                .push(errors::fill_keys(file, trimmed_range(arg), &extra));
            return self.error_expr(node);
        }
        let span = values.span;
        let record_ty = values.ty;
        let temp = self.new_local("values", record_ty, false);
        // Where the template's own placeholders come from, for a clash.
        let receiver = node
            .children()
            .find(|c| c.kind() == FIELD_EXPR)
            .and_then(|callee| callee.children().find(|c| super::is_expr(c.kind())))
            .unwrap_or_else(|| node.clone());
        // What's left open: what it wasn't given, and then the unfilled
        // placeholders of any template of its own language it was given,
        // merged by name as an interpolation merges them.
        let mut rest = Placeholders::default();
        for p in open
            .iter()
            .filter(|p| !given.iter().any(|g| g.name == p.name))
        {
            self.merge_placeholder(&mut rest, &p.name, p.ty, &receiver);
        }
        let mut filled = Vec::new();
        let mut failed = false;
        for (index, field) in given.iter().enumerate() {
            let wanted = open.iter().find(|p| p.name == field.name).map(|p| p.ty);
            // The field's value, when the record is written out.
            let at = arg
                .children()
                .filter(|c| c.kind() == OBJECT_FIELD)
                .find(|f| {
                    f.children()
                        .any(|c| c.kind() == NAME_REF && crate::collect::spelled(&c) == field.name)
                })
                .and_then(|f| f.children().filter(|c| super::is_expr(c.kind())).last())
                .unwrap_or(arg.clone());
            if language.is_markup()
                && let Some(wanted) = wanted
                && self.markup_refused(field.ty, wanted, &at, &field.name, language)
            {
                failed = true;
                continue;
            }
            // A translated message's markup, `Html<{ content: Html }>`:
            // filled with an `html` template whose `{$content}` the message
            // gives the words it wraps, so nothing the value brings stays
            // unfilled.
            if language == Language::Html
                && let Some(wanted) = wanted
                && self.sig.types.is_wrapping(wanted)
            {
                if !self.wraps_content(field.ty) {
                    let found = self.sig.types.display(field.ty);
                    self.analysis.diagnostics.push(errors::not_wrapping(
                        file,
                        trimmed_range(&at),
                        &field.name,
                        &found,
                    ));
                    failed = true;
                    continue;
                }
                filled.push(Filling {
                    name: field.name.clone(),
                    value: Expr {
                        kind: ExprKind::GetField(
                            Box::new(Expr {
                                kind: ExprKind::Local(temp),
                                ty: record_ty,
                                span,
                            }),
                            FieldRef {
                                index: index as u32,
                                name: field.name.clone(),
                            },
                        ),
                        ty: field.ty,
                        span,
                    },
                    markup: true,
                });
                continue;
            }
            // A template of the same language is put in as code, as in an
            // interpolation, and brings its unfilled placeholders. What the
            // placeholder was declared to take is checked against it as if
            // finished: `Html` takes any page, and its placeholders stay
            // open. (Finished text and pages are shown as they always were;
            // a query is never a value to bind, so even a finished one is
            // inserted.)
            let merging = self
                .same_language_open(language, field.ty)
                .filter(|open| !open.is_empty() || language == Language::Sql);
            let checked = match merging {
                Some(_) => self.finished_form(field.ty),
                None => field.ty,
            };
            if let Some(wanted) = wanted
                && !(merging.is_some() && self.general_placeholder(wanted))
                && !self.sig.types.fits(checked, wanted)
            {
                let (wanted, found) = (
                    self.sig.types.display(wanted),
                    self.sig.types.display(field.ty),
                );
                self.analysis.diagnostics.push(errors::mismatch(
                    file,
                    trimmed_range(&at),
                    &wanted,
                    &found,
                    Some(format!("`{{${}}}` is declared as `{wanted}`.", field.name)),
                    &errors::Expectation::default(),
                    errors::Shape::Other,
                ));
                failed = true;
                continue;
            }
            if let Some(brought) = &merging {
                for p in brought {
                    failed |= !self.merge_placeholder(&mut rest, &p.name, p.ty, &at);
                }
            }
            let read = Expr {
                kind: ExprKind::GetField(
                    Box::new(Expr {
                        kind: ExprKind::Local(temp),
                        ty: record_ty,
                        span,
                    }),
                    FieldRef {
                        index: index as u32,
                        name: field.name.clone(),
                    },
                ),
                ty: field.ty,
                span,
            };
            let filling = match (language, &merging) {
                (Language::Html | Language::Xml, _) => {
                    self.html_filling(read, arg, language)
                        .map(|(value, markup)| Filling {
                            name: field.name.clone(),
                            value,
                            markup,
                        })
                }
                // Text or a query of its own language, inserted as code.
                (_, Some(_)) => Some(Filling {
                    name: field.name.clone(),
                    value: read,
                    markup: true,
                }),
                (Language::Text, None) => self.shown_as_text(read, arg).map(|value| Filling {
                    name: field.name.clone(),
                    value,
                    markup: false,
                }),
                // Bound as it is: the placeholder's type said it can be.
                (Language::Sql, None) => Some(Filling {
                    name: field.name.clone(),
                    value: read,
                    markup: false,
                }),
            };
            match filling {
                Some(filling) => filled.push(filling),
                None => failed = true,
            }
        }
        if failed {
            return self.error_expr(node);
        }
        let record = self.sig.types.intern(TypeKind::Record(rest.sorted()));
        let ty = language.ty(&mut self.sig.types, record);
        let filled_template = Expr {
            kind: ExprKind::Render(Box::new(template), filled),
            ty,
            span,
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, values)],
                },
                Box::new(filled_template),
            ),
            ty,
        )
    }

    pub(super) fn string_const(&self, text: String, span: SpanId) -> Expr {
        Expr {
            kind: ExprKind::Const(Const::String(text)),
            ty: self.sig.types.string,
            span,
        }
    }

    /// A value as text, the way a template interpolation shows it; `None`
    /// (with a diagnostic) when its type can't be shown.
    pub(super) fn shown_as_text(&mut self, value: Expr, node: &SyntaxNode) -> Option<Expr> {
        let span = value.span;
        let string = self.sig.types.string;
        let ty = value.ty;
        if self.sig.types.involves_error(ty) {
            return None;
        }
        if ty == string {
            return Some(value);
        }
        let kind = self.sig.types.kind(ty).clone();
        match kind {
            // Literal unions of text are text.
            TypeKind::Literal(_)
            | TypeKind::Int(_)
            | TypeKind::Float(_)
            | TypeKind::Decimal
            | TypeKind::Bool
            | TypeKind::Null => {
                return Some(Expr {
                    kind: ExprKind::PrimOp(PrimOp::ToText, vec![value]),
                    ty: string,
                    span,
                });
            }
            // A template type shows its own text once it is finished: a
            // `string` (which is `Text<{}>`), the SQL a query will run
            // with `?` where each value is bound, the markup of a page.
            // The compiler provides these the way it provides `string`'s
            // and `boolean`'s `@toString`, since they are its own types
            // and have no file to declare a hook in. One with
            // placeholders still unfilled is not a finished thing to show:
            // in an interpolation of its own language it is merged into the
            // template being built, and anywhere else it is refused.
            TypeKind::Text(params)
            | TypeKind::Sql(params)
            | TypeKind::Html(params)
            | TypeKind::Xml(params)
                if params == self.sig.types.empty_record =>
            {
                return Some(Expr {
                    kind: ExprKind::PrimOp(PrimOp::ToText, vec![value]),
                    ty: string,
                    span,
                });
            }
            TypeKind::Named(..) => {
                if let Some(hook) = self.own_hook("@toString", ty) {
                    return Some(Expr {
                        kind: ExprKind::Call {
                            callee: hook.function,
                            args: vec![value],
                        },
                        ty: string,
                        span,
                    });
                }
            }
            TypeKind::Param(param) if self.bound_hooks(param).iter().any(|h| h == "@toString") => {
                return Some(Expr {
                    kind: ExprKind::CallHook {
                        hook: "@toString".to_string(),
                        args: vec![value],
                    },
                    ty: string,
                    span,
                });
            }
            TypeKind::Union(_) => return self.union_to_text(value, node),
            _ => {}
        }
        let file = self.file();
        let shown = self.sig.types.display(ty);
        if matches!(kind, TypeKind::Named(decl, _) if Some(decl) == self.sig.types.secret_decl) {
            let value = node.text().to_string().trim().to_string();
            self.analysis.diagnostics.push(errors::secret_shown(
                file,
                trimmed_range(node),
                &value,
                &shown,
            ));
            return None;
        }
        let label = match kind {
            TypeKind::Named(..) => format!("`{shown}` has no `@toString`"),
            _ => format!("this is `{shown}`"),
        };
        let hint = match kind {
            TypeKind::Array(item) => self.array_hint(node, item),
            TypeKind::Text(params)
            | TypeKind::Sql(params)
            | TypeKind::Html(params)
            | TypeKind::Xml(params) => self.unfilled_hint(&kind, params),
            _ => kind_hint(&kind, &shown),
        };
        self.analysis.diagnostics.push(errors::not_shown(
            file,
            trimmed_range(node),
            &shown,
            &label,
            &hint,
        ));
        None
    }

    /// What to put in an interpolation that holds a template with
    /// placeholders still unfilled. Only a text template's are merged into the
    /// interpolation's own (it is the same language, so it is still being
    /// built); every other template is a finished thing being shown, and
    /// has to be finished.
    fn unfilled_hint(&mut self, kind: &TypeKind, params: TypeId) -> String {
        let names: Vec<String> = self
            .sig
            .types
            .fields(params)
            .unwrap_or_default()
            .into_iter()
            .map(|field| format!("{}: …", field.name))
            .collect();
        let names = names.join(", ");
        match kind {
            // A query's placeholders are values it binds, which is why
            // they can't be the enclosing template's to fill.
            TypeKind::Sql(_) => format!(
                "a query binds the values its placeholders name, so fill them on the query: `{{query.fill({{ {names} }})}}`"
            ),
            TypeKind::Html(_) | TypeKind::Xml(_) => {
                format!("fill its placeholders before showing it: `{{markup.fill({{ {names} }})}}`")
            }
            _ => {
                format!("fill its placeholders before showing it: `{{text.fill({{ {names} }})}}`")
            }
        }
    }

    /// Whether a value of this type can be shown in an interpolation at
    /// all: what `shown_as_text` accepts, without lowering anything.
    fn showable(&mut self, ty: TypeId) -> bool {
        match self.sig.types.kind(ty).clone() {
            TypeKind::Literal(_)
            | TypeKind::Int(_)
            | TypeKind::Float(_)
            | TypeKind::Decimal
            | TypeKind::Bool
            | TypeKind::Null => true,
            TypeKind::Text(params)
            | TypeKind::Sql(params)
            | TypeKind::Html(params)
            | TypeKind::Xml(params) => params == self.sig.types.empty_record,
            TypeKind::Named(..) => self.own_hook("@toString", ty).is_some(),
            TypeKind::Param(param) => self.bound_hooks(param).iter().any(|h| h == "@toString"),
            TypeKind::Union(_) => {
                let members = self.sig.types.members(ty);
                members.into_iter().all(|member| self.showable(member))
            }
            _ => false,
        }
    }

    /// What to put in an interpolation that holds an array. Joining the
    /// items is the fix, but `join` belongs to `string[]` alone, so items
    /// that aren't text have to be turned into text first -- and items that
    /// can't be shown at all leave no code to suggest.
    fn array_hint(&mut self, node: &SyntaxNode, item: TypeId) -> String {
        let written = node.text().to_string();
        let written = written.trim();
        let string = self.sig.types.string;
        if self.sig.types.fits(item, string) {
            return format!("join the items into text first: `{{{written}.join(', ')}}`");
        }
        if self.showable(item) {
            let each = self.free_name();
            return format!(
                "turn each item into text, then join them: `{{{written}.map(({each}) => `{{{each}}}`).join(', ')}}`"
            );
        }
        let shown = self.sig.types.display(item);
        format!(
            "show the items you need in interpolations of their own: `{shown}` can't be shown in an interpolation either, so there is nothing to join"
        )
    }

    /// A name for the suggested lambda's parameter that the function
    /// doesn't already use: Skate has no shadowing, so a suggestion
    /// written with a name that's taken wouldn't compile.
    fn free_name(&self) -> &'static str {
        ["item", "each", "shown"]
            .into_iter()
            .find(|name| {
                !self
                    .frames
                    .iter()
                    .any(|frame| frame.locals.iter().any(|local| local.name == *name))
            })
            .unwrap_or("item")
    }

    /// A union's value as text: literals of one kind and `T | null` (`null`
    /// shows as nothing), or each record member through its `@toString`.
    fn union_to_text(&mut self, value: Expr, node: &SyntaxNode) -> Option<Expr> {
        let span = value.span;
        let string = self.sig.types.string;
        let members = self.sig.types.members(value.ty);
        let null = self.sig.types.null;
        let empty = self.sig.types.empty_record;
        let builtin = members.iter().all(|&m| match self.sig.types.kind(m) {
            TypeKind::Literal(_)
            | TypeKind::Int(_)
            | TypeKind::Float(_)
            | TypeKind::Decimal
            | TypeKind::Bool
            | TypeKind::Null => true,
            // A finished template is one too: `to_text` reads the value
            // it is given and each of these says what it is at runtime,
            // so `Sql | null` needs no test of its own. An unfinished
            // one falls to the member-by-member path, where
            // `shown_as_text` refuses it with the `fill` it needs.
            TypeKind::Text(params)
            | TypeKind::Sql(params)
            | TypeKind::Html(params)
            | TypeKind::Xml(params) => *params == empty,
            _ => false,
        });
        if builtin {
            return Some(Expr {
                kind: ExprKind::PrimOp(PrimOp::ToText, vec![value]),
                ty: string,
                span,
            });
        }
        // Member by member: test the value's type, show each its own way.
        let temp = self.new_local("value", value.ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: value.ty,
            span,
        };
        let boolean = self.sig.types.boolean;
        let mut chain: Option<Expr> = None;
        for &member in members.iter().rev() {
            let present = Expr {
                kind: ExprKind::Downcast(Box::new(local.clone())),
                ty: member,
                span,
            };
            let shown = if member == null {
                self.string_const(String::new(), span)
            } else {
                self.shown_as_text(present, node)?
            };
            // An opaque member has no tag to test (see `alt_test`):
            // the only union it can be in is `T | null`, so what it
            // tests is that the value isn't null. The guard is written
            // out rather than left to the order the members happen to
            // be in, because showing one unconditionally would call its
            // `@toString` on a `null`.
            let opaque = matches!(self.sig.types.kind(member),
                TypeKind::Named(decl, _) if self.sig.types.decl(*decl).opaque.is_some());
            let test = match self.sig.types.kind(member) {
                _ if opaque => Some(crate::ir::Test::NotNull),
                TypeKind::Named(decl, _) => Some(crate::ir::Test::Tag(*decl)),
                TypeKind::Null => Some(crate::ir::Test::Null),
                _ => None,
            };
            chain = Some(match (chain, test) {
                (rest, Some(test)) if opaque || rest.is_some() => {
                    let rest = rest.unwrap_or_else(|| self.string_const(String::new(), span));
                    Expr {
                        kind: ExprKind::If(
                            Box::new(Expr {
                                kind: ExprKind::TypeTest(Box::new(local.clone()), test),
                                ty: boolean,
                                span,
                            }),
                            Box::new(shown),
                            Box::new(rest),
                        ),
                        ty: string,
                        span,
                    }
                }
                _ => shown,
            });
        }
        Some(Expr {
            kind: ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, value)],
                },
                Box::new(chain?),
            ),
            ty: string,
            span,
        })
    }
}

/// What to put in an interpolation instead of a value of this kind.
fn kind_hint(kind: &TypeKind, shown: &str) -> String {
    match kind {
        TypeKind::Named(..) => format!(
            "put one of its fields in the interpolation, or declare `export constant @toString = (self: {shown}): string => …;` in `{shown}`'s file"
        ),
        // Bytes aren't text: reading them as UTF-8 can fail, so the
        // encodings that can't are offered beside it.
        TypeKind::Bytes => {
            "write them as `{data.toHex()}` or `{data.toBase64()}`, or read them as text first, which can fail: `{string(data) ?? '…'}`".into()
        }
        TypeKind::Result(..) => {
            "take the value out first: `{try value}`, or handle the failure with `??`".into()
        }
        TypeKind::Map(..) | TypeKind::Set(_) => {
            "show the entries you need, joined into text".into()
        }
        TypeKind::Function(_) => "call the function: `{f()}`".into(),
        _ => "put a value that can be shown in the interpolation: text, a number, or a record type with `@toString`".into(),
    }
}

/// A template fragment's text: `` \` ``, `\{` and `\\` are escapes; any
/// other backslash is itself.
/// Where a text template's fragment has a string's escape, `\n`, `\t` or
/// `\r`, which a template keeps as a backslash and a letter: each one's
/// offset, and the letter. Skate's own escapes are passed over, so
/// `\\n` is a backslash and an `n`, as meant. A string's other escapes
/// aren't looked for: `\'` and `\"` are as often meant literally, in
/// JSON or a shell command, and `\u{…}` would be an interpolation.
fn string_escapes(raw: &str) -> Vec<(usize, char)> {
    let mut found = Vec::new();
    let mut chars = raw.char_indices().peekable();
    while let Some((offset, c)) = chars.next() {
        if c != '\\' {
            continue;
        }
        match chars.peek() {
            Some(&(_, '`' | '{' | '\\')) => {
                chars.next();
            }
            Some(&(_, letter @ ('n' | 't' | 'r'))) => {
                found.push((offset, letter));
                chars.next();
            }
            _ => {}
        }
    }
    found
}

pub(super) fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && matches!(next, '`' | '{' | '\\')
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

/// A part of the template and where it is in the file.
pub(super) enum Source {
    /// Fragment text without Skate's escapes; where it starts, and the
    /// offsets (in the unescaped text) where an escape dropped a `\`.
    Text {
        text: String,
        start: usize,
        escapes: Vec<usize>,
    },
    Interpolation(SyntaxNode),
    Placeholder(SyntaxNode, String),
}

impl Source {
    /// An interpolation or placeholder as written, braces included
    /// (`{user.name}`, `{$name}`), for the errors that name it; empty
    /// for text.
    pub(super) fn written(&self) -> String {
        match self {
            Source::Text { .. } => String::new(),
            Source::Interpolation(node) | Source::Placeholder(node, _) => {
                node.text().to_string().trim().to_string()
            }
        }
    }
}

/// An interpolation's expression, or `None` when what's in it isn't one:
/// the parser reported it (E0154, with `\{` as the fix when it was meant as
/// text), and checking the pieces would only add errors about names in what
/// is likely CSS or JSON.
pub(super) fn read_interpolation_value(interpolation: &SyntaxNode) -> Option<SyntaxNode> {
    if interpolation.children().any(|c| c.kind() == ERROR) {
        return None;
    }
    interpolation.children().find(|c| is_expr(c.kind()))
}

/// A labelled template's parts, with an empty text between two
/// interpolations and at either end so each interpolation has text on both
/// sides.
pub(super) fn sources(node: &SyntaxNode) -> Vec<Source> {
    let mut sources = Vec::new();
    let mut end = usize::from(node.text_range().start());
    let gap = |sources: &mut Vec<Source>, at: usize| {
        if !matches!(sources.last(), Some(Source::Text { .. })) {
            sources.push(Source::Text {
                text: String::new(),
                start: at,
                escapes: Vec::new(),
            });
        }
    };
    for child in node.children() {
        let range = child.text_range();
        let (start, child_end) = (usize::from(range.start()), usize::from(range.end()));
        match child.kind() {
            TEMPLATE_FRAGMENT => {
                let (text, escapes) = unescape_mapped(&child.text().to_string());
                sources.push(Source::Text {
                    text,
                    start,
                    escapes,
                });
            }
            TEMPLATE_INTERPOLATION => {
                gap(&mut sources, start);
                sources.push(Source::Interpolation(child.clone()));
            }
            // A pattern's quantifier written `{2,4}`: the parser
            // reported it (E0169) and it reads as the `\{2,4}` meant.
            ERROR => {
                sources.push(Source::Text {
                    text: child.text().to_string(),
                    start,
                    escapes: Vec::new(),
                });
            }
            TEMPLATE_PLACEHOLDER => {
                gap(&mut sources, start);
                let name = child.text().to_string();
                let name = names::normalized(name.trim_start_matches("{$").trim_end_matches('}'))
                    .into_owned();
                sources.push(Source::Placeholder(child.clone(), name));
            }
            _ => continue,
        }
        end = child_end;
    }
    if sources.is_empty() {
        // No text at all: the empty template sits after the backtick.
        end = usize::from(node.text_range().end()).saturating_sub(1);
    }
    gap(&mut sources, end);
    sources
}

/// A fragment's text without Skate's escapes (`` \` ``, `\{`, `\\`), and
/// where in it each escape dropped its `\`.
fn unescape_mapped(raw: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(raw.len());
    let mut escapes = Vec::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && matches!(next, '`' | '{' | '\\')
        {
            escapes.push(out.len());
            out.push(next);
            chars.next();
            continue;
        }
        out.push(c);
    }
    (out, escapes)
}

/// A place in the template as a range in the file.
pub(super) fn place(sources: &[Source], segment: usize, range: &Range<usize>) -> Range<usize> {
    match &sources[segment] {
        Source::Text {
            text,
            start,
            escapes,
        } => {
            let at =
                |offset: usize| start + offset + escapes.iter().filter(|&&e| e < offset).count();
            // A range that ends inside a character written in several
            // bytes, such as an emoji, takes the whole character.
            let mut end = range.end.min(text.len());
            while !text.is_char_boundary(end) {
                end += 1;
            }
            at(range.start)..at(end.max(range.end))
        }
        Source::Interpolation(node) | Source::Placeholder(node, _) => trimmed_range(node),
    }
}

/// The record `node` passes when it's `….fill({ … })` with the values
/// written out: where a missing placeholder belongs, rather than in a
/// second `fill` after it.
fn fill_record(node: &SyntaxNode) -> Option<SyntaxNode> {
    if node.kind() != CALL_EXPR {
        return None;
    }
    let callee = node.children().find(|c| c.kind() == FIELD_EXPR)?;
    let name = callee.children().filter(|c| c.kind() == NAME_REF).last()?;
    if name_text(&name) != "fill" {
        return None;
    }
    let args = node.children().find(|c| c.kind() == ARG_LIST)?;
    let mut values = args.children();
    let record = values.next().filter(|r| r.kind() == OBJECT_EXPR)?;
    values.next().is_none().then_some(record)
}

/// Where in `record` the missing names go, and the text: after its last
/// field, or between the braces of an empty one.
fn record_insertion(record: &SyntaxNode, names: &[String]) -> (Range<usize>, String) {
    let values = names
        .iter()
        .map(|n| format!("{n}: …"))
        .collect::<Vec<_>>()
        .join(", ");
    match record.children().last() {
        Some(last) => {
            let end = trimmed_range(&last).end;
            (end..end, format!(", {values}"))
        }
        None => (trimmed_range(record), format!("{{ {values} }}")),
    }
}
