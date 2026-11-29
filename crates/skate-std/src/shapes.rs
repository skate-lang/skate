//! A test for a record type written inline, on a value only the running
//! program can look at: `value is { x: integer }` where the value is a
//! `Json` or a type variable's. Named types are told apart by their tags
//! and never reach here; the checker refuses a shape these can't answer
//! (E0523), so every type they're given is one a value can show.

use skate_vm::{Args, Trap, Value, Vm, holds};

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
