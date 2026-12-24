//! Whether a value is one of a type, by what it holds: the test behind
//! `value is { x: integer }` on a value only the running program can
//! look at, and a checked run's test of every argument and result
//! against its function's signature.

use std::cell::Cell;

use skate_bytecode::{Code, TypeDesc, Width};

use crate::fields::substitute;
use crate::value::{Key, Value};

/// Whether `value` is a value of `ty`, for a shape test. The checker
/// refuses a shape test this can't answer (E0523), so a value can show
/// whether it's of each type asked for here. For a type a value can't
/// show (a function's, a type variable's), the answer is no.
pub fn holds(code: &Code, ty: &TypeDesc, value: &Value) -> bool {
    test_value(code, ty, value, false, &Cell::new(usize::MAX))
}

/// How many values a checked run looks at to test one argument or result,
/// so a call's cost is bounded whatever its values hold. Testing all of
/// them made a loop that pushes onto an array quadratic. A value the
/// budget doesn't reach passes, as does a value of a type that a value
/// can't show.
const CHECKED_VALUES: usize = 64;

/// Whether `value` can be a value of `ty`, for a checked run: as
/// [`holds`], except that a type a value can't show (a type variable,
/// a handle, a template) passes every value, so only a value that is
/// certainly not one fails, and only the first [`CHECKED_VALUES`]
/// values inside it are looked at.
pub(crate) fn fits(code: &Code, ty: &TypeDesc, value: &Value) -> bool {
    test_value(code, ty, value, true, &Cell::new(CHECKED_VALUES))
}

/// The test behind `holds` and `fits`. `unknown` is the answer for a type
/// that a value can't show, and for a value past the `budget` of values
/// to look at.
fn test_value(
    code: &Code,
    ty: &TypeDesc,
    value: &Value,
    unknown: bool,
    budget: &Cell<usize>,
) -> bool {
    match budget.get() {
        0 => return unknown,
        left => budget.set(left - 1),
    }
    let test = |ty: &TypeDesc, value: &Value| test_value(code, ty, value, unknown, budget);
    // An opaque type's values are held as what it hides, so a value can
    // be one only by being one of those -- which can't tell it apart
    // from any other value held the same way.
    let opaque_fits =
        |hidden: &TypeDesc, args: &[TypeDesc]| unknown && test(&substitute(hidden, args), value);
    match (ty, value) {
        (TypeDesc::Union(members), _) => members.iter().any(|m| test(m, value)),
        // A `Result`'s success is its value itself, unless that value
        // is itself a `Result`'s, which is wrapped once more.
        (TypeDesc::Result(_, error), Value::Failure(failure)) => test(error, &failure.error),
        (TypeDesc::Result(ok, _), Value::Ok(inner)) => {
            let inner: &Value = inner;
            matches!(inner, Value::Failure(_) | Value::Ok(_)) && test(ok, inner)
        }
        (TypeDesc::Result(ok, _), _) => test(ok, value),
        (TypeDesc::Var(_) | TypeDesc::Other(_) | TypeDesc::Param(_), _) => unknown,
        (TypeDesc::Null | TypeDesc::Void, Value::Null) => true,
        (TypeDesc::Bool, Value::Bool(_)) => true,
        (TypeDesc::BoolLiteral(b), Value::Bool(v)) => b == v,
        (TypeDesc::Int(width), Value::Int(n)) => in_width(*width, *n),
        (TypeDesc::IntLiteral(literal), Value::Int(n)) => *literal == i128::from(*n),
        // Both held as microseconds.
        (TypeDesc::Timestamp | TypeDesc::Duration, Value::Int(_)) => unknown,
        (TypeDesc::Float(_), Value::Float(_)) => true,
        (TypeDesc::Decimal, Value::Decimal(_)) => true,
        (TypeDesc::String, Value::Str(_)) => true,
        (TypeDesc::StrLiteral(literal), Value::Str(text)) => literal.as_str() == text.as_str(),
        (TypeDesc::Bytes, Value::Bytes(_)) => true,
        (TypeDesc::Json, Value::Json(_)) => true,
        (TypeDesc::Secret(inner), Value::Secret(hidden)) => test(inner, &hidden.0),
        // Each item costs the budget one at least, so the items past it
        // aren't walked.
        (TypeDesc::Array(item), Value::Array(items)) => {
            items.iter().take(budget.get()).all(|v| test(item, v))
        }
        (TypeDesc::Set(item), Value::Set(keys)) => keys
            .iter()
            .take(budget.get())
            .all(|Key(key)| test(item, key)),
        (TypeDesc::Map(key, item), Value::Map(entries)) => entries
            .iter()
            .take(budget.get())
            .all(|(Key(k), v)| test(key, k) && test(item, v)),
        (TypeDesc::Record { tag, args, .. }, Value::Record(record)) => {
            let wanted = &code.layouts[usize::from(tag.0)];
            if let Some(hidden) = &wanted.opaque {
                return opaque_fits(hidden, args);
            }
            let have = &code.layouts[usize::from(record.tag)];
            if wanted.named {
                // A named type by its tag: the value was built as it, or
                // as a type that extends it.
                return have.ancestors.contains(tag);
            }
            // A shape by its fields: each there, holding its type (the
            // layout's types stand for the shape's arguments).
            wanted
                .fields
                .iter()
                .zip(&wanted.field_types)
                .all(|(field, field_ty)| {
                    have.fields
                        .iter()
                        .position(|f| f == field)
                        .is_some_and(|at| test(&substitute(field_ty, args), &record.fields[at]))
                })
        }
        // A function value may take fewer parameters than its type
        // passes, never more.
        (TypeDesc::Function(params, _), Value::Closure(closure)) => code
            .functions
            .get(closure.function as usize)
            .is_some_and(|f| usize::from(f.params) <= params.len()),
        (TypeDesc::Iterator(_), Value::Iterator(_)) => true,
        (TypeDesc::Record { tag, args, .. }, _) => code.layouts[usize::from(tag.0)]
            .opaque
            .as_ref()
            .is_some_and(|hidden| opaque_fits(hidden, args)),
        // The descriptor passed for `$X: type` is the one the instance
        // was made for; a native's, which isn't instantiated, is any.
        (TypeDesc::Type(wanted), Value::Type(passed)) => {
            matches!(**wanted, TypeDesc::Var(_)) || **wanted == **passed
        }
        _ => false,
    }
}

