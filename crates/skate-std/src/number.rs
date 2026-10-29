//! `@skate.number`: the `self` functions of the number types.

use rust_decimal::{Decimal, RoundingStrategy};
use skate_vm::{Args, Trap, TrapKind, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[
    ("@skate.number.integer.quotient", quotient),
    ("@skate.number.integer.wrappingAdd", wrapping_add),
    ("@skate.number.integer.saturatingAdd", saturating_add),
    ("@skate.number.integer.checkedAdd", checked_add),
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

fn quotient(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (x, y) = ints(vm, args);
    if y == 0 {
        return Err(Trap::new(
            TrapKind::DivisionByZero,
            format!("`{x}.quotient(0)` divides by zero"),
        ));
    }
    x.checked_div(y).map(Value::Int).ok_or_else(|| {
        Trap::new(
            TrapKind::IntegerOverflow,
            format!("`{x}.quotient({y})` is out of range for `integer`"),
        )
    })
}

fn wrapping_add(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (x, y) = ints(vm, args);
    Ok(Value::Int(x.wrapping_add(y)))
}

fn saturating_add(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (x, y) = ints(vm, args);
    Ok(Value::Int(x.saturating_add(y)))
}

fn checked_add(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (x, y) = ints(vm, args);
    Ok(match x.checked_add(y) {
        Some(sum) => Value::Int(sum),
        None => {
            let sum = i128::from(x) + i128::from(y);
            let error = vm.std_record(
                "OutOfRange",
                &[
                    ("value", Value::str(sum.to_string())),
                    ("target", Value::str("integer")),
                ],
            );
            Value::failure(error, Vec::new())
        }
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
