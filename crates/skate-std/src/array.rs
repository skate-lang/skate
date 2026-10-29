//! `@skate.array`: the `self` functions of arrays.

use skate_vm::{Args, Trap, Value, Vm, heap};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.array.$Item[].length", length),
    ("@skate.array.$Item[].isEmpty", is_empty),
    ("@skate.array.$Item[].map", map),
    ("@skate.array.$Item[].filter", filter),
    ("@skate.array.$Item[].reduce", reduce),
    ("@skate.array.$Item[].find", find),
    ("@skate.array.$Item[].some", some),
    ("@skate.array.$Item[].every", every),
    ("@skate.array.$Item[].tryMap", try_map),
    ("@skate.array.string[].join", join),
    ("@skate.array.$Item[].push", push),
    ("@skate.array.$Item[].insert", insert),
];

/// The array argument `i`, moved out (so a closure called with its items
/// can't see it changed).
fn items(vm: &mut Vm<'_>, args: Args, i: usize) -> Result<skate_vm::Shared<Vec<Value>>, Trap> {
    match vm.take_arg(args, i) {
        Value::Array(items) => Ok(items),
        _ => Err(wrong(
            "an array function called on a value that isn't an array",
        )),
    }
}

fn len(vm: &Vm<'_>, args: Args) -> usize {
    match vm.arg(args, 0) {
        Value::Array(items) => items.len(),
        _ => 0,
    }
}

fn length(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(len(vm, args) as i64))
}

fn is_empty(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(len(vm, args) == 0))
}

fn map(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (items, transform) = (items(vm, args, 0)?, vm.take_arg(args, 1));
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        out.push(vm.call_value(&transform, vec![item.clone()])?);
    }
    Ok(Value::array(out))
}

fn filter(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (items, keep) = (items(vm, args, 0)?, vm.take_arg(args, 1));
    let mut out = Vec::new();
    for item in items.iter() {
        if vm.call_value(&keep, vec![item.clone()])?.as_bool() {
            out.push(item.clone());
        }
    }
    Ok(Value::array(out))
}

fn reduce(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let items = items(vm, args, 0)?;
    let (mut total, combine) = (vm.take_arg(args, 1), vm.take_arg(args, 2));
    for item in items.iter() {
        total = vm.call_value(&combine, vec![total, item.clone()])?;
    }
    Ok(total)
}

fn find(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (items, matches) = (items(vm, args, 0)?, vm.take_arg(args, 1));
    for item in items.iter() {
        if vm.call_value(&matches, vec![item.clone()])?.as_bool() {
            return Ok(item.clone());
        }
    }
    Ok(Value::Null)
}

fn some(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (items, test) = (items(vm, args, 0)?, vm.take_arg(args, 1));
    for item in items.iter() {
        if vm.call_value(&test, vec![item.clone()])?.as_bool() {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

fn every(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (items, test) = (items(vm, args, 0)?, vm.take_arg(args, 1));
    for item in items.iter() {
        if !vm.call_value(&test, vec![item.clone()])?.as_bool() {
            return Ok(Value::Bool(false));
        }
    }
    Ok(Value::Bool(true))
}

/// The first failure comes back as it is, trace included.
fn try_map(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (items, transform) = (items(vm, args, 0)?, vm.take_arg(args, 1));
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        let result = vm.call_value(&transform, vec![item.clone()])?;
        if matches!(result, Value::Failure(_)) {
            return Ok(result);
        }
        out.push(result.unwrap_ok());
    }
    Ok(Value::ok(Value::array(out)))
}

fn join(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let separator = vm.arg(args, 1).as_str().to_string();
    let Value::Array(items) = vm.arg(args, 0) else {
        return Err(wrong("joined a value that isn't an array"));
    };
    let parts: Vec<&str> = items.iter().map(Value::as_str).collect();
    Ok(Value::str(parts.join(&separator)))
}

fn push(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let item = vm.take_arg(args, 1);
    let Value::Array(items) = vm.arg_mut(args, 0) else {
        return Err(wrong("pushed onto a value that isn't an array"));
    };
    heap::edit(items).push(item);
    Ok(Value::Null)
}

fn insert(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let index = vm.arg(args, 1).as_int();
    let item = vm.take_arg(args, 2);
    let Value::Array(items) = vm.arg_mut(args, 0) else {
        return Err(wrong("inserted into a value that isn't an array"));
    };
    let len = items.len();
    match usize::try_from(index).ok().filter(|&i| i <= len) {
        Some(i) => heap::edit(items).insert(i, item),
        None => {
            return Err(panic(format!(
                "can't insert at index {index}: the array has {len} items (insert at 0 to {len})"
            )));
        }
    }
    Ok(Value::Null)
}
