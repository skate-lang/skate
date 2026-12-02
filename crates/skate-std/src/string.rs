//! `@skate.string`: the `self` functions of `string`.

use skate_vm::heap::{estimate_array, estimate_text};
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
    ("@skate.string.string.slice", slice),
    ("@skate.string.string.toCodePoints", to_code_points),
    ("@skate.string.string.fromCodePoints", from_code_points),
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

fn to_code_points(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    vm.room_for(estimate_array(this(vm, args).chars().count()))?;
    let points = this(vm, args)
        .chars()
        .map(|c| Value::Int(i64::from(u32::from(c))));
    Ok(Value::array(points.collect()))
}

/// `string.fromCodePoints(points)`: the first number that isn't a
/// character is an `InvalidCodePoint`, a failure rather than a panic,
/// since the numbers usually come from text that was read.
fn from_code_points(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(points) = vm.arg(args, 0) else {
        return Err(panic("`string.fromCodePoints` was given something else"));
    };
    let mut text = String::with_capacity(points.len());
    let mut refused = None;
    for (at, point) in points.iter().enumerate() {
        let value = point.as_int();
        match u32::try_from(value).ok().and_then(char::from_u32) {
            Some(c) => text.push(c),
            None => {
                refused = Some((at, value));
                break;
            }
        }
    }
    Ok(match refused {
        None => Value::str(text),
        Some((at, value)) => {
            let at = Value::Int(i64::try_from(at).unwrap_or(i64::MAX));
            let error = vm.std_record(
                "InvalidCodePoint",
                &[("at", at), ("value", Value::Int(value))],
            );
            Value::failure(error, Vec::new())
        }
    })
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

/// `text.slice(start, end)`: the array's rules, counted in characters
/// (code points), as `length` and `indexOf` count.
fn slice(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (start, end) = (vm.arg(args, 1).as_int(), vm.arg(args, 2).as_int());
    if start < 0 || end < 0 {
        let negative = if start < 0 { start } else { end };
        return Err(panic(format!(
            "can't slice from a negative index ({negative}): count from the end with `text.length - {}`",
            negative.unsigned_abs()
        )));
    }
    let text = this(vm, args);
    let (start, end) = (start as usize, end as usize);
    // The byte offset where the `count`th character from `from` starts;
    // a count past the last character stops at the end.
    let offset = |from: usize, count: usize| {
        text[from..]
            .char_indices()
            .nth(count)
            .map_or(text.len(), |(i, _)| from + i)
    };
    let from = offset(0, start.min(end));
    let to = offset(from, end - start.min(end));
    Ok(Value::str(&text[from..to]))
}

/// A `limit` argument: `None` for no limit; below 1 panics.
pub(crate) fn limit(
    vm: &Vm<'_>,
    args: Args,
    i: usize,
    function: &str,
) -> Result<Option<usize>, Trap> {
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
/// part holds the rest of the text. The parts are counted first, so a
/// split too large for the run's memory is refused before it's made.
fn split(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let limit = limit(vm, args, 2, "split")?.unwrap_or(usize::MAX);
    let (text, separator) = (this(vm, args), other(vm, args, 1));
    let parts = if separator.is_empty() {
        text.chars().count()
    } else {
        text.matches(separator).count().saturating_add(1)
    }
    .min(limit);
    vm.room_for(
        estimate_array(parts)
            .saturating_add(parts.saturating_mul(estimate_text(0)))
            .saturating_add(text.len()),
    )?;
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
/// a limit, only that many occurrences change, from the start. The
/// result's length is worked out first, so text too long for the run's
/// memory is refused before it's made.
fn replace(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let limit = limit(vm, args, 3, "replace")?;
    let (text, from, to) = (this(vm, args), other(vm, args, 1), other(vm, args, 2));
    if from.is_empty() {
        return Ok(Value::str(text));
    }
    let count = text.matches(from).take(limit.unwrap_or(usize::MAX)).count();
    let length = (text.len() - count * from.len()).saturating_add(count.saturating_mul(to.len()));
    vm.room_for(estimate_text(length))?;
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
/// cut to fit; text that long already comes back unchanged. Padding too
/// long for the run's memory is refused before it's made.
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
    // Whole turns of the filler, then the characters of a part turn.
    let turn = filler.chars().count();
    let part: usize = filler
        .chars()
        .take(missing % turn)
        .map(char::len_utf8)
        .sum();
    let bytes = (missing / turn)
        .saturating_mul(filler.len())
        .saturating_add(part);
    vm.room_for(estimate_text(text.len().saturating_add(bytes)))?;
    let padding: String = filler.chars().cycle().take(missing).collect();
    Ok(Value::str(if start {
        padding + text
    } else {
        format!("{text}{padding}")
    }))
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
