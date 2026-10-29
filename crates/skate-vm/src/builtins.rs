//! The language's own natives: iteration over maps, sets and iterators,
//! and building maps and sets by conversion.

use crate::trap::{Trap, TrapKind};
use crate::value::{IterSource, Key, Piece, Query, Template, Value, unshare};
use crate::vm::{Args, NativeTable, Vm, iterator, new_map, new_set};

pub(crate) fn register(table: &mut NativeTable) {
    table.register("iterate", iterate);
    table.register("iterator_done", iterator_done);
    table.register("iterator_next", iterator_next);
    table.register("map_from_record", map_from_record);
    table.register("map_from_pairs", map_from_pairs);
    table.register("set_from", set_from);
    table.register("template_join", template_join);
    table.register("sql_join", sql_join);
}

/// `queries.join(separator)`: one query, the separator (itself a query,
/// so never data) between each two.
fn sql_join(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Sql(separator) = vm.arg(args, 1).clone() else {
        return Err(wrong("joined queries with a separator that isn't a query"));
    };
    let Value::Array(items) = vm.take_arg(args, 0) else {
        return Err(wrong("joined a value that isn't an array"));
    };
    let mut joined = Query::default();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            joined.append(&separator);
        }
        if let Value::Sql(query) = item {
            joined.append(query);
        }
    }
    Ok(Value::sql(joined))
}

/// `templates.join(separator)`: one template, its placeholders all of
/// theirs.
fn template_join(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let separator = vm.arg(args, 1).as_str().to_string();
    let Value::Array(items) = vm.take_arg(args, 0) else {
        return Err(wrong("joined a value that isn't an array"));
    };
    let mut joined = Template::default();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            joined.push_text(&separator);
        }
        match item {
            Value::Template(template) => {
                for piece in &template.pieces {
                    match piece {
                        Piece::Text(text) => joined.push_text(text),
                        placeholder => joined.pieces.push(placeholder.clone()),
                    }
                }
            }
            text => joined.push_text(text.as_str()),
        }
    }
    Ok(finished(joined))
}

/// A template, or its text once it has no placeholders.
fn finished(template: Template) -> Value {
    match template.finish() {
        Some(text) => Value::str(text),
        None => Value::template(template),
    }
}

fn wrong(what: &str) -> Trap {
    Trap::new(TrapKind::Unreachable, format!("{what} (a compiler bug)"))
}

/// An iterator over a collection: a map's entries, a set's items.
fn iterate(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let source = match vm.take_arg(args, 0) {
        Value::Array(items) => IterSource::Array(items),
        Value::Map(map) => IterSource::Map(map),
        Value::Set(set) => IterSource::Set(set),
        Value::Iterator(iter) => return Ok(Value::Iterator(iter)),
        _ => return Err(wrong("iterated over a value that isn't a collection")),
    };
    Ok(iterator(source))
}

fn iterator_done(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    match vm.arg(args, 0) {
        Value::Iterator(iter) => Ok(Value::Bool(iter.borrow().done())),
        _ => Err(wrong(
            "asked a value that isn't an iterator whether it's done",
        )),
    }
}

fn iterator_next(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    match vm.arg(args, 0) {
        Value::Iterator(iter) => iter
            .borrow_mut()
            .next()
            .ok_or_else(|| wrong("read past an iterator's end")),
        _ => Err(wrong(
            "read the next item of a value that isn't an iterator",
        )),
    }
}

/// `Map({ apple: 1.20 })`: field names to values.
fn map_from_record(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Record(record) = vm.take_arg(args, 0) else {
        return Err(wrong("made a map from a value that isn't a record"));
    };
    let code = vm.code();
    let layout = &code.layouts[usize::from(record.tag)];
    let mut map = new_map();
    let record = unshare(record);
    for (field, value) in layout.fields.iter().zip(record.fields) {
        let name = &code.fields[usize::from(field.0)];
        map.insert(Key(Value::str(name.clone())), value);
    }
    Ok(Value::map(map))
}

/// `Map([[1, 'one']])`: a later pair replaces an earlier one.
fn map_from_pairs(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(pairs) = vm.take_arg(args, 0) else {
        return Err(wrong(
            "made a map from a value that isn't an array of pairs",
        ));
    };
    let mut map = new_map();
    for pair in unshare(pairs) {
        let Value::Array(pair) = pair else {
            return Err(wrong("a pair that isn't a tuple"));
        };
        let mut pair = unshare(pair).into_iter();
        let (Some(key), Some(value)) = (pair.next(), pair.next()) else {
            return Err(wrong("a pair without two items"));
        };
        map.insert(Key(key), value);
    }
    Ok(Value::map(map))
}

/// `Set(items)` from any iterable, dropping repeats.
fn set_from(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let mut set = new_set();
    match vm.take_arg(args, 0) {
        Value::Array(items) => set.extend(unshare(items).into_iter().map(Key)),
        Value::Set(items) => return Ok(Value::Set(items)),
        Value::Map(map) => set.extend(
            map.iter()
                .map(|(k, v)| Key(Value::array(vec![k.0.clone(), v.clone()]))),
        ),
        Value::Iterator(iter) => {
            let mut iter = iter.borrow_mut();
            while let Some(item) = iter.next() {
                set.insert(Key(item));
                if iter.done() {
                    break;
                }
            }
        }
        _ => return Err(wrong("made a set from a value that isn't a collection")),
    }
    Ok(Value::set(set))
}
