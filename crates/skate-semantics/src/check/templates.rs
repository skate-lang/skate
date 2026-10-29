//! Text templates: `` `Hello {name}` `` with holes, and `{$name}`
//! placeholders filled later by `.render({ … })`.
//!
//! A template with no open placeholders is a `string` (`Text<{}>`), built
//! by joining its text and its holes' values as text. One with
//! placeholders is a `Text<{ … }>` value the VM keeps in parts until it's
//! rendered.

use super::*;
use crate::ir::TemplatePart;

impl Checker<'_> {
    /// A text template.
    pub(super) fn text_template(&mut self, node: &SyntaxNode) -> Expr {
        let span = self.span(self.file(), trimmed_range(node));
        let string = self.sig.types.string;
        let mut parts: Vec<TemplatePart> = Vec::new();
        let mut params: Vec<Field> = Vec::new();
        let mut failed = false;
        for child in node.children() {
            match child.kind() {
                TEMPLATE_FRAGMENT => {
                    parts.push(TemplatePart::Text(unescape(&child.text().to_string())));
                }
                TEMPLATE_PLACEHOLDER => {
                    let name = child.text().to_string();
                    let name = name.trim_start_matches('{').trim_end_matches('}');
                    let name = name.trim_start_matches('$').to_string();
                    let displayable = self.displayable();
                    failed |= !self.merge_placeholder(&mut params, &name, displayable, &child);
                    parts.push(TemplatePart::Placeholder(name));
                }
                TEMPLATE_HOLE => {
                    let Some(value) = child.children().find(|c| is_expr(c.kind())) else {
                        continue;
                    };
                    let lowered = self.infer(&value);
                    // A template in a hole: its placeholders become this one's.
                    if let Some(open) = self.open_placeholders(lowered.ty) {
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
        if params.is_empty() {
            return self.joined_text(node, parts, span);
        }
        params.sort_by(|a, b| a.name.cmp(&b.name));
        let record = self.sig.types.intern(TypeKind::Record(params));
        let ty = self.sig.types.intern(TypeKind::Text(record));
        let _ = string;
        self.make(node, ExprKind::Template(parts), ty)
    }

    /// A template with no open placeholders: its parts joined into a
    /// `string`.
    fn joined_text(&mut self, node: &SyntaxNode, parts: Vec<TemplatePart>, span: SpanId) -> Expr {
        let string = self.sig.types.string;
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
                TemplatePart::Placeholder(_) => {}
            }
        }
        if !text.is_empty() || pieces.is_empty() {
            pieces.push(self.string_const(text, span));
        }
        let mut pieces = pieces.into_iter();
        let first = pieces.next().expect("a piece");
        let joined = pieces.fold(first, |left, right| Expr {
            kind: ExprKind::PrimOp(PrimOp::Add, vec![left, right]),
            ty: string,
            span,
        });
        self.make(node, joined.kind, string)
    }

    /// The type an open placeholder has unless an annotation says more:
    /// anything a template can show, `{ @toString }`.
    pub(super) fn displayable(&mut self) -> TypeId {
        let void = self.sig.types.void;
        self.sig.types.intern(TypeKind::Record(vec![Field {
            name: "@toString".to_string(),
            ty: void,
        }]))
    }

    /// A text template's open placeholders, if it has any.
    pub(super) fn open_placeholders(&mut self, ty: TypeId) -> Option<Vec<Field>> {
        match self.sig.types.kind(ty) {
            TypeKind::Text(params) if *params != self.sig.types.empty_record => {
                self.sig.types.fields(*params)
            }
            _ => None,
        }
    }

    /// Adds a placeholder, merging one of the same name: the same type, or
    /// one accepting more (`{ @toString }`) giving way to a stricter one.
    /// Returns whether it merged.
    pub(super) fn merge_placeholder(
        &mut self,
        params: &mut Vec<Field>,
        name: &str,
        ty: TypeId,
        node: &SyntaxNode,
    ) -> bool {
        let Some(existing) = params.iter_mut().find(|f| f.name == name) else {
            params.push(Field {
                name: name.to_string(),
                ty,
            });
            return true;
        };
        if existing.ty == ty || self.sig.types.fits(ty, existing.ty) {
            existing.ty = ty;
            return true;
        }
        if self.sig.types.fits(existing.ty, ty) {
            return true;
        }
        let (first, second) = (
            self.sig.types.display(existing.ty),
            self.sig.types.display(ty),
        );
        let file = self.file();
        self.analysis.diagnostics.push(errors::placeholder_clash(
            file,
            trimmed_range(node),
            name,
            &first,
            &second,
        ));
        false
    }

    /// A template with open placeholders where text is wanted: reported
    /// with the `render` it needs. Returns whether it reported.
    pub(super) fn unrendered(&mut self, node: &SyntaxNode, found: TypeId, wanted: TypeId) -> bool {
        if wanted != self.sig.types.string {
            return false;
        }
        let Some(open) = self.open_placeholders(found) else {
            return false;
        };
        let file = self.file();
        let names: Vec<String> = open.into_iter().map(|f| f.name).collect();
        let at = trimmed_range(node);
        self.analysis
            .diagnostics
            .push(errors::unrendered(file, at, &names));
        true
    }

    /// `a + b` where either is a template with open placeholders.
    pub(super) fn join_templates(
        &mut self,
        node: &SyntaxNode,
        left: Expr,
        right: Expr,
        right_node: &SyntaxNode,
    ) -> Expr {
        let mut params = Vec::new();
        for value in [&left, &right] {
            for field in self.open_placeholders(value.ty).unwrap_or_default() {
                if !self.merge_placeholder(&mut params, &field.name, field.ty, right_node) {
                    return self.error_expr(node);
                }
            }
        }
        params.sort_by(|a, b| a.name.cmp(&b.name));
        let record = self.sig.types.intern(TypeKind::Record(params));
        let ty = self.sig.types.intern(TypeKind::Text(record));
        self.make(
            node,
            ExprKind::Template(vec![TemplatePart::Value(left), TemplatePart::Value(right)]),
            ty,
        )
    }

    /// `template.render({ … })`: every open placeholder given a value it
    /// accepts, each shown as text. `fill` gives some of them, leaving
    /// the rest open.
    pub(super) fn render_call(
        &mut self,
        node: &SyntaxNode,
        function: &str,
        template: Expr,
        args: &[SyntaxNode],
    ) -> Expr {
        let file = self.file();
        let partial = function == "fill";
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
        let missing: Vec<String> = open
            .iter()
            .filter(|p| !partial && !given.iter().any(|g| g.name == p.name))
            .map(|p| p.name.clone())
            .collect();
        let extra: Vec<String> = given
            .iter()
            .filter(|g| !open.iter().any(|p| p.name == g.name))
            .map(|g| g.name.clone())
            .collect();
        if !missing.is_empty() || !extra.is_empty() {
            self.analysis.diagnostics.push(errors::render_keys(
                file,
                trimmed_range(arg),
                function,
                &missing,
                &extra,
            ));
            return self.error_expr(node);
        }
        let span = values.span;
        let record_ty = values.ty;
        let temp = self.new_local("values", record_ty, false);
        let mut filled = Vec::new();
        let mut failed = false;
        for (index, field) in given.iter().enumerate() {
            let wanted = open.iter().find(|p| p.name == field.name).map(|p| p.ty);
            if let Some(wanted) = wanted
                && !self.sig.types.fits(field.ty, wanted)
            {
                let (wanted, found) = (
                    self.sig.types.display(wanted),
                    self.sig.types.display(field.ty),
                );
                // The field's value, when the record is written out.
                let at = arg
                    .children()
                    .filter(|c| c.kind() == OBJECT_FIELD)
                    .find(|f| {
                        f.children()
                            .any(|c| c.kind() == NAME_REF && c.text() == field.name.as_str())
                    })
                    .and_then(|f| f.children().filter(|c| super::is_expr(c.kind())).last())
                    .unwrap_or(arg.clone());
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
            match self.shown_as_text(read, arg) {
                Some(text) => filled.push((field.name.clone(), text)),
                None => failed = true,
            }
        }
        if failed {
            return self.error_expr(node);
        }
        // What's left open: nothing for `render`; for `fill`, what it
        // wasn't given.
        let rest: Vec<Field> = open
            .into_iter()
            .filter(|p| !given.iter().any(|g| g.name == p.name))
            .collect();
        let ty = if rest.is_empty() {
            self.sig.types.string
        } else {
            let record = self.sig.types.intern(TypeKind::Record(rest));
            self.sig.types.intern(TypeKind::Text(record))
        };
        let render = Expr {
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
                Box::new(render),
            ),
            ty,
        )
    }

    fn string_const(&self, text: String, span: SpanId) -> Expr {
        Expr {
            kind: ExprKind::Const(Const::String(text)),
            ty: self.sig.types.string,
            span,
        }
    }

    /// A value as text, the way a template hole shows it; `None` (with a
    /// diagnostic) when its type can't be shown.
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
            TypeKind::Text(_)
            | TypeKind::Literal(_)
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
        let label = match kind {
            TypeKind::Named(..) => format!("`{shown}` has no `@toString`"),
            _ => format!("this is `{shown}`"),
        };
        self.analysis.diagnostics.push(errors::not_shown(
            file,
            trimmed_range(node),
            &shown,
            &label,
            &kind_hint(&kind, &shown),
        ));
        None
    }

    /// A union's value as text: literals of one kind and `T | null` (`null`
    /// shows as nothing), or each record member through its `@toString`.
    fn union_to_text(&mut self, value: Expr, node: &SyntaxNode) -> Option<Expr> {
        let span = value.span;
        let string = self.sig.types.string;
        let members = self.sig.types.members(value.ty);
        let null = self.sig.types.null;
        let builtin = members.iter().all(|&m| {
            matches!(
                self.sig.types.kind(m),
                TypeKind::Literal(_)
                    | TypeKind::Text(_)
                    | TypeKind::Int(_)
                    | TypeKind::Float(_)
                    | TypeKind::Decimal
                    | TypeKind::Bool
                    | TypeKind::Null
            )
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
            let test = match self.sig.types.kind(member) {
                TypeKind::Named(decl, _) => Some(crate::ir::Test::Tag(*decl)),
                TypeKind::Null => Some(crate::ir::Test::Null),
                _ => None,
            };
            chain = Some(match (chain, test) {
                (Some(rest), Some(test)) => Expr {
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
                },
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

/// What to put in a hole instead of a value of this kind.
fn kind_hint(kind: &TypeKind, shown: &str) -> String {
    match kind {
        TypeKind::Named(..) => format!(
            "put one of its fields in the hole, or declare `export constant @toString = (self: {shown}): string => …;` in `{shown}`'s file"
        ),
        TypeKind::Array(_) => "join the items into text first: `{items.join(', ')}`".into(),
        TypeKind::Result(..) => {
            "take the value out first: `{try value}`, or handle the failure with `??`".into()
        }
        TypeKind::Map(..) | TypeKind::Set(_) => {
            "show the entries you need, joined into text".into()
        }
        TypeKind::Function(_) => "call the function: `{f()}`".into(),
        _ => "put a value that can be shown in the hole: text, a number, or a record type with `@toString`".into(),
    }
}

/// A template fragment's text: `` \` ``, `\{` and `\\` are escapes; any
/// other backslash is itself.
fn unescape(raw: &str) -> String {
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
