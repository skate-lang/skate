//! `@skate.map`, `@skate.set` and `@skate.iterator`.

use indexmap::{IndexMap, IndexSet};
use skate_vm::{Args, IterSource, Key, Shared, Trap, Value, Vm, heap};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.map.Map.size", map_size),
    ("@skate.map.Map.isEmpty", map_is_empty),
    ("@skate.map.Map.has", map_has),
    ("@skate.map.Map.set", map_set),
    ("@skate.map.Map.remove", map_remove),
    ("@skate.map.Map.keys", map_keys),
    ("@skate.map.Map.values", map_values),
    ("@skate.set.Set.size", set_size),
    ("@skate.set.Set.isEmpty", set_is_empty),
    ("@skate.set.Set.has", set_has),
    ("@skate.set.Set.add", set_add),
    ("@skate.set.Set.remove", set_remove),
    ("@skate.set.Set.union", set_union),
    ("@skate.set.Set.intersection", set_intersection),
    ("@skate.set.Set.difference", set_difference),
    ("@skate.set.Set.values", set_values),
    ("@skate.iterator.Iterator.toArray", iterator_to_array),
];

// ---- maps ----

fn map<'a>(vm: &'a Vm<'_>, args: Args) -> Result<&'a IndexMap<Key, Value>, Trap> {
    match vm.arg(args, 0) {
        Value::Map(map) => Ok(map),
        _ => Err(wrong("a map function called on a value that isn't a map")),
    }
}

fn map_mut<'a>(
    vm: &'a mut Vm<'_>,
    args: Args,
) -> Result<&'a mut Shared<IndexMap<Key, Value>>, Trap> {
    match vm.arg_mut(args, 0) {
        Value::Map(map) => Ok(map),
        _ => Err(wrong("changed a value that isn't a map")),
    }
}

fn map_size(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(map(vm, args)?.len() as i64))
}

fn map_is_empty(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(map(vm, args)?.is_empty()))
}

fn map_has(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = Key(vm.arg(args, 1).clone());
    Ok(Value::Bool(map(vm, args)?.contains_key(&key)))
}

fn map_set(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (key, value) = (vm.take_arg(args, 1), vm.take_arg(args, 2));
    heap::edit(map_mut(vm, args)?).insert(Key(key), value);
    Ok(Value::Null)
}

/// Keeps the other entries' order.
fn map_remove(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = Key(vm.take_arg(args, 1));
    let map = map_mut(vm, args)?;
    if map.contains_key(&key) {
        heap::edit(map).shift_remove(&key);
    }
    Ok(Value::Null)
}

fn map_keys(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    match vm.take_arg(args, 0) {
        Value::Map(map) => Ok(Value::iterator(IterSource::MapKeys(map))),
        _ => Err(wrong("the keys of a value that isn't a map")),
    }
}

fn map_values(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    match vm.take_arg(args, 0) {
        Value::Map(map) => Ok(Value::iterator(IterSource::MapValues(map))),
        _ => Err(wrong("the values of a value that isn't a map")),
    }
}

// ---- sets ----

fn set<'a>(vm: &'a Vm<'_>, args: Args, i: usize) -> Result<&'a IndexSet<Key>, Trap> {
    match vm.arg(args, i) {
        Value::Set(set) => Ok(set),
        _ => Err(wrong("a set function called on a value that isn't a set")),
    }
}

fn set_mut<'a>(vm: &'a mut Vm<'_>, args: Args) -> Result<&'a mut Shared<IndexSet<Key>>, Trap> {
    match vm.arg_mut(args, 0) {
        Value::Set(set) => Ok(set),
        _ => Err(wrong("changed a value that isn't a set")),
    }
}

fn set_size(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(set(vm, args, 0)?.len() as i64))
}

fn set_is_empty(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(set(vm, args, 0)?.is_empty()))
}

fn set_has(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let item = Key(vm.arg(args, 1).clone());
    Ok(Value::Bool(set(vm, args, 0)?.contains(&item)))
}

fn set_add(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let item = Key(vm.take_arg(args, 1));
    let set = set_mut(vm, args)?;
    if !set.contains(&item) {
        heap::edit(set).insert(item);
    }
    Ok(Value::Null)
}

/// Keeps the other items' order.
fn set_remove(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let item = Key(vm.take_arg(args, 1));
    let set = set_mut(vm, args)?;
    if set.contains(&item) {
        heap::edit(set).shift_remove(&item);
    }
    Ok(Value::Null)
}

fn set_union(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (a, b) = (set(vm, args, 0)?, set(vm, args, 1)?);
    Ok(Value::set(a.iter().chain(b.iter()).cloned().collect()))
}

fn set_intersection(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (a, b) = (set(vm, args, 0)?, set(vm, args, 1)?);
    Ok(Value::set(
        a.iter().filter(|k| b.contains(*k)).cloned().collect(),
    ))
}

fn set_difference(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (a, b) = (set(vm, args, 0)?, set(vm, args, 1)?);
    Ok(Value::set(
        a.iter().filter(|k| !b.contains(*k)).cloned().collect(),
    ))
}

fn set_values(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    match vm.take_arg(args, 0) {
        Value::Set(set) => Ok(Value::iterator(IterSource::Set(set))),
        _ => Err(wrong("the values of a value that isn't a set")),
    }
}

// ---- iterators ----

fn iterator_to_array(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Iterator(iter) = vm.arg(args, 0) else {
        return Err(wrong("read a value that isn't an iterator"));
    };
    let mut iter = iter.borrow_mut();
    let mut items = Vec::new();
    while !iter.done() {
        items.extend(iter.next());
    }
    Ok(Value::array(items))
}
