//! Every profile's parameters read against the type the program decodes
//! them into: `ProfileParameters.decode(Parameters, …)` names the type,
//! and `skate.toml` holds each profile's table, so a table that wouldn't
//! decode is found on the laptop rather than when production boots.
//!
//! `skate check` runs it. The check follows the decoder (`skate_std::json`) rule for rule: a
//! key the type needs and a profile leaves out (E0708), a value of the
//! wrong type (E0709), and a key no field reads (E0711). Values may be
//! shown, since the file is committed.

use std::ops::Range;

use crate::types::{Field, Lit, TypeId, TypeKind, Types};
use crate::{Analysis, ProfileDecode};
use skate_config::{Config, Parameter, ParameterKind, Parameters};
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};

/// Each profile's parameters against each type the program decodes them
/// into. `file` is `skate.toml`'s id among the diagnostics' files, and
/// `is_instant` says whether text is one the decoder reads into a
/// `Timestamp` -- the runtime's own rule, passed in so this crate needn't
/// carry the runtime.
pub fn check(
    analysis: &Analysis,
    config: &Config,
    file: FileId,
    is_instant: fn(&str) -> bool,
) -> Vec<Diagnostic> {
    let mut decodes: Vec<&ProfileDecode> = Vec::new();
    for decode in &analysis.profile_decodes {
        if !decodes.iter().any(|seen| seen.ty == decode.ty) {
            decodes.push(decode);
        }
    }
    if decodes.is_empty() {
        return Vec::new();
    }
    let mut types = analysis.types.clone();
    // A key is unread only if no type the program decodes reads it.
    let mut read: Vec<String> = Vec::new();
    for decode in &decodes {
        for field in types.fields(decode.ty).unwrap_or_default() {
            read.push(field.name);
        }
    }
    let mut checker = Checker {
        types,
        file,
        is_instant,
        diagnostics: Vec::new(),
    };
    for profile in &config.profiles {
        for decode in &decodes {
            let at = Span {
                file: decode.file,
                start: decode.range.start,
                end: decode.range.end,
            };
            let place = Place {
                profile: &profile.name,
                decode: at,
                shown: checker.types.display(decode.ty),
            };
            let path = format!("profiles.{}.parameters", profile.name);
            checker.table(&place, decode.ty, &profile.parameters, &path, "");
        }
        checker.unread(&profile.name, &profile.parameters, &read, &decodes);
    }
    checker.diagnostics
}

struct Checker {
    types: Types,
    file: FileId,
    is_instant: fn(&str) -> bool,
    diagnostics: Vec<Diagnostic>,
}

/// The profile and the decode a value is read for.
struct Place<'a> {
    profile: &'a str,
    /// The type argument of `ProfileParameters.decode`.
    decode: Span,
    /// The type, as the program writes it.
    shown: String,
}

impl Checker {
    fn span(&self, range: &Range<usize>) -> Span {
        Span {
            file: self.file,
            start: range.start,
            end: range.end,
        }
    }

    /// A table read as the record type `ty`: each field from its key.
    /// `key` is the table's own path below `parameters` (`mail`), empty
    /// at the top.
    fn table(&mut self, place: &Place<'_>, ty: TypeId, table: &Parameters, path: &str, key: &str) {
        let fields = self.types.fields(ty).unwrap_or_default();
        // A profile with no table at all is told once, with every key.
        if table.at.is_none() && key.is_empty() {
            let missing: Vec<Field> = fields
                .into_iter()
                .filter(|field| field.default.is_none())
                .collect();
            if !missing.is_empty() {
                self.no_table(place, path, &missing);
            }
            return;
        }
        for field in fields {
            let name = joined(key, &field.name);
            match table.entries.iter().find(|entry| entry.key == field.name) {
                Some(entry) => {
                    let value_path = format!("{path}.{}", field.name);
                    self.value(place, field.ty, &entry.value, &value_path, &name);
                }
                // An absent key takes the field's default.
                None if field.default.is_some() => {}
                None => self.missing(place, table, path, &name, &field),
            }
        }
        // Below the top, a table is one type's: a key it has no field for
        // is unread. The top is checked against every decode at once.
        if !key.is_empty() {
            let names: Vec<String> = self
                .types
                .fields(ty)
                .unwrap_or_default()
                .into_iter()
                .map(|field| field.name)
                .collect();
            for entry in &table.entries {
                if !names.contains(&entry.key) {
                    let shown = self.types.display(ty);
                    self.unknown(place.decode, path, entry, &names, &shown);
                }
            }
        }
    }

