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
    ("@skate.errors.InvalidHex.message", invalid_hex),
    ("@skate.errors.InvalidBase64.message", invalid_base64),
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

/// Whether the text reads as an address rather than as hex: every digit
/// of `10.0.0.1` is also a hex digit, so a reader that allowed any
/// separator would turn it into bytes. The lint that says the same
/// thing about a literal is `check_lints::hex_separators`.
fn looks_like_an_address(text: &str) -> bool {
    let groups = |separator: char| {
        let parts: Vec<&str> = text.split(separator).collect();
        parts.len() > 1 && parts.iter().all(|p| !p.is_empty())
    };
    groups('.') || groups(':')
}

fn invalid_hex(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let text = vm.field(error, "text").as_str().to_string();
    let at = vm.field(error, "at").as_int();
    let character = usize::try_from(at).ok().and_then(|at| text.chars().nth(at));
    let reason = match character {
        // A hex digit at the position that stopped the reader is a
        // digit with no partner: `fromHex` reads whole bytes.
        Some(found) if found.is_ascii_hexdigit() => {
            format!("the digit `{found}` at {at} has no second digit, so it isn't a whole byte")
        }
        Some(found) => format!(
            "`{found}` at {at} is neither a hex digit nor a space, and only whitespace may separate bytes"
        ),
        None => String::from("it isn't pairs of hex digits"),
    };
    let address = if looks_like_an_address(&text) {
        " (this reads like an address, which has its own parser)"
    } else {
        ""
    };
    Ok(Value::str(format!(
        "'{text}' isn't hexadecimal: {reason}{address}"
    )))
}

fn invalid_base64(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let text = vm.field(error, "text").as_str().to_string();
    let at = vm.field(error, "at").as_int();
    let length = text.chars().count();
    let character = usize::try_from(at).ok().and_then(|at| text.chars().nth(at));
    // A position holding a character base64 does use is the stray-bits
    // case: the text is well formed but says more than the padding
    // leaves room for.
    let base64 = |c: char| c.is_ascii_alphanumeric() || c == '+' || c == '/';
    let reason = match character {
        _ if usize::try_from(at).is_ok_and(|at| at == length) => format!(
            "it is {length} characters, and base64 comes in groups of four, padded with `=`"
        ),
        Some('=') => format!("the padding at {at} is more than the two `=` base64 can end with"),
        Some(found) if base64(found) => format!(
            "`{found}` at {at} carries bits the padding leaves no room for, so it means nothing"
        ),
        Some(found) => format!("`{found}` at {at} isn't a base64 character"),
        None => String::from("it isn't base64"),
    };
    Ok(Value::str(format!("'{text}' isn't base64: {reason}")))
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

fn invalid_number(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = text_field(vm, args, "text");
    let target = text_field(vm, args, "target");
    Ok(Value::str(format!("'{text}' isn't a valid `{target}`")))
}
