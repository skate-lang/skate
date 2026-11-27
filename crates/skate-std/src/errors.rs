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
    (
        "@skate.errors.Validator.check",
        crate::json::validator_check,
    ),
    ("@skate.errors.InvalidUtf8.message", invalid_utf8),
    ("@skate.errors.InvalidCodePoint.message", invalid_code_point),
];

fn configuration_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(text_field(vm, args, "reason")))
}

fn connect_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let target = text_field(vm, args, "target");
    let reason = text_field(vm, args, "reason");
    Ok(Value::str(format!(
        "couldn't connect to {target}: {reason}"
    )))
}

/// Every issue, each as "`path` reason", joined with "; ": one line, as
/// a message is everywhere. The whole value's path is empty, and reads
/// "the value". `truncated` adds that there was more.
fn decode_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0).clone();
    let Value::Array(issues) = vm.field(&error, "issues") else {
        return Ok(Value::str(""));
    };
    let mut parts: Vec<String> = issues
        .iter()
        .map(|issue| {
            let path = vm.field(issue, "path").as_str().to_string();
            let reason = vm.field(issue, "reason").as_str().to_string();
            if path.is_empty() {
                format!("the value {reason}")
            } else {
                format!("`{path}` {reason}")
            }
        })
        .collect();
    if matches!(vm.field(&error, "truncated"), Value::Bool(true)) {
        parts.push("and more".to_string());
    }
    Ok(Value::str(parts.join("; ")))
}

fn text_field(vm: &Vm<'_>, args: Args, name: &str) -> String {
    vm.field(vm.arg(args, 0), name).as_str().to_string()
}

fn simple_error(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(text_field(vm, args, "reason")))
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
    // An array and a `bytes` share this error, so the message names
    // neither: it says which indexes there were.
    Ok(Value::str(match length {
        0 => format!("index {index} is out of range: there is nothing to index"),
        1 => format!("index {index} is out of range: 0 is the only index"),
        _ => format!(
            "index {index} is out of range: the indexes are 0 to {}",
            length - 1
        ),
    }))
}

/// Says why the number isn't a character, in hex as code points are
/// written, without repeating the rest of the list.
fn invalid_code_point(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let at = vm.field(error, "at").as_int();
    let value = vm.field(error, "value").as_int();
    let shown = if value < 0 {
        value.to_string()
    } else {
        format!("{value} (0x{value:X})")
    };
    let why = if (0xD800..=0xDFFF).contains(&value) {
        "it's a surrogate (0xD800 to 0xDFFF), which UTF-16 uses only in pairs, to write one character"
    } else {
        "code points run from 0 to 0x10FFFF"
    };
    Ok(Value::str(format!(
        "the number at {at}, {shown}, isn't a character: {why}"
    )))
}

fn invalid_number(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = text_field(vm, args, "text");
    let target = text_field(vm, args, "target");
    Ok(Value::str(format!("'{text}' isn't a valid `{target}`")))
}