    /// The top-level keys no decoded type reads.
    fn unread(
        &mut self,
        profile: &str,
        table: &Parameters,
        read: &[String],
        decodes: &[&ProfileDecode],
    ) {
        let decode = decodes[0];
        let at = Span {
            file: decode.file,
            start: decode.range.start,
            end: decode.range.end,
        };
        let shown = self.types.display(decode.ty);
        let path = format!("profiles.{profile}.parameters");
        for entry in &table.entries {
            if !read.contains(&entry.key) {
                self.unknown(at, &path, entry, read, &shown);
            }
        }
    }

    /// One value read as `ty`, reporting where it doesn't fit.
    fn value(&mut self, place: &Place<'_>, ty: TypeId, value: &Parameter, path: &str, key: &str) {
        let kind = self.types.kind(ty).clone();
        match (&kind, &value.kind) {
            // A union of one type and `null`: the value is the type, so
            // a mistake inside a table is reported where it is.
            (TypeKind::Union(members), _) => {
                let present: Vec<TypeId> = members
                    .iter()
                    .copied()
                    .filter(|&member| !matches!(self.types.kind(member), TypeKind::Null))
                    .collect();
                if let [only] = present[..] {
                    self.value(place, only, value, path, key);
                } else if !present.iter().any(|&member| self.fits(member, value)) {
                    self.wrong(place, ty, value, path);
                }
            }
            (TypeKind::Array(item), ParameterKind::Array(items)) => {
                for (i, element) in items.iter().enumerate() {
                    self.value(place, *item, element, &format!("{path}[{i}]"), key);
                }
            }
            (TypeKind::Map(_, item), ParameterKind::Table(table)) => {
                for entry in &table.entries {
                    let entry_path = format!("{path}.{}", entry.key);
                    self.value(place, *item, &entry.value, &entry_path, key);
                }
            }
            (TypeKind::Record(_), ParameterKind::Table(table)) => {
                self.table(place, ty, table, path, key);
            }
            (TypeKind::Named(..), ParameterKind::Table(table)) if !self.is_special(ty) => {
                self.table(place, ty, table, path, key);
            }
            _ => {
                if !self.fits(ty, value) {
                    self.wrong(place, ty, value, path);
                }
            }
        }
    }

