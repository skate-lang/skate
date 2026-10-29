//! `@skate.string`: the `self` functions of `string`.

use rust_decimal::Decimal;
use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[
    ("@skate.string.string.compare", crate::compare_values),
    ("@skate.string.string.length", length),
    ("@skate.string.string.byteLength", byte_length),
    ("@skate.string.string.trim", trim),
    ("@skate.string.string.toUpperCase", to_upper_case),
    ("@skate.string.string.toLowerCase", to_lower_case),
    ("@skate.string.string.contains", contains),
    ("@skate.string.string.startsWith", starts_with),
    ("@skate.string.string.endsWith", ends_with),
    ("@skate.string.string.indexOf", index_of),
    ("@skate.string.string.lastIndexOf", last_index_of),
    ("@skate.string.string.split", split),
    ("@skate.string.string.replace", replace),
    ("@skate.string.string.padStart", pad_start),
    ("@skate.string.string.padEnd", pad_end),
    ("@skate.string.string.toInteger", to_integer),
    ("@skate.string.string.toDecimal", to_decimal),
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

/// A `limit` argument: `None` for no limit; below 1 panics.
fn limit(vm: &Vm<'_>, args: Args, i: usize, function: &str) -> Result<Option<usize>, Trap> {
    match vm.arg(args, i) {
        Value::Null => Ok(None),
        value => match usize::try_from(value.as_int()) {
            Ok(n) if n >= 1 => Ok(Some(n)),
            _ => Err(panic(format!(
                "`{function}`'s limit must be at least 1, not {}: pass `null` (or leave it out) for no limit",
                value.as_int()
            ))),
        },
    }
}

/// An empty separator splits into characters. With a limit, the last
/// part holds the rest of the text.
fn split(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let limit = limit(vm, args, 2, "split")?.unwrap_or(usize::MAX);
    let (text, separator) = (this(vm, args), other(vm, args, 1));
    let parts: Vec<Value> = if separator.is_empty() {
        let mut parts: Vec<Value> = Vec::new();
        for (i, (at, c)) in text.char_indices().enumerate() {
            if i + 1 == limit {
                parts.push(Value::str(&text[at..]));
                break;
            }
            parts.push(Value::str(c.to_string()));
        }
        parts
    } else {
        text.splitn(limit, separator).map(Value::str).collect()
    };
    Ok(Value::array(parts))
}

/// An empty `from` matches nothing: the text comes back unchanged. With
/// a limit, only that many occurrences change, from the start.
fn replace(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let limit = limit(vm, args, 3, "replace")?;
    let (text, from, to) = (this(vm, args), other(vm, args, 1), other(vm, args, 2));
    if from.is_empty() {
        return Ok(Value::str(text));
    }
    Ok(Value::str(match limit {
        Some(n) => text.replacen(from, to, n),
        None => text.replace(from, to),
    }))
}

fn pad_start(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    pad(vm, args, "padStart", true)
}

fn pad_end(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    pad(vm, args, "padEnd", false)
}

/// The text made `length` characters long with `filler`, repeated and
/// cut to fit; text that long already comes back unchanged.
fn pad(vm: &Vm<'_>, args: Args, function: &str, start: bool) -> Result<Value, Trap> {
    let (text, length, filler) = (this(vm, args), vm.arg(args, 1).as_int(), other(vm, args, 2));
    if filler.is_empty() {
        return Err(panic(format!(
            "`{function}` can't pad with empty text: pass at least one character, such as `' '`"
        )));
    }
    let missing = usize::try_from(length)
        .unwrap_or(0)
        .saturating_sub(text.chars().count());
    let padding: String = filler.chars().cycle().take(missing).collect();
    Ok(Value::str(if start {
        padding + text
    } else {
        format!("{text}{padding}")
    }))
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

fn index_of(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = this(vm, args);
    Ok(characters_before(text, text.find(other(vm, args, 1))))
}

fn last_index_of(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = this(vm, args);
    Ok(characters_before(text, text.rfind(other(vm, args, 1))))
}

/// A byte offset as a position in characters, or `null` for none.
fn characters_before(text: &str, at: Option<usize>) -> Value {
    at.map_or(Value::Null, |at| {
        Value::Int(text[..at].chars().count() as i64)
    })
}
