//! `@skate.text`: the `self` functions of `string`.

use rust_decimal::Decimal;
use skate_vm::{Args, Trap, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[
    ("@skate.text.string.length", length),
    ("@skate.text.string.byteLength", byte_length),
    ("@skate.text.string.isEmpty", is_empty),
    ("@skate.text.string.trim", trim),
    ("@skate.text.string.toUpperCase", to_upper_case),
    ("@skate.text.string.toLowerCase", to_lower_case),
    ("@skate.text.string.contains", contains),
    ("@skate.text.string.startsWith", starts_with),
    ("@skate.text.string.endsWith", ends_with),
    ("@skate.text.string.split", split),
    ("@skate.text.string.replace", replace),
    ("@skate.text.string.toInteger", to_integer),
    ("@skate.text.string.toDecimal", to_decimal),
];

fn this<'a>(vm: &'a Vm<'_>, args: Args) -> &'a str {
    vm.arg(args, 0).as_str()
}

fn other<'a>(vm: &'a Vm<'_>, args: Args, i: usize) -> &'a str {
    vm.arg(args, i).as_str()
}

fn length(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(this(vm, args).chars().count() as i64))
}

fn byte_length(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(this(vm, args).len() as i64))
}

fn is_empty(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(this(vm, args).is_empty()))
}

fn trim(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(this(vm, args).trim()))
}

fn to_upper_case(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(this(vm, args).to_uppercase()))
}

fn to_lower_case(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(this(vm, args).to_lowercase()))
}

fn contains(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(this(vm, args).contains(other(vm, args, 1))))
}

fn starts_with(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(this(vm, args).starts_with(other(vm, args, 1))))
}

fn ends_with(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(this(vm, args).ends_with(other(vm, args, 1))))
}

/// An empty separator splits into characters.
fn split(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (text, separator) = (this(vm, args), other(vm, args, 1));
    let parts: Vec<Value> = if separator.is_empty() {
        text.chars().map(|c| Value::str(c.to_string())).collect()
    } else {
        text.split(separator).map(Value::str).collect()
    };
    Ok(Value::array(parts))
}

/// An empty `from` matches nothing: the text comes back unchanged.
fn replace(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (text, from, to) = (this(vm, args), other(vm, args, 1), other(vm, args, 2));
    if from.is_empty() {
        return Ok(Value::str(text));
    }
    Ok(Value::str(text.replace(from, to)))
}

fn to_integer(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = this(vm, args);
    let digits = text.strip_prefix('-').unwrap_or(text);
    let parsed = (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<i64>().ok())
        .flatten();
    Ok(match parsed {
        Some(n) => Value::Int(n),
        None => invalid(vm, text, "integer"),
    })
}

fn to_decimal(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = this(vm, args);
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let parsed = (digits(whole) && fraction.is_none_or(digits))
        .then(|| Decimal::from_str_exact(text).ok())
        .flatten();
    Ok(match parsed {
        Some(d) => Value::decimal(d),
        None => invalid(vm, text, "decimal"),
    })
}

fn invalid(vm: &Vm<'_>, text: &str, target: &str) -> Value {
    let error = vm.std_record(
        "InvalidNumber",
        &[("text", Value::str(text)), ("target", Value::str(target))],
    );
    Value::failure(error, Vec::new())
}