    /// Whether `value` decodes as `ty`, as the decoder decides it.
    fn fits(&mut self, ty: TypeId, value: &Parameter) -> bool {
        let kind = self.types.kind(ty).clone();
        match (&kind, &value.kind) {
            (TypeKind::Error | TypeKind::Param(_) | TypeKind::TypeArg(_), _) => true,
            (TypeKind::Union(members), _) => members.iter().any(|&m| self.fits(m, value)),
            (TypeKind::Named(decl, _), _) if Some(*decl) == self.types.json_decl => true,
            (TypeKind::Named(decl, _), ParameterKind::String(text))
                if Some(*decl) == self.types.timestamp_decl =>
            {
                (self.is_instant)(text)
            }
            (TypeKind::Named(decl, _), ParameterKind::String(text))
                if Some(*decl) == self.types.duration_decl =>
            {
                skate_duration::parse(text).is_ok()
            }
            (TypeKind::Bool, ParameterKind::Boolean(_)) => true,
            (TypeKind::Literal(Lit::Bool(want)), ParameterKind::Boolean(got)) => want == got,
            (TypeKind::Text(_), ParameterKind::String(_)) => ty == self.types.string,
            (TypeKind::Literal(Lit::String(want)), ParameterKind::String(got)) => want == got,
            (TypeKind::Int(int), ParameterKind::Number(text)) => {
                let (low, high) = int.range();
                whole(text).is_some_and(|n| n >= low && (n < 0 || n as u128 <= high))
            }
            (
                TypeKind::Literal(Lit::Int {
                    negative,
                    magnitude,
                }),
                ParameterKind::Number(text),
            ) => whole(text).is_some_and(|n| {
                n.unsigned_abs() == *magnitude && (n < 0) == *negative && (n != 0 || !*negative)
            }),
            (TypeKind::Float(_) | TypeKind::Decimal, ParameterKind::Number(_)) => true,
            (TypeKind::Array(item), ParameterKind::Array(items)) => {
                items.iter().all(|element| self.fits(*item, element))
            }
            (TypeKind::Map(_, item), ParameterKind::Table(table)) => table
                .entries
                .iter()
                .all(|entry| self.fits(*item, &entry.value)),
            (TypeKind::Record(_) | TypeKind::Named(..), ParameterKind::Table(table))
                if !self.is_special(ty) =>
            {
                let Some(fields) = self.types.fields(ty) else {
                    return false;
                };
                fields.iter().all(|field| {
                    match table.entries.iter().find(|entry| entry.key == field.name) {
                        Some(entry) => self.fits(field.ty, &entry.value),
                        None => field.default.is_some(),
                    }
                })
            }
            _ => false,
        }
    }

    /// `Json` and `Timestamp`: named types the decoder reads by their own
    /// rule rather than as records.
    fn is_special(&self, ty: TypeId) -> bool {
        match self.types.kind(ty) {
            TypeKind::Named(decl, _) => {
                Some(*decl) == self.types.json_decl
                    || Some(*decl) == self.types.timestamp_decl
                    || Some(*decl) == self.types.duration_decl
            }
            _ => false,
        }
    }

    fn allows_null(&self, ty: TypeId) -> bool {
        match self.types.kind(ty) {
            TypeKind::Null | TypeKind::Error => true,
            TypeKind::Union(members) => members.iter().any(|&m| self.allows_null(m)),
            _ => false,
        }
    }

    // ---- diagnostics ----

    /// E0708: a key the type needs that the profile leaves out.
    fn missing(
        &mut self,
        place: &Place<'_>,
        table: &Parameters,
        path: &str,
        key: &str,
        field: &Field,
    ) {
        let field_ty = self.types.display(field.ty);
        let line = match self.example(field.ty) {
            Some(example) => format!("add `{} = {example}` under `[{path}]`", field.name),
            None => format!("add a `[{path}.{}]` table", field.name),
        };
        let mut diagnostic = Diagnostic::error(
            "E0708",
            format!("profile `{}` doesn't set `{key}`", place.profile),
        );
        diagnostic = match &table.at {
            Some(at) => diagnostic
                .primary(self.span(at), format!("`{}` is missing here", field.name))
                .secondary(place.decode, format!("`{}` needs it", place.shown)),
            None => diagnostic
                .primary(place.decode, format!("`{}` needs `{key}`", place.shown))
                .note(format!(
                    "`skate.toml` has no `[{path}]` table, so profile `{}` sets no parameters at all.",
                    place.profile
                )),
        };
        let defaulted = if self.allows_null(field.ty) {
            format!("{}: {field_ty} = null", field.name)
        } else {
            format!("{}: {field_ty} | null = null", field.name)
        };
        self.diagnostics.push(diagnostic.help(format!(
            "{line}, or give the field a default if a profile may leave it out: `{defaulted}`"
        )));
    }

