//! The language's own natives: iteration over maps, sets and iterators,
//! and building maps and sets by conversion.

use crate::fields::{Narrowing, written_fields};
use crate::trap::{Trap, TrapKind};
use skate_bytecode::TypeDesc;

use crate::value::{IterSource, Key, Piece, Query, Template, Value, unshare};
use crate::vm::{Args, NativeTable, Vm, iterator, new_map, new_set};

pub(crate) fn register(table: &mut NativeTable) {
    table.register("iterate", iterate);
    table.register("map_entries", map_entries);
    table.register("iterator_done", iterator_done);
    table.register("iterator_next", iterator_next);
    table.register("map_from_record", map_from_record);
    table.register("set_from", set_from);
    table.register("bytes_from_text", bytes_from_text);
    table.register("text_from_bytes", text_from_bytes);
    table.register("template_join", template_join);
    table.register("sql_join", sql_join);
}

/// `bytes(text)`: the text's UTF-8 bytes. A `string` is UTF-8 already,
/// so this never fails.
fn bytes_from_text(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Str(text) = vm.take_arg(args, 0) else {
        return Err(wrong("made bytes from a value that isn't text"));
    };
    Ok(Value::bytes(text.as_bytes().to_vec()))
}

/// `string(data)`: the bytes as text, or an `InvalidUtf8` naming the
/// first byte that isn't part of a valid sequence.
fn text_from_bytes(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Bytes(data) = vm.take_arg(args, 0) else {
        return Err(wrong("read text from a value that isn't bytes"));
    };
    match std::str::from_utf8(&data) {
        Ok(text) => Ok(Value::ok(Value::str(text))),
        Err(error) => {
            let at = i64::try_from(error.valid_up_to()).unwrap_or(i64::MAX);
            let failed = vm.std_record("InvalidUtf8", &[("byte", Value::Int(at))]);
            Ok(Value::failure(failed, Vec::new()))
        }
    }
}

/// `queries.join(separator)`: one query, with the separator (itself a
/// query, so never data) between each pair.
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

/// `templates.join(separator)`: one template, which has all of their
/// placeholders.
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

/// An iterator over an array or a set. A map goes through
/// [`map_entries`], which knows the record to build.
fn iterate(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let source = match vm.take_arg(args, 0) {
        Value::Array(items) => IterSource::Array(items),
        Value::Set(set) => IterSource::Set(set),
        Value::Iterator(iter) => return Ok(Value::Iterator(iter)),
        _ => return Err(wrong("iterated over a value that isn't a collection")),
    };
    Ok(iterator(source))
}

/// A map's entries, as `{ key, value }` records of the layout the second
/// argument names.
fn map_entries(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(entry) = vm.arg(args, 1).clone() else {
        return Err(wrong("read a map's entries without their record type"));
    };
    let TypeDesc::Record { tag, .. } = *entry else {
        return Err(wrong(
            "read a map's entries as something other than records",
        ));
    };
    let Value::Map(map) = vm.take_arg(args, 0) else {
        return Err(wrong("read the entries of a value that isn't a map"));
    };
    Ok(iterator(IterSource::Map(map, tag.0)))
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

/// `Map({ apple: 1.20 })`: field names to values. The compiler passes
/// the record's type after it, and the entries are the fields that type
/// lists, as the map's value type is worked out from them: a record
/// held as `{ name: string }` may have more fields, of any type.
fn map_from_record(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.take_arg(args, 1) else {
        return Err(wrong("made a map from a record without its type"));
    };
    let Value::Record(record) = vm.take_arg(args, 0) else {
        return Err(wrong("made a map from a value that isn't a record"));
    };
    let code = vm.code();
    let fields = written_fields(code, Some(&ty), &record, Narrowing::Every)
        .ok_or_else(|| wrong("made a map from a record without a field its type lists"))?;
    let mut map = new_map();
    for (field, _, value) in fields {
        let name = &code.fields[usize::from(field.0)];
        map.insert(Key(Value::str(name.clone())), value.clone());
    }
    Ok(Value::map(map))
}

/// `Set(items)` from any iterable, dropping repeats.
fn set_from(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let mut set = new_set();
    match vm.take_arg(args, 0) {
        Value::Array(items) => set.extend(unshare(items).into_iter().map(Key)),
        Value::Set(items) => return Ok(Value::Set(items)),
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
