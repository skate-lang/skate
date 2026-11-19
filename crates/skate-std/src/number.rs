//! `@skate.number`: the `self` functions of the number types, and
//! reading one from text.

use rust_decimal::{Decimal, RoundingStrategy};
use skate_vm::{Args, Trap, TrapKind, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[
    ("@skate.number.integer.parse", parse_integer),
    ("@skate.number.decimal.parse", parse_decimal),
    ("@skate.number.integer.divideWhole", divide_whole),
    ("@skate.number.decimal.round", round),
    ("@skate.number.decimal.toFixed", to_fixed),
    ("@skate.number.float.toFixed", float_to_fixed),
    ("@skate.number.integer.compare", crate::compare_values),
    ("@skate.number.float.compare", crate::compare_values),
    ("@skate.number.decimal.compare", crate::compare_values),
];

fn ints(vm: &Vm<'_>, args: Args) -> (i64, i64) {
    (vm.arg(args, 0).as_int(), vm.arg(args, 1).as_int())
}

fn divide_whole(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (x, y) = ints(vm, args);
    if y == 0 {
        return Err(Trap::new(
            TrapKind::DivisionByZero,
            format!("`{x}.divideWhole(0)` divides by zero"),
        ));
    }
    x.checked_div(y).map(Value::Int).ok_or_else(|| {
        Trap::new(
            TrapKind::IntegerOverflow,
            format!("`{x}.divideWhole({y})` is out of range for `integer`"),
        )
    })
}

/// Decimal places: 0 to 28.
fn places(vm: &Vm<'_>, args: Args, function: &str) -> Result<u32, Trap> {
    let places = vm.arg(args, 1).as_int();
    u32::try_from(places)
        .ok()
        .filter(|&p| p <= 28)
        .ok_or_else(|| {
            panic(format!(
                "`{function}({places})`: a number is written with 0 to 28 places"
            ))
        })
}

fn rounded(vm: &Vm<'_>, args: Args, places: u32) -> Decimal {
    vm.arg(args, 0)
        .as_decimal()
        .round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero)
}

fn round(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let places = places(vm, args, "round")?;
    Ok(Value::decimal(rounded(vm, args, places)))
}

fn to_fixed(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let places = places(vm, args, "toFixed")?;
    let mut value = rounded(vm, args, places);
    value.rescale(places);
    Ok(Value::str(value.to_string()))
}

/// A `float` with `places` places: its exact value rounded like a
/// `decimal`'s (halves away from zero), so `2.5.toFixed(0)` is `'3'` for
/// both types.
fn float_to_fixed(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let places = places(vm, args, "toFixed")?;
    let float = vm.arg(args, 0).as_float();
    if !float.is_finite() {
        return Err(panic(format!(
            "`toFixed` on {float}: only a finite number has digits to write"
        )));
    }
    let text = match Decimal::from_f64_retain(float) {
        Some(exact) => {
            let mut value =
                exact.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
            value.rescale(places);
            value.to_string()
        }
        // Beyond a decimal's range (about 7.9e28), so a whole number.
        None => format!("{float:.0$}", places as usize),
    };
    Ok(Value::str(text))
}

/// `integer.parse(text)`: a whole number in decimal digits, with an
/// optional `-`.
fn parse_integer(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str();
    let digits = text.strip_prefix('-').unwrap_or(text);
    let parsed = (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<i64>().ok())
        .flatten();
    Ok(match parsed {
        Some(n) => Value::Int(n),
        None => invalid(vm, text, "integer"),
    })
}

/// `decimal.parse(text)`: a decimal such as `12.50`, with an optional `-`.
fn parse_decimal(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str();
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