/// Whether an integer, held as its bits, is in the range of `width`.
fn in_width(width: Width, n: i64) -> bool {
    match width {
        Width::S8 => i8::try_from(n).is_ok(),
        Width::S16 => i16::try_from(n).is_ok(),
        Width::S32 => i32::try_from(n).is_ok(),
        Width::U8 => u8::try_from(n).is_ok(),
        Width::U16 => u16::try_from(n).is_ok(),
        Width::U32 => u32::try_from(n).is_ok(),
        // `s64`, and `u64` as its bits: every value is one.
        _ => true,
    }
}

/// What a value is, as a message says it: `a string`, `` a `User` ``.
pub(crate) fn describe_value(code: &Code, value: &Value) -> String {
    match value {
        Value::Null => "`null`".to_string(),
        Value::Bool(b) => format!("`{b}`"),
        Value::Int(n) => format!("the integer {n}"),
        Value::Float(_) => "a float".to_string(),
        Value::Decimal(_) => "a decimal".to_string(),
        Value::Str(_) => "a string".to_string(),
        Value::Bytes(_) => "bytes".to_string(),
        Value::Array(_) => "an array".to_string(),
        Value::Record(record) => match code.layouts.get(usize::from(record.tag)) {
            Some(layout) => format!("a `{}`", layout.name),
            None => "a record".to_string(),
        },
        Value::Map(_) => "a `Map`".to_string(),
        Value::Set(_) => "a `Set`".to_string(),
        Value::Closure(closure) => match code.functions.get(closure.function as usize) {
            Some(f) => format!("the function `{}`", f.name),
            None => "a function".to_string(),
        },
        Value::Failure(failure) => {
            format!("a failure holding {}", describe_value(code, &failure.error))
        }
        Value::Ok(inner) => format!("a success holding {}", describe_value(code, inner)),
        Value::Iterator(_) => "an `Iterator`".to_string(),
        Value::Type(ty) => format!("the type `{}`", skate_bytecode::type_text(code, ty)),
        Value::Template(_) => "a template".to_string(),
        Value::Sql(_) => "a query".to_string(),
        Value::Resource(_) => "a service handle".to_string(),
        Value::Handle(_) => "a handle".to_string(),
        Value::Json(_) => "a `Json`".to_string(),
        Value::Secret(_) => "a `Secret`".to_string(),
    }
}
