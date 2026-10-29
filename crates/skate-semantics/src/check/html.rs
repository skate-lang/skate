//! HTML templates: `` html`<li>{user.name}</li>` ``.
//!
//! `skate_html` parses the template and says where each hole and
//! placeholder sits. Here each hole's value is checked against what its
//! place accepts and lowered: `Html` in element text is inserted as
//! markup; anything else is shown as text and escaped for its place
//! (`Escape`). The parser's errors are mapped back into the file.

use super::templates::Language;
use super::*;
use crate::ir::{TemplatePart, Test};
use skate_diagnostics::{Applicability, Diagnostic, Edit};
use skate_html::{Context, HtmlError, Item, Loc, Segment};

/// A part of the template and where it is in the file.
enum Source {
    /// Fragment text without Skate's escapes; where it starts, and the
    /// offsets (in the unescaped text) where an escape dropped a `\`.
    Text {
        text: String,
        start: usize,
        escapes: Vec<usize>,
    },
    Hole(SyntaxNode),
    Placeholder(SyntaxNode, String),
}

impl Checker<'_> {
    /// Whether a template's label is `@skate.html`'s `html`.
    pub(super) fn is_html_label(&self, label: &SyntaxNode) -> bool {
        let file = self.file();
        match self.analysis.resolution(file, name_range(label).start) {
            Some(Resolution::Def(def)) => {
                let def = self.analysis.def(*def);
                def.name == "html" && self.program.info(def.file).module == "@skate.html"
            }
            _ => false,
        }
    }

    pub(super) fn html_template(&mut self, node: &SyntaxNode) -> Expr {
        let sources = sources(node);
        let segments: Vec<Segment<'_>> = sources
            .iter()
            .map(|source| match source {
                Source::Text { text, .. } => Segment::Text(text),
                _ => Segment::Hole,
            })
            .collect();
        let parsed = skate_html::parse(&segments);
        if !parsed.errors.is_empty() {
            for error in &parsed.errors {
                let diagnostic = self.html_error(&sources, error);
                self.analysis.diagnostics.push(diagnostic);
            }
            // The holes' own mistakes are still worth reporting.
            for source in &sources {
                if let Source::Hole(hole) = source
                    && let Some(value) = hole.children().find(|c| is_expr(c.kind()))
                {
                    let _ = self.infer(&value);
                }
            }
            return self.error_expr(node);
        }
        let span = self.span(self.file(), trimmed_range(node));
        let mut parts: Vec<TemplatePart> = Vec::new();
        let mut params: Vec<Field> = Vec::new();
        let mut failed = false;
        for item in parsed.items {
            let hole = match item {
                Item::Markup(text) => {
                    parts.push(TemplatePart::Text(text));
                    continue;
                }
                Item::Hole(hole) => hole,
            };
            match &sources[hole.segment] {
                Source::Hole(child) => match self.html_hole(child, &hole, &mut params) {
                    Some(part) => parts.push(part),
                    None => failed = true,
                },
                Source::Placeholder(child, name) => {
                    let ty = if hole.context == Context::Text {
                        self.markup_or_text()
                    } else {
                        self.displayable()
                    };
                    failed |= !self.merge_placeholder(&mut params, name, ty, child);
                    parts.push(TemplatePart::Placeholder(name.clone(), Some(hole.slot())));
                }
                Source::Text { .. } => {}
            }
        }
        if failed {
            return self.error_expr(node);
        }
        params.sort_by(|a, b| a.name.cmp(&b.name));
        let record = self.sig.types.intern(TypeKind::Record(params));
        let ty = Language::Html.ty(&mut self.sig.types, record);
        if record == self.sig.types.empty_record {
            return self.joined(node, parts, span, ty);
        }
        self.make(node, ExprKind::Template(parts), ty)
    }

    /// A hole's value, checked for its place and lowered.
    fn html_hole(
        &mut self,
        child: &SyntaxNode,
        hole: &skate_html::Hole,
        params: &mut Vec<Field>,
    ) -> Option<TemplatePart> {
        let node = child.children().find(|c| is_expr(c.kind()))?;
        let value = self.infer(&node);
        if self.sig.types.involves_error(value.ty) {
            return None;
        }
        let in_text = hole.context == Context::Text;
        match self.as_markup(value) {
            Ok((markup, open)) if in_text => {
                for field in self.sig.types.fields(open).unwrap_or_default() {
                    if !self.merge_placeholder(params, &field.name, field.ty, &node) {
                        return None;
                    }
                }
                Some(TemplatePart::Value(markup))
            }
            Ok(_) => {
                self.markup_misplaced(&node, hole);
                None
            }
            Err(value) => {
                let slot = hole.slot();
                let text = self.html_text(value, &node, slot.whole.is_some())?;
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

    /// A value given to an HTML placeholder by `render`/`fill`, and
    /// whether it's markup.
    pub(super) fn html_filling(&mut self, value: Expr, node: &SyntaxNode) -> Option<(Expr, bool)> {
        match self.as_markup(value) {
            Ok((markup, _)) => Some((markup, true)),
            // The slot decides at render whether a `boolean` or `null`
            // leaves out an attribute.
            Err(value) => self.html_text(value, node, true).map(|text| (text, false)),
        }
    }

    /// `Html` (or an array of it, or either or `null`) as markup with its
    /// open placeholders; any other value back.
    fn as_markup(&mut self, value: Expr) -> Result<(Expr, TypeId), Expr> {
        let span = value.span;
        let null = self.sig.types.null;
        let members = self.sig.types.members(value.ty);
        let others: Vec<TypeId> = members.iter().copied().filter(|&m| m != null).collect();
        let [only] = others.as_slice() else {
            return Err(value);
        };
        let (html, joined) = match self.sig.types.kind(*only).clone() {
            TypeKind::Html(_) => (*only, false),
            TypeKind::Array(item) if matches!(self.sig.types.kind(item), TypeKind::Html(_)) => {
                (item, true)
            }
            _ => return Err(value),
        };
        let Some((_, open)) = Language::of(&self.sig.types, html) else {
            return Err(value);
        };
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

    /// What an HTML placeholder in element text accepts: markup, or
    /// anything shown as text.
    fn markup_or_text(&mut self) -> TypeId {
        let html = self
            .sig
            .types
            .intern(TypeKind::Html(self.sig.types.empty_record));
        let displayable = self.displayable();
        self.sig.types.union([html, displayable])
    }

    /// Whether a placeholder of this type takes markup.
    pub(super) fn takes_markup(&self, ty: TypeId) -> bool {
        self.sig
            .types
            .members(ty)
            .iter()
            .any(|&m| matches!(self.sig.types.kind(m), TypeKind::Html(_)))
    }

    /// `Html` given to a placeholder that holds text: reported. Returns
    /// whether it reported.
    pub(super) fn markup_refused(
        &mut self,
        given: TypeId,
        wanted: TypeId,
        arg: &SyntaxNode,
        name: &str,
    ) -> bool {
        if !self.takes_markup(given) || self.takes_markup(wanted) {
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
            ));
        true
    }

    /// `Html` in a hole that holds text.
    fn markup_misplaced(&mut self, node: &SyntaxNode, hole: &skate_html::Hole) {
        let file = self.file();
        let at = trimmed_range(node);
        let diagnostic = match &hole.attribute {
            Some(attribute) => errors::markup_in_attribute(file, at, attribute),
            None => errors::markup_in_text_only(file, at, &hole.element),
        };
        self.analysis.diagnostics.push(diagnostic);
    }

    /// A parser error as a diagnostic in the file.
    fn html_error(&self, sources: &[Source], error: &HtmlError) -> Diagnostic {
        let file = self.file();
        let at = |loc: &Loc| crate::collect::span(file, place(sources, loc));
        let mut diagnostic = Diagnostic::error(error.code, error.message.clone())
            .primary(at(&error.primary), error.label.clone());
        for (loc, label) in &error.secondary {
            diagnostic = diagnostic.secondary(at(loc), label.clone());
        }
        for note in &error.notes {
            diagnostic = diagnostic.note(note.clone());
        }
        for help in &error.helps {
            diagnostic = diagnostic.help(help.clone());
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
}

/// A labelled template's parts, with an empty text between two holes and
/// at either end so each hole has text on both sides.
fn sources(node: &SyntaxNode) -> Vec<Source> {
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
            TEMPLATE_HOLE => {
                gap(&mut sources, start);
                sources.push(Source::Hole(child.clone()));
            }
            TEMPLATE_PLACEHOLDER => {
                gap(&mut sources, start);
                let name = child.text().to_string();
                let name = name
                    .trim_start_matches("{$")
                    .trim_end_matches('}')
                    .to_string();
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
fn place(sources: &[Source], loc: &Loc) -> Range<usize> {
    match &sources[loc.segment] {
        Source::Text { start, escapes, .. } => {
            let at =
                |offset: usize| start + offset + escapes.iter().filter(|&&e| e < offset).count();
            at(loc.range.start)..at(loc.range.end)
        }
        Source::Hole(node) | Source::Placeholder(node, _) => trimmed_range(node),
    }
}
