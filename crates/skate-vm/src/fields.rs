//! A record's fields as the program holds it: what writing it out, as
//! JSON, a form, a `Map` or a message, may show.

use skate_bytecode::{Code, FieldId, TypeDesc};

use crate::value::{Record, Value};

/// Which record types a value held as one is narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Narrowing {
    /// Only an anonymous record type: a value of a subtype held as its
    /// named parent is still itself, and shows its own fields. What a
    /// value's rendering does, for a test or a message, which name the
    /// value's own type.
    Anonymous,
    /// Every record type, named or not: what the encoders do, since
    /// each is given the type to write at its call (`Json.encode(Public,
    /// user)` writes `Public`'s fields), and what `Map(record)` does,
    /// since the map's value type is worked out from the fields the
    /// type lists, and a subtype's others may hold anything.
    Every,
}

/// The fields `record` is written out with, each with its type and
/// value, given `ty`, the type the program holds it as (the compiler
/// passes it to every native that writes a value out).
///
/// An anonymous record type is structural, so a value with more fields
/// fits it and keeps them at run time: `{ name: string }` may hold a
/// `User` with a `passwordHash`. The code holding it can't read that
/// field, so nothing that writes the value out may either: it gets the
/// type's fields, by name, and their types from the type. A named type
/// is nominal, and narrows only under [`Narrowing::Every`], as every
/// encoder asks; otherwise a value keeps its own layout, and its field
/// types come from there.
///
/// `None` when the value lacks a field the type lists, which the
/// checker rules out: a compiler bug, for the caller to report.
pub fn written_fields<'v>(
    code: &Code,
    ty: Option<&TypeDesc>,
    record: &'v Record,
    narrowing: Narrowing,
) -> Option<Vec<(FieldId, TypeDesc, &'v Value)>> {
    let own = &code.layouts[usize::from(record.tag)];
    let (tag, args) = written_as(code, ty, record, narrowing);
    if tag == record.tag {
        return Some(
            own.fields
                .iter()
                .zip(&own.field_types)
                .zip(record.fields.iter())
                .map(|((&field, field_ty), value)| (field, substitute(field_ty, args), value))
                .collect(),
        );
    }
    let layout = &code.layouts[usize::from(tag)];
    layout
        .fields
        .iter()
        .zip(&layout.field_types)
        .map(|(&field, field_ty)| {
            let at = own.fields.iter().position(|&f| f == field)?;
            Some((field, substitute(field_ty, args), &record.fields[at]))
        })
        .collect()
}

/// The layout `record` is written out as, held as `ty`, with the
/// arguments its field types take: the record's own, unless `ty` is a
/// record type it's narrowed to (see [`written_fields`]). A message
/// names a named record's type, and a narrowed one's is the type's.
pub fn written_as<'t>(
    code: &Code,
    ty: Option<&'t TypeDesc>,
    record: &Record,
    narrowing: Narrowing,
) -> (u16, &'t [TypeDesc]) {
    let Some(TypeDesc::Record { tag, args, .. }) = ty.and_then(|ty| record_type(code, ty, record))
    else {
        return (record.tag, &[]);
    };
    if tag.0 == record.tag {
        return (record.tag, args);
    }
    let named = code.layouts[usize::from(tag.0)].named;
    if narrowing == Narrowing::Every || !named {
        (tag.0, args)
    } else {
        // A subtype held as its named parent: its own fields, with
        // their own types, since the arguments are the parent's.
        (record.tag, &[])
    }
}

/// The record type in `ty` that describes `record`: itself, or the
/// member of a union that does -- the one with the record's own layout,
/// else the nearest named type it extends, else an anonymous record
/// type, which any record of its fields fits.
fn record_type<'t>(code: &Code, ty: &'t TypeDesc, record: &Record) -> Option<&'t TypeDesc> {
    let layout = |tag: u16| &code.layouts[usize::from(tag)];
    let anonymous =
        |member: &&TypeDesc| matches!(member, TypeDesc::Record { tag, .. } if !layout(tag.0).named);
    // A parent's ancestors are among its subtype's, so the nearest one
    // is the parent with the most of them.
    let parent = |members: &'t [TypeDesc]| {
        members
            .iter()
            .filter(|m| matches!(m, TypeDesc::Record { tag, .. } if layout(tag.0).named && layout(record.tag).ancestors.contains(tag)))
            .max_by_key(|m| match m {
                TypeDesc::Record { tag, .. } => layout(tag.0).ancestors.len(),
                _ => 0,
            })
    };
    match ty {
        TypeDesc::Record { .. } => Some(ty),
        TypeDesc::Union(members) => members
            .iter()
            .find(|m| matches!(m, TypeDesc::Record { tag, .. } if tag.0 == record.tag))
            .or_else(|| parent(members))
            .or_else(|| members.iter().find(anonymous)),
        _ => None,
    }
}

/// A type in terms of a generic type's parameters, with its arguments
/// put in. A parameter with no argument stands for nothing known
/// (`Null`), which a value then describes itself.
pub fn substitute(ty: &TypeDesc, args: &[TypeDesc]) -> TypeDesc {
    let all = |types: &[TypeDesc]| types.iter().map(|t| substitute(t, args)).collect();
    match ty {
        TypeDesc::Param(index) => args
            .get(usize::from(*index))
            .cloned()
            .unwrap_or(TypeDesc::Null),
        TypeDesc::Union(members) => TypeDesc::Union(all(members)),
        TypeDesc::Array(item) => TypeDesc::Array(Box::new(substitute(item, args))),
        TypeDesc::Record {
            tag,
            args: inner,
            defaults,
        } => TypeDesc::Record {
            tag: *tag,
            args: all(inner),
            defaults: defaults.clone(),
        },
        other => other.clone(),
    }
}
