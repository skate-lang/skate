//! `@skate.errors`: what each standard error's `message` says.

use skate_vm::{Args, Trap, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[
    ("@skate.errors.SimpleError.message", simple_error),
    ("@skate.errors.OutOfRange.message", out_of_range),
    ("@skate.errors.MissingKey.message", missing_key),
    ("@skate.errors.IndexOutOfRange.message", index_out_of_range),
    ("@skate.errors.InvalidNumber.message", invalid_number),
    (
        "@skate.errors.ConfigurationError.message",
        configuration_error,
    ),
    ("@skate.errors.ConnectError.message", connect_error),
    ("@skate.errors.DecodeError.message", decode_error),
    ("@skate.errors.InvalidUtf8.message", invalid_utf8),
];

fn configuration_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(text_field(vm, args, "description")))
}

fn connect_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let target = text_field(vm, args, "target");
    let reason = text_field(vm, args, "reason");
    Ok(Value::str(format!(
        "couldn't connect to {target}: {reason}"
    )))
}

fn decode_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = text_field(vm, args, "path");
    let expected = text_field(vm, args, "expected");
    let found = text_field(vm, args, "found");
    Ok(Value::str(format!(
        "`{path}` should be `{expected}`, but it's {found}"
    )))
}

fn text_field(vm: &Vm<'_>, args: Args, name: &str) -> String {
    vm.field(vm.arg(args, 0), name).as_str().to_string()
}

fn simple_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(text_field(vm, args, "description")))
}

fn out_of_range(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let value = text_field(vm, args, "value");
    let target = text_field(vm, args, "target");
    Ok(Value::str(format!(
        "{value} is out of range for `{target}`"
    )))
}

fn missing_key(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = text_field(vm, args, "key");
    Ok(Value::str(format!("there's no entry for the key `{key}`")))
}

fn invalid_utf8(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let byte = vm.field(error, "byte").as_int();
    Ok(Value::str(format!(
        "the bytes aren't valid UTF-8: the first byte that isn't part of a character is at {byte}"
    )))
}

fn index_out_of_range(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let index = vm.field(error, "index").as_int();
    let length = vm.field(error, "length").as_int();
    Ok(Value::str(match length {
        0 => format!("index {index} is out of range: the array is empty"),
        1 => format!("index {index} is out of range: the array has 1 item (index 0)"),
        _ => format!(
            "index {index} is out of range: the array has {length} items (indexes 0 to {})",
            length - 1
        ),
    }))
}

fn invalid_number(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = text_field(vm, args, "text");
    let target = text_field(vm, args, "target");
    Ok(Value::str(format!("'{text}' isn't a valid `{target}`")))
}
