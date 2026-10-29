//! SQL templates: `` sql`SELECT * FROM users WHERE id = {id}` ``.
//!
//! `crate::sql` tokenizes the template and says where each hole sits;
//! here each hole's value is checked for its place and lowered: a query
//! is spliced in, a value bound, a `string` quoted as an identifier or
//! written as a sort direction. Nothing a program computes ever becomes
//! SQL text except through those last two, which can't change what the
//! query does.

use super::templates::{Language, Source, place, sources};
use super::*;
use crate::ir::SqlPart;
use crate::sql::{Item, Place, Segment, SqlError, tokenize};
use crate::types::IntKind;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

impl Checker<'_> {
    /// Whether a template's label is `@skate.sql`'s `sql`.
    pub(super) fn is_sql_label(&self, label: &SyntaxNode) -> bool {
        let file = self.file();
        match self.analysis.resolution(file, name_range(label).start) {
            Some(Resolution::Def(def)) => {
                let def = self.analysis.def(*def);
                def.name == "sql" && self.program.info(def.file).module == "@skate.sql"
            }
            _ => false,
        }
    }

    pub(super) fn sql_template(&mut self, node: &SyntaxNode) -> Expr {
        let sources = sources(node);
        let segments: Vec<Segment<'_>> = sources
            .iter()
            .map(|source| match source {
                Source::Text { text, .. } => Segment::Text(text),
                Source::Hole(_) => Segment::Hole,
                Source::Placeholder(..) => Segment::Placeholder,
            })
            .collect();
        let (items, errors) = tokenize(&segments);
        if !errors.is_empty() {
            for error in &errors {
                let diagnostic = self.sql_error(&sources, error);
                self.analysis.diagnostics.push(diagnostic);
            }
            for source in &sources {
                if let Source::Hole(hole) = source
                    && let Some(value) = hole.children().find(|c| is_expr(c.kind()))
                {
                    let _ = self.infer(&value);
                }
            }
            return self.error_expr(node);
        }
        let bindable = self.bindable_values();
        let mut parts = Vec::new();
        let mut params: Vec<Field> = Vec::new();
        let mut failed = false;
        for item in items {
            match item {
                Item::Text(text) => parts.push(SqlPart::Text(text)),
                Item::Placeholder { segment } => {
                    if let Source::Placeholder(child, name) = &sources[segment] {
                        failed |= !self.merge_placeholder(&mut params, name, bindable, child);
                        parts.push(SqlPart::Placeholder(name.clone()));
                    }
                }
                Item::Hole { segment, place } => {
                    let Source::Hole(child) = &sources[segment] else {
                        continue;
                    };
                    match self.sql_hole(child, place, &mut params) {
                        Some(part) => parts.push(part),
                        None => failed = true,
                    }
                }
            }
        }
        if failed {
            return self.error_expr(node);
        }
        params.sort_by(|a, b| a.name.cmp(&b.name));
        let record = self.sig.types.intern(TypeKind::Record(params));
        let ty = Language::Sql.ty(&mut self.sig.types, record);
        self.make(node, ExprKind::Sql(parts), ty)
    }

    /// A hole's value, checked for its place.
    fn sql_hole(
        &mut self,
        child: &SyntaxNode,
        place: Place,
        params: &mut Vec<Field>,
    ) -> Option<SqlPart> {
        let node = child.children().find(|c| is_expr(c.kind()))?;
        let value = self.infer(&node);
        if self.sig.types.involves_error(value.ty) {
            return None;
        }
        let file = self.file();
        // A query is spliced in wherever SQL can go.
        if let Some((Language::Sql, open)) = Language::of(&self.sig.types, value.ty)
            && place != Place::Identifier
        {
            for field in self.sig.types.fields(open).unwrap_or_default() {
                if !self.merge_placeholder(params, &field.name, field.ty, &node) {
                    return None;
                }
            }
            return Some(SqlPart::Fragment(value));
        }
        let shown = self.sig.types.display(value.ty);
        match place {
            Place::Value if self.bindable(value.ty) => Some(SqlPart::Bind(value)),
            Place::Value => {
                let hint = self.unbindable_hint(value.ty);
                self.analysis.diagnostics.push(errors::not_bindable(
                    file,
                    trimmed_range(&node),
                    &shown,
                    &hint,
                ));
                None
            }
            Place::Identifier if self.all_text(value.ty) => Some(SqlPart::Identifier(value)),
            Place::Identifier => {
                self.analysis.diagnostics.push(errors::identifier_not_text(
                    file,
                    trimmed_range(&node),
                    &shown,
                ));
                None
            }
            Place::Direction => match self.direction(value.ty).and_then(|()| match &value.kind {
                // Text written in the code is checked now.
                ExprKind::Const(Const::String(text))
                    if !text.eq_ignore_ascii_case("asc") && !text.eq_ignore_ascii_case("desc") =>
                {
                    Err(Some(text.clone()))
                }
                _ => Ok(()),
            }) {
                Ok(()) => Some(SqlPart::Direction(value)),
                Err(bad) => {
                    self.analysis.diagnostics.push(errors::not_a_direction(
                        file,
                        trimmed_range(&node),
                        &shown,
                        bad.as_deref(),
                    ));
                    None
                }
            },
        }
    }

    /// What a placeholder takes: any value SQL binds. (A union no program
    /// can write: built-in types of different kinds.)
    fn bindable_values(&mut self) -> TypeId {
        let types = &mut self.sig.types;
        let integer = types.intern(TypeKind::Int(IntKind::S64));
        let float = types.intern(TypeKind::Float(crate::types::FloatKind::F64));
        let members = [
            types.string,
            integer,
            float,
            types.decimal,
            types.boolean,
            types.null,
        ];
        types.union(members)
    }

    /// Whether a value of this type can be bound: text, numbers that fit
    /// a 64-bit integer or a float, `decimal`, `boolean`, `null`, and
    /// unions of those.
    fn bindable(&self, ty: TypeId) -> bool {
        let types = &self.sig.types;
        types
            .members(ty)
            .iter()
            .all(|&member| match types.kind(member) {
                TypeKind::Text(params) => *params == types.empty_record,
                TypeKind::Int(kind) => {
                    !matches!(kind, IntKind::U64 | IntKind::S128 | IntKind::U128)
                }
                TypeKind::Literal(_)
                | TypeKind::Float(_)
                | TypeKind::Decimal
                | TypeKind::Bool
                | TypeKind::Null => true,
                _ => false,
            })
    }

    fn unbindable_hint(&self, ty: TypeId) -> String {
        let types = &self.sig.types;
        let members = types.members(ty);
        let wide = members.iter().any(|&m| {
            matches!(
                types.kind(m),
                TypeKind::Int(IntKind::U64 | IntKind::S128 | IntKind::U128)
            )
        });
        if wide {
            return "a database integer has 64 bits with a sign: convert it, `try integer(value)`, or bind it as text".to_string();
        }
        if members
            .iter()
            .any(|&m| matches!(types.kind(m), TypeKind::Text(_) | TypeKind::Html(_)))
        {
            return "a template with open placeholders or `Html` isn't a value: fill it first, or bind the text you mean".to_string();
        }
        if members
            .iter()
            .any(|&m| matches!(types.kind(m), TypeKind::Array(_)))
        {
            return "bind each value in its own hole; `IN {list}` isn't supported yet".to_string();
        }
        "bind one of the record's fields, such as `{user.id}`".to_string()
    }

    /// Whether every member is text (for an identifier).
    fn all_text(&self, ty: TypeId) -> bool {
        let types = &self.sig.types;
        types
            .members(ty)
            .iter()
            .all(|&member| match types.kind(member) {
                TypeKind::Text(params) => *params == types.empty_record,
                TypeKind::Literal(Lit::String(_)) => true,
                _ => false,
            })
    }

    /// Whether the type can be a sort direction: `string` (checked when
    /// the query is built), or literals that are each `ASC` or `DESC`.
    /// The error has the literal that isn't, if one isn't.
    fn direction(&self, ty: TypeId) -> Result<(), Option<String>> {
        let types = &self.sig.types;
        for member in types.members(ty) {
            match types.kind(member) {
                TypeKind::Text(params) if *params == types.empty_record => {}
                TypeKind::Literal(Lit::String(text)) => {
                    if !text.eq_ignore_ascii_case("asc") && !text.eq_ignore_ascii_case("desc") {
                        return Err(Some(text.clone()));
                    }
                }
                _ => return Err(None),
            }
        }
        Ok(())
    }

    /// A tokenizer error as a diagnostic in the file.
    fn sql_error(&self, sources: &[Source], error: &SqlError) -> Diagnostic {
        let file = self.file();
        let at = |segment: usize, range: &Range<usize>| {
            crate::collect::span(file, place(sources, segment, range))
        };
        let mut diagnostic = Diagnostic::error(error.code, error.message.clone())
            .primary(
                at(error.primary.segment, &error.primary.range),
                error.label.clone(),
            )
            .note(error.note.clone());
        if let Some(help) = &error.help {
            diagnostic = diagnostic.help(help.clone());
        }
        if let Some((message, edits)) = &error.fix {
            let edits = edits
                .iter()
                .map(|(loc, text)| Edit::replace(at(loc.segment, &loc.range), text.clone()));
            diagnostic = diagnostic.suggest(message.clone(), edits, Applicability::Mechanical);
        }
        diagnostic
    }
}