    /// E0708: a profile with no `parameters` table, which the type needs.
    fn no_table(&mut self, place: &Place<'_>, path: &str, missing: &[Field]) {
        let count = missing.len();
        let word = if count == 1 {
            "parameter"
        } else {
            "parameters"
        };
        let mut lines = String::new();
        self.skeleton(missing, path, &mut lines);
        self.diagnostics.push(
            Diagnostic::error(
                "E0708",
                format!("profile `{}` doesn't set {count} {word}", place.profile),
            )
            .primary(place.decode, format!("`{}` needs {count} {word}", place.shown))
            .note(format!(
                "`skate.toml` has no `[{path}]` table, so profile `{}` sets none.",
                place.profile
            ))
            .help(format!(
                "add the table to `skate.toml` with this profile's values (these are placeholders):{lines}"
            )),
        );
    }

    /// A table of `fields` to paste, with placeholder values: its
    /// heading, its values, then a table of its own for each record.
    fn skeleton(&mut self, fields: &[Field], path: &str, out: &mut String) {
        out.push_str(&format!("\n    [{path}]"));
        let mut records = Vec::new();
        for field in fields {
            match self.example(field.ty) {
                Some(example) => out.push_str(&format!("\n    {} = {example}", field.name)),
                None => records.push(field.clone()),
            }
        }
        for record in records {
            let inner: Vec<Field> = self
                .types
                .fields(record.ty)
                .unwrap_or_default()
                .into_iter()
                .filter(|field| field.default.is_none())
                .collect();
            self.skeleton(&inner, &format!("{path}.{}", record.name), out);
        }
    }

