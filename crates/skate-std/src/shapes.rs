//! A test for a record type written inline, on a value only the running
//! program can look at: `value is { x: integer }` where the value is a
//! `Json` or a type variable's. Named types are told apart by their tags
//! and never reach here; the checker refuses a shape these can't answer
//! (E0523), so every type they're given is one a value can show.

use skate_bytecode::{Code, TypeDesc, Width};
use skate_vm::{Args, Key, Trap, Value, Vm, substitute};

use crate::json::read_as_type;
use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[("shape_test", shape_test), ("shape_read", shape_read)];

/// `shape_test(value, type)`: whether the value has every field the
/// record type names, each holding a value of that field's type. A
/// `Json` is read as `readAs` reads it; any other value by its own
/// fields.
fn shape_test(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("a shape test without a type"));
    };
    let value = vm.arg(args, 0).clone();
    let passed = match value {
        Value::Json(_) => read_as_type(vm, &ty, &value)?.is_some(),
        _ => holds(vm.code(), &ty, &value),
    };
    Ok(Value::Bool(passed))
}

/// `shape_read(value, type)`: a value that passed `shape_test`, as the
/// record type: a `Json` read into one, any other value as it is.
fn shape_read(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("a shape read without a type"));
    };
    let value = vm.arg(args, 0).clone();
    match value {
        Value::Json(_) => read_as_type(vm, &ty, &value)?
            .ok_or_else(|| wrong("read a `Json` as a record type it failed the test for")),
        _ => Ok(value),
    }
}

/// Whether `value` is a value of `ty`, by what it holds.
fn holds(code: &Code, ty: &TypeDesc, value: &Value) -> bool {
    match (ty, value) {
        (TypeDesc::Union(members), _) => members.iter().any(|m| holds(code, m, value)),
        (TypeDesc::Null, Value::Null) => true,
        (TypeDesc::Bool, Value::Bool(_)) => true,
        (TypeDesc::BoolLiteral(b), Value::Bool(v)) => b == v,
        (TypeDesc::Int(width), Value::Int(n)) => in_width(*width, *n),
        (TypeDesc::IntLiteral(literal), Value::Int(n)) => *literal == i128::from(*n),
        (TypeDesc::Float(_), Value::Float(_)) => true,
        (TypeDesc::Decimal, Value::Decimal(_)) => true,
        (TypeDesc::String, Value::Str(_)) => true,
        (TypeDesc::StrLiteral(literal), Value::Str(text)) => literal.as_str() == text.as_str(),
        (TypeDesc::Bytes, Value::Bytes(_)) => true,
        (TypeDesc::Json, Value::Json(_)) => true,
        (TypeDesc::Array(item), Value::Array(items)) => items.iter().all(|v| holds(code, item, v)),
        (TypeDesc::Set(item), Value::Set(keys)) => {
            keys.iter().all(|Key(key)| holds(code, item, key))
        }
        (TypeDesc::Map(key, item), Value::Map(entries)) => entries
            .iter()
            .all(|(Key(k), v)| holds(code, key, k) && holds(code, item, v)),
        (TypeDesc::Record { tag, args, .. }, Value::Record(record)) => {
            let wanted = &code.layouts[usize::from(tag.0)];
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
                        .is_some_and(|at| {
                            holds(code, &substitute(field_ty, args), &record.fields[at])
                        })
                })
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
