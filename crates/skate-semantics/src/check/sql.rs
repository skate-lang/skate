//! SQL templates: `` sql`SELECT * FROM users WHERE id = {id}` ``.
//!
//! `crate::sql` tokenizes the template and says where each interpolation
//! sits; here each interpolation's value is checked for its place and
//! lowered: a query is inserted as SQL, a value bound, a `string` quoted as an
//! identifier or written as a sort direction. Nothing a program computes
//! ever becomes SQL text except through those last two, which can't change
//! what the query does.

use super::templates::{Language, Placeholders, Source, place, read_interpolation_value, sources};
use super::*;
use crate::ir::SqlPart;
use crate::sql::{Item, Place, Segment, SqlError, tokenize};
use crate::types::IntKind;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// How a bound value is encoded. A driver has an arm per variant, and
/// nothing else decides it: a query is dialect-free however it is built,
/// so the form is chosen where the connection is, not where the query
/// is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Binding {
    /// The value as it is: text, a number, a `decimal`, a `boolean`,
    /// `bytes` (a BLOB) or `null`.
    AsItIs,
    /// An instant, written in the form the database stores.
    Instant,
    /// A `Json` value, as JSON text.
    Json,
}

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
        let written: Vec<String> = sources.iter().map(Source::written).collect();
        let segments: Vec<Segment<'_>> = sources
            .iter()
            .zip(&written)
            .map(|(source, written)| match source {
                Source::Text { text, .. } => Segment::Text(text),
                Source::Interpolation(_) => Segment::Interpolation(written),
                Source::Placeholder(..) => Segment::Placeholder(written),
            })
            .collect();
        let (items, errors) = tokenize(&segments);
        if !errors.is_empty() {
            for error in &errors {
                let diagnostic = self.sql_error(&sources, error);
                self.analysis.diagnostics.push(diagnostic);
            }
            for source in &sources {
                if let Source::Interpolation(interpolation) = source
                    && let Some(value) = read_interpolation_value(interpolation)
                {
                    let _ = self.infer(&value);
                }
            }
            return self.error_expr(node);
        }
        let bindable = self.bindable_values();
        let mut parts = Vec::new();
        let mut params = Placeholders::default();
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
                Item::Interpolation { segment, place } => {
                    let Source::Interpolation(child) = &sources[segment] else {
                        continue;
                    };
                    match self.check_sql_interpolation(child, place, &mut params) {
                        Some(part) => parts.push(part),
                        None => failed = true,
                    }
                }
            }
        }
        if failed {
            return self.error_expr(node);
        }
        let record = self.sig.types.intern(TypeKind::Record(params.sorted()));
        let ty = Language::Sql.ty(&mut self.sig.types, record);
        self.make(node, ExprKind::Sql(parts), ty)
    }

    /// An interpolation's value, checked for its place.
    fn check_sql_interpolation(
        &mut self,
        child: &SyntaxNode,
        place: Place,
        params: &mut Placeholders,
    ) -> Option<SqlPart> {
        let node = read_interpolation_value(child)?;
        let value = self.infer(&node);
        if self.sig.types.involves_error(value.ty) {
            return None;
        }
        let file = self.file();
        // A query is inserted wherever SQL can go.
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
        // An identifier or a direction becomes part of the query's text,
        // which is logged and shown: a secret is only ever bound.
        let secret = matches!(self.sig.types.kind(value.ty),
            TypeKind::Named(decl, _) if Some(*decl) == self.sig.types.secret_decl);
        if secret && !matches!(place, Place::Value) {
            let written = node.text().to_string().trim().to_string();
            self.analysis.diagnostics.push(errors::secret_shown(
                file,
                trimmed_range(&node),
                &written,
                &shown,
            ));
            return None;
        }
        match place {
            Place::Value if self.bindable(value.ty).is_some() => Some(SqlPart::Bind(value)),
            Place::Value => {
                let written = node.text().to_string().trim().to_string();
                let hint = self.unbindable_hint(value.ty, &written);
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
    ///
    /// Every member must be [`Checker::bindable`], which a test in this
    /// file checks: the two lists are what a placeholder *accepts* and
    /// what an interpolation *can bind*, and a type added to one and not
    /// the other would be accepted by `render` and then refused -- or
    /// worse, bound by a driver that was never told how.
    pub(super) fn bindable_values(&mut self) -> TypeId {
        let types = &mut self.sig.types;
        let integer = types.intern(TypeKind::Int(IntKind::S64));
        let float = types.intern(TypeKind::Float(crate::types::FloatKind::F64));
        let instant = types
            .timestamp_decl
            .map(|decl| types.intern(TypeKind::Named(decl, Vec::new())));
        let members = [
            Some(types.string),
            Some(integer),
            Some(float),
            Some(types.decimal),
            Some(types.boolean),
            Some(types.bytes),
            Some(types.null),
            instant,
        ];
        let members: Vec<TypeId> = members.into_iter().flatten().collect();
        debug_assert!(
            members
                .iter()
                .all(|&member| self.bindable(member).is_some()),
            "a placeholder accepts a type that no interpolation can bind"
        );
        self.sig.types.union(members)
    }

    /// How a value of this type is bound, or `None` if it can't be.
    ///
    /// The answer is *how* rather than *whether* so that a type cannot
    /// be admitted here without someone deciding what the driver does
    /// with it: each variant of [`Binding`] is an arm of every driver's
    /// `bind`, and the type the compiler sends with the value is what
    /// lets the driver tell them apart at runtime.
    fn bindable(&self, ty: TypeId) -> Option<Binding> {
        let types = &self.sig.types;
        let mut how = Binding::AsItIs;
        for &member in types.members(ty).iter() {
            match types.kind(member) {
                TypeKind::Text(params) if *params == types.empty_record => {}
                TypeKind::Int(kind) if !matches!(kind, IntKind::U64) => {}
                TypeKind::Literal(_)
                | TypeKind::Float(_)
                | TypeKind::Decimal
                | TypeKind::Bool
                | TypeKind::Bytes
                | TypeKind::Null => {}
                // An instant: what it holds is hidden, and a count of
                // microseconds is not what a database stores, so the
                // driver writes it in the form its own date functions
                // read. See `Timestamp` in `@skate.timestamp`.
                TypeKind::Named(decl, _) if Some(*decl) == types.timestamp_decl => {
                    how = Binding::Instant;
                }
                // Any JSON value, written as its JSON text: what SQLite's
                // `json` functions read, and what Postgres's `json` and
                // `jsonb` take.
                TypeKind::Named(decl, _) if Some(*decl) == types.json_decl => {
                    how = Binding::Json;
                }
                // A secret is bound as what it holds: a parameter goes to
                // the database, never into the query's text.
                TypeKind::Named(decl, args) if Some(*decl) == types.secret_decl => {
                    match self.bindable(*args.first()?)? {
                        Binding::AsItIs => {}
                        inner => how = inner,
                    }
                }
                _ => return None,
            }
        }
        Some(how)
    }

    fn unbindable_hint(&self, ty: TypeId, written: &str) -> String {
        let types = &self.sig.types;
        let members = types.members(ty);
        let wide = members
            .iter()
            .any(|&m| matches!(types.kind(m), TypeKind::Int(IntKind::U64)));
        if wide {
            return "a database integer has 64 bits with a sign: convert it, `try integer(value)`, or bind it as text".to_string();
        }
        if members
            .iter()
            .any(|&m| matches!(types.kind(m), TypeKind::Text(_) | TypeKind::Html(_)))
        {
            return "a template with unfilled placeholders or `Html` isn't a value: fill it first, or bind the text you mean".to_string();
        }
        if members
            .iter()
            .any(|&m| matches!(types.kind(m), TypeKind::Xml(_)))
        {
            return "`Xml` isn't a value: bind the text you mean".to_string();
        }
        if members
            .iter()
            .any(|&m| matches!(types.kind(m), TypeKind::Array(_)))
        {
            return "bind each value in its own interpolation; `IN {list}` isn't supported yet"
                .to_string();
        }
        // A record's own first field, so the fix names one it has.
        let first = match types.kind(ty) {
            TypeKind::Record(fields) => fields.first().map(|f| f.name.clone()),
            TypeKind::Named(decl, _) => types.decl(*decl).fields.first().map(|f| f.name.clone()),
            _ => None,
        };
        match first {
            Some(field) => {
                format!("bind one of the record's fields, such as `{{{written}.{field}}}`")
            }
            None => "bind one of the record's fields, such as `{user.id}`".to_string(),
        }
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
