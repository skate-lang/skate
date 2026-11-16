//! `@skate.redis`: commands built from `redis` templates.
//!
//! The checker has split a template into words and checked each hole's
//! type, so the natives here only assemble: a command is a `RedisParts`
//! record, its text form with `?` for each value and its arguments as
//! bytes, each in a `Secret` so no rendering, log or codec shows one.

use skate_bytecode::{TypeDesc, Width};
use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.redis.words", words),
    ("@skate.redis.argument", argument),
    ("@skate.redis.command", command),
];

/// The record a `RedisCommand` is.
const PARTS: &str = "RedisParts";

/// A command of these arguments, shown as `shown`.
fn parts(vm: &Vm<'_>, shown: String, arguments: Vec<Value>) -> Value {
    vm.std_record(
        PARTS,
        &[
            ("shown", Value::str(shown)),
            ("arguments", Value::array(arguments)),
        ],
    )
}

/// One argument: its bytes, kept secret.
fn kept(data: Vec<u8>) -> Value {
    Value::secret(Value::bytes(data))
}

/// Words written in the template, each one argument.
fn words(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(texts) = vm.arg(args, 0) else {
        return Err(wrong("a command's words that aren't an array"));
    };
    let arguments = texts
        .iter()
        .map(|text| kept(text.as_str().as_bytes().to_vec()))
        .collect();
    let shown = vm.arg(args, 1).as_str().to_string();
    Ok(parts(vm, shown, arguments))
}

/// A hole: one argument, or one per item of an array, each shown `?`.
fn argument(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("a hole in a command without its type"));
    };
    let arguments = spread(vm.arg(args, 0), &ty)?;
    let shown = vec!["?"; arguments.len()].join(" ");
    Ok(parts(vm, shown, arguments))
}

/// The arguments a hole's value of type `ty` makes.
pub(crate) fn spread(value: &Value, ty: &TypeDesc) -> Result<Vec<Value>, Trap> {
    match (value, ty) {
        (Value::Array(items), TypeDesc::Array(item)) => {
            items.iter().map(|value| one(value, item)).collect()
        }
        _ => Ok(vec![one(value, ty)?]),
    }
}

fn one(value: &Value, ty: &TypeDesc) -> Result<Value, Trap> {
    let (value, ty) = match (value, ty) {
        (Value::Secret(hidden), TypeDesc::Secret(inner)) => (&hidden.0, &**inner),
        (Value::Secret(hidden), _) => (&hidden.0, ty),
        _ => (value, ty),
    };
    Ok(match value {
        // Shared, not copied: a large value isn't held twice.
        Value::Bytes(_) => Value::secret(value.clone()),
        Value::Str(text) => kept(text.as_bytes().to_vec()),
        // A number as Skate writes it in text: the width says how the
        // bits read, which the value alone can't.
        Value::Int(_) | Value::Float(_) | Value::Decimal(_) => {
            kept(skate_vm::text(value, width(ty)).into_bytes())
        }
        _ => return Err(wrong("a hole in a command of a type it can't hold")),
    })
}

/// The width a number of type `ty` has.
fn width(ty: &TypeDesc) -> Width {
    match ty {
        TypeDesc::Int(width) | TypeDesc::Float(width) => *width,
        _ => Width::S64,
    }
}

/// The parts of a template put together, in order.
fn command(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(all) = vm.arg(args, 0).clone() else {
        return Err(wrong("a command's parts that aren't an array"));
    };
    let mut shown: Vec<String> = Vec::new();
    let mut arguments: Vec<Value> = Vec::new();
    for part in all.iter() {
        let text = vm.field(part, "shown");
        if !text.as_str().is_empty() {
            shown.push(text.as_str().to_string());
        }
        if let Value::Array(items) = vm.field(part, "arguments") {
            arguments.extend(items.iter().cloned());
        }
    }
    Ok(parts(vm, shown.join(" "), arguments))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A number in a hole is written as Skate writes it in text, by its
    /// own width: the largest `u64` isn't `-1`, and an `f32` isn't
    /// widened to a long `f64` expansion.
    #[test]
    fn a_hole_is_one_argument_of_its_bytes() {
        let bytes = |values: Vec<Value>| -> Vec<Vec<u8>> {
            values
                .into_iter()
                .map(|value| match value {
                    Value::Secret(hidden) => match &hidden.0 {
                        Value::Bytes(data) => data.to_vec(),
                        other => panic!("not bytes: {other:?}"),
                    },
                    other => panic!("not kept secret: {other:?}"),
                })
                .collect()
        };
        let binary = vec![0x00, 0xff, 0x7f, 0x80, 0x0a, 0x0d, 0x20];
        assert_eq!(
            bytes(spread(&Value::bytes(binary.clone()), &TypeDesc::Bytes).unwrap()),
            vec![binary]
        );
        assert_eq!(
            bytes(spread(&Value::str("a key\nwith a line"), &TypeDesc::String).unwrap()),
            vec![b"a key\nwith a line".to_vec()]
        );
        assert_eq!(
            bytes(spread(&Value::Int(-1), &TypeDesc::Int(Width::U64)).unwrap()),
            vec![b"18446744073709551615".to_vec()]
        );
        assert_eq!(
            bytes(spread(&Value::Int(-1), &TypeDesc::Int(Width::S64)).unwrap()),
            vec![b"-1".to_vec()]
        );
        assert_eq!(
            bytes(
                spread(
                    &Value::Float(f64::from(0.1f32)),
                    &TypeDesc::Float(Width::F32)
                )
                .unwrap()
            ),
            vec![b"0.1".to_vec()]
        );
        let secret = Value::secret(Value::str("hunter2"));
        assert_eq!(
            bytes(spread(&secret, &TypeDesc::Secret(Box::new(TypeDesc::String))).unwrap()),
            vec![b"hunter2".to_vec()]
        );
        let ids = Value::array(vec![Value::Int(7), Value::Int(-8)]);
        assert_eq!(
            bytes(spread(&ids, &TypeDesc::Array(Box::new(TypeDesc::Int(Width::S32)))).unwrap()),
            vec![b"7".to_vec(), b"-8".to_vec()]
        );
        let none = Value::array(Vec::new());
        assert!(
            spread(&none, &TypeDesc::Array(Box::new(TypeDesc::String)))
                .unwrap()
                .is_empty()
        );
    }
}