    /// E0709: a value the type can't read.
    fn wrong(&mut self, place: &Place<'_>, ty: TypeId, value: &Parameter, path: &str) {
        let shown = self.types.display(ty);
        let found = found(value);
        let literals = self.literals(ty);
        let mut diagnostic = Diagnostic::error(
            "E0709",
            format!("`{path}` should be `{shown}`, but it's {found}"),
        )
        .primary(self.span(&value.at), format!("this is {found}"))
        .secondary(place.decode, format!("read as `{}` here", place.shown));
        let close = match &value.kind {
            ParameterKind::String(text) => literals
                .iter()
                .find(|l| skate_config::close_enough(text, l))
                .cloned(),
            _ => None,
        };
        // `'20'` for an `integer`: the quotes are the mistake.
        let unquoted = match &value.kind {
            ParameterKind::String(text) => [
                ParameterKind::Number(text.clone()),
                ParameterKind::Boolean(text == "true"),
            ]
            .into_iter()
            .filter(|kind| match kind {
                ParameterKind::Number(_) => {
                    whole(text).is_some() || text.parse::<f64>().is_ok_and(f64::is_finite)
                }
                _ => text == "true" || text == "false",
            })
            .find(|kind| {
                self.fits(
                    ty,
                    &Parameter {
                        kind: kind.clone(),
                        at: value.at.clone(),
                    },
                )
            })
            .map(|_| text.clone()),
            _ => None,
        };
        if let Some(text) = unquoted {
            self.diagnostics.push(diagnostic.suggest(
                format!("write it without quotes: `{text}`"),
                [Edit::replace(self.span(&value.at), text)],
                Applicability::NeedsReview,
            ));
            return;
        }
        diagnostic = match (close, self.example(ty)) {
            (Some(close), _) => diagnostic.suggest(
                format!("did you mean `'{close}'`?"),
                [Edit::replace(self.span(&value.at), format!("'{close}'"))],
                Applicability::NeedsReview,
            ),
            (None, _) if !literals.is_empty() => diagnostic.help(format!(
                "write one of {}",
                literals
                    .iter()
                    .map(|l| format!("`'{l}'`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            (None, Some(example)) => diagnostic.help(format!("write a value such as `{example}`")),
            (None, None) => diagnostic.help("write a table with the type's fields"),
        };
        self.diagnostics.push(diagnostic);
    }

    /// E0711: a key no field reads.
    fn unknown(
        &mut self,
        decode: Span,
        path: &str,
        entry: &skate_config::ParameterEntry,
        names: &[String],
        shown: &str,
    ) {
        let mut diagnostic = Diagnostic::error(
            "E0711",
            format!("`[{path}]` sets `{}`, which nothing reads", entry.key),
        )
        .primary(self.span(&entry.key_at), "not read")
        .secondary(decode, format!("`{shown}` has no field `{}`", entry.key));
        diagnostic = match names
            .iter()
            .find(|n| skate_config::close_enough(&entry.key, n))
        {
            Some(close) => diagnostic.suggest(
                format!("did you mean `{close}`?"),
                [Edit::replace(self.span(&entry.key_at), close.clone())],
                Applicability::NeedsReview,
            ),
            None => diagnostic.help(format!(
                "remove it, or add a field `{}` to `{shown}` for the program to read it",
                entry.key
            )),
        };
        self.diagnostics.push(diagnostic);
    }

    /// The string literals a type allows, for listing.
    fn literals(&self, ty: TypeId) -> Vec<String> {
        let members = match self.types.kind(ty) {
            TypeKind::Union(members) => members.clone(),
            _ => vec![ty],
        };
        members
            .iter()
            .filter_map(|&m| match self.types.kind(m) {
                TypeKind::Literal(Lit::String(text)) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// A TOML value of the type, for a help to show; `None` for a record,
    /// which is a table of its own.
    fn example(&self, ty: TypeId) -> Option<String> {
        Some(match self.types.kind(ty) {
            TypeKind::Bool => "true".to_string(),
            TypeKind::Int(_) => "0".to_string(),
            TypeKind::Float(_) | TypeKind::Decimal => "0.5".to_string(),
            TypeKind::Text(_) => "'…'".to_string(),
            TypeKind::Literal(Lit::String(text)) => format!("'{text}'"),
            TypeKind::Literal(Lit::Bool(b)) => b.to_string(),
            TypeKind::Literal(Lit::Int {
                negative,
                magnitude,
            }) => format!("{}{magnitude}", if *negative { "-" } else { "" }),
            TypeKind::Array(_) => "[]".to_string(),
            TypeKind::Map(..) => "{}".to_string(),
            TypeKind::Union(members) => {
                return members
                    .iter()
                    .filter(|&&m| !matches!(self.types.kind(m), TypeKind::Null))
                    .find_map(|&m| self.example(m));
            }
            TypeKind::Named(decl, _) if Some(*decl) == self.types.timestamp_decl => {
                "'2026-01-01T00:00:00Z'".to_string()
            }
            TypeKind::Named(decl, _) if Some(*decl) == self.types.duration_decl => {
                "'14d'".to_string()
            }
            TypeKind::Named(decl, _) if Some(*decl) == self.types.json_decl => "'…'".to_string(),
            _ => return None,
        })
    }
}

/// `mail.from` below `mail`, or `from` at the top.
fn joined(key: &str, name: &str) -> String {
    if key.is_empty() {
        name.to_string()
    } else {
        format!("{key}.{name}")
    }
}

/// A whole number's value, if the text is one.
fn whole(text: &str) -> Option<i128> {
    text.parse().ok()
}

/// A value as a message shows it.
fn found(value: &Parameter) -> String {
    match &value.kind {
        ParameterKind::String(text) => {
            let start: String = text.chars().take(40).collect();
            let more = if start.len() < text.len() { "…" } else { "" };
            format!("the string '{start}{more}'")
        }
        ParameterKind::Number(text) => format!("the number {text}"),
        ParameterKind::Boolean(b) => format!("`{b}`"),
        ParameterKind::Array(items) => match items.len() {
            1 => "an array of 1 item".to_string(),
            n => format!("an array of {n} items"),
        },
        ParameterKind::Table(_) => "a table".to_string(),
    }
}
