//! `@skate.array`: the `self` functions of arrays.

use std::cmp::Ordering;
use std::rc::Rc;

use skate_vm::{Args, Trap, Value, Vm, equal, heap};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.array.$Item[].length", length),
    ("@skate.array.$Item[].map", map),
    ("@skate.array.$Item[].filter", filter),
    ("@skate.array.$Item[].reduce", reduce),
    ("@skate.array.$Item[].find", find),
    ("@skate.array.$Item[].findIndex", find_index),
    ("@skate.array.$Item[].indexOf", index_of),
    ("@skate.array.$Item[].lastIndexOf", last_index_of),
    ("@skate.array.$Item[].has", has),
    ("@skate.array.$Item[].slice", slice),
    ("@skate.array.$Item[].some", some),
    ("@skate.array.$Item[].every", every),
    ("@skate.array.$Item[].tryMap", try_map),
    ("@skate.array.string[].join", join),
    ("@skate.array.$Item[].push", push),
    ("@skate.array.$Item[].insert", insert),
    ("@skate.array.$Item[].pop", pop),
    ("@skate.array.$Item[].shift", shift),
    ("@skate.array.$Item[].remove", remove),
    ("@skate.array.$Item[].sort", sort),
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
    let (combine, mut total) = (vm.take_arg(args, 1), vm.take_arg(args, 2));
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

fn find_index(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (items, matches) = (items(vm, args, 0)?, vm.take_arg(args, 1));
    for (i, item) in items.iter().enumerate() {
        if vm.call_value(&matches, vec![item.clone()])?.as_bool() {
            return Ok(Value::Int(i as i64));
        }
    }
    Ok(Value::Null)
}

/// Where an item equal to the argument is, first or last.
fn position(vm: &Vm<'_>, args: Args, last: bool) -> Option<usize> {
    let Value::Array(items) = vm.arg(args, 0) else {
        return None;
    };
    let wanted = vm.arg(args, 1);
    if last {
        items.iter().rposition(|item| equal(item, wanted))
    } else {
        items.iter().position(|item| equal(item, wanted))
    }
}

fn index_of(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(position(vm, args, false).map_or(Value::Null, |i| Value::Int(i as i64)))
}

fn last_index_of(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(position(vm, args, true).map_or(Value::Null, |i| Value::Int(i as i64)))
}

fn has(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(position(vm, args, false).is_some()))
}

fn slice(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (start, end) = (vm.arg(args, 1).as_int(), vm.arg(args, 2).as_int());
    if start < 0 || end < 0 {
        let negative = if start < 0 { start } else { end };
        return Err(panic(format!(
            "can't slice from a negative index ({negative}): count from the end with `items.length - {}`",
            negative.unsigned_abs()
        )));
    }
    let Value::Array(items) = vm.arg(args, 0) else {
        return Err(wrong("sliced a value that isn't an array"));
    };
    let len = items.len();
    let end = (end as usize).min(len);
    let start = (start as usize).min(end);
    Ok(Value::array(items[start..end].to_vec()))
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
    // Measured first, so text too long for the run's memory is refused
    // before it's made.
    let length = items
        .iter()
        .map(|item| item.as_str().len())
        .fold(0usize, usize::saturating_add)
        .saturating_add(
            separator
                .len()
                .saturating_mul(items.len().saturating_sub(1)),
        );
    vm.room_for(skate_vm::heap::estimate_text(length))?;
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

/// Takes an item out of the array argument, at the end or the start.
fn take_end(vm: &mut Vm<'_>, args: Args, first: bool) -> Result<Value, Trap> {
    let Value::Array(items) = vm.arg_mut(args, 0) else {
        return Err(wrong("took an item from a value that isn't an array"));
    };
    if items.is_empty() {
        return Ok(Value::Null);
    }
    let mut items = heap::edit(items);
    Ok(if first {
        items.remove(0)
    } else {
        items.pop().unwrap_or_default()
    })
}

fn pop(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    take_end(vm, args, false)
}

fn shift(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    take_end(vm, args, true)
}

fn remove(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let index = vm.arg(args, 1).as_int();
    let Value::Array(items) = vm.arg_mut(args, 0) else {
        return Err(wrong("removed from a value that isn't an array"));
    };
    let len = items.len();
    match usize::try_from(index).ok().filter(|&i| i < len) {
        Some(i) => Ok(heap::edit(items).remove(i)),
        None => Err(panic(format!(
            "can't remove index {index}: the array has {len} items (indexes 0 to {})",
            len.saturating_sub(1)
        ))),
    }
}

/// The items in order, as a new array. The array is moved out of its
/// argument, so when this call holds the only reference to it (`items =
/// items.sort()`, where `items` is moved into the call at its last use)
/// its items are sorted without being copied; a shared array's are
/// copied first, and the array is left as it was.
fn sort(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let compare = vm.take_arg(args, 1);
    let mut list = match Rc::try_unwrap(items(vm, args, 0)?) {
        Ok(only) => only.into_inner(),
        Err(shared) => shared.to_vec(),
    };
    let mut order = |a: &Value, b: &Value| -> Result<Ordering, Trap> {
        if matches!(compare, Value::Null) {
            return crate::compare(a, b)
                .ok_or_else(|| wrong("sorted items with no built-in order"));
        }
        let answer = vm.call_value(&compare, vec![a.clone(), b.clone()])?;
        match answer.as_str() {
            "less" => Ok(Ordering::Less),
            "equal" => Ok(Ordering::Equal),
            "greater" => Ok(Ordering::Greater),
            _ => Err(wrong("a comparison that didn't return an `Ordering`")),
        }
    };
    merge_sort(&mut list, &mut order)?;
    Ok(Value::array(list))
}

/// A stable merge sort whose comparison can fail (a Skate function that
/// panics or runs out of time). An inconsistent comparison gives some
/// order, never a crash.
fn merge_sort(
    list: &mut Vec<Value>,
    order: &mut impl FnMut(&Value, &Value) -> Result<Ordering, Trap>,
) -> Result<(), Trap> {
    if list.len() < 2 {
        return Ok(());
    }
    let mut right = list.split_off(list.len() / 2);
    merge_sort(list, order)?;
    merge_sort(&mut right, order)?;
    let left = std::mem::take(list);
    list.reserve(left.len() + right.len());
    let (mut left, mut right) = (left.into_iter().peekable(), right.into_iter().peekable());
    while let (Some(a), Some(b)) = (left.peek(), right.peek()) {
        // Equal items keep their order: the left one goes first.
        let next = if order(b, a)? == Ordering::Less {
            right.next()
        } else {
            left.next()
        };
        list.extend(next);
    }
    list.extend(left);
    list.extend(right);
    Ok(())
}
