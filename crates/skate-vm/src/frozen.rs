//! Top-level constants after loading: a deep copy with no reference
//! counts, so one loaded program can be shared by every worker thread.
//! A session turns a constant back into a `Value` the first time it reads
//! it.

use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};
use skate_bytecode::TypeDesc;

use crate::trap::{Trap, TrapKind};
use crate::value::{Closure, Dec, Failure, Key, Record, Value};

#[derive(Debug, Clone)]
pub enum FrozenValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Decimal(Dec),
    Wide(i128),
    Str(String),
    Array(Vec<FrozenValue>),
    Record {
        tag: u16,
        fields: Vec<FrozenValue>,
    },
    Map(Vec<(FrozenValue, FrozenValue)>),
    Set(Vec<FrozenValue>),
    Closure {
        function: u32,
        captures: Vec<FrozenValue>,
    },
    Failure {
        error: Box<FrozenValue>,
        trace: Vec<u32>,
    },
    Ok(Box<FrozenValue>),
    Type(TypeDesc),
}

impl FrozenValue {
    pub fn freeze(value: &Value) -> Result<FrozenValue, Trap> {
        let all = |items: &mut dyn Iterator<Item = &Value>| -> Result<Vec<FrozenValue>, Trap> {
            items.map(FrozenValue::freeze).collect()
        };
        Ok(match value {
            Value::Null => FrozenValue::Null,
            Value::Bool(b) => FrozenValue::Bool(*b),
            Value::Int(i) => FrozenValue::Int(*i),
            Value::Float(f) => FrozenValue::Float(*f),
            Value::Decimal(d) => FrozenValue::Decimal(*d),
            Value::Wide(w) => FrozenValue::Wide(**w),
            Value::Str(s) => FrozenValue::Str(s.to_string()),
            Value::Array(items) => FrozenValue::Array(all(&mut items.iter())?),
            Value::Record(record) => FrozenValue::Record {
                tag: record.tag,
                fields: all(&mut record.fields.iter())?,
            },
            Value::Map(map) => FrozenValue::Map(
                map.iter()
                    .map(|(k, v)| Ok((FrozenValue::freeze(&k.0)?, FrozenValue::freeze(v)?)))
                    .collect::<Result<_, Trap>>()?,
            ),
            Value::Set(set) => FrozenValue::Set(all(&mut set.iter().map(|k| &k.0))?),
            Value::Closure(closure) => FrozenValue::Closure {
                function: closure.function,
                captures: all(&mut closure.captures.iter())?,
            },
            Value::Failure(failure) => FrozenValue::Failure {
                error: Box::new(FrozenValue::freeze(&failure.error)?),
                trace: failure.trace.clone(),
            },
            Value::Ok(inner) => FrozenValue::Ok(Box::new(FrozenValue::freeze(inner)?)),
            Value::Type(ty) => FrozenValue::Type((**ty).clone()),
            Value::Iterator(_) => {
                return Err(Trap::new(
                    TrapKind::CantFreeze,
                    "a top-level constant can't hold an iterator: it would be used up by the first request that read it",
                ));
            }
        })
    }

    pub fn thaw(&self) -> Value {
        let all = |items: &[FrozenValue]| items.iter().map(FrozenValue::thaw).collect::<Vec<_>>();
        match self {
            FrozenValue::Null => Value::Null,
            FrozenValue::Bool(b) => Value::Bool(*b),
            FrozenValue::Int(i) => Value::Int(*i),
            FrozenValue::Float(f) => Value::Float(*f),
            FrozenValue::Decimal(d) => Value::Decimal(*d),
            FrozenValue::Wide(w) => Value::Wide(Rc::new(*w)),
            FrozenValue::Str(s) => Value::str(s.clone()),
            FrozenValue::Array(items) => Value::Array(Rc::new(all(items))),
            FrozenValue::Record { tag, fields } => Value::Record(Rc::new(Record {
                tag: *tag,
                fields: all(fields),
            })),
            FrozenValue::Map(entries) => Value::Map(Rc::new(
                entries
                    .iter()
                    .map(|(k, v)| (Key(k.thaw()), v.thaw()))
                    .collect::<IndexMap<_, _>>(),
            )),
            FrozenValue::Set(items) => Value::Set(Rc::new(
                items.iter().map(|k| Key(k.thaw())).collect::<IndexSet<_>>(),
            )),
            FrozenValue::Closure { function, captures } => Value::Closure(Rc::new(Closure {
                function: *function,
                captures: all(captures),
            })),
            FrozenValue::Failure { error, trace } => Value::Failure(Rc::new(Failure {
                error: error.thaw(),
                trace: trace.clone(),
            })),
            FrozenValue::Ok(inner) => Value::Ok(Rc::new(inner.thaw())),
            FrozenValue::Type(ty) => Value::Type(Rc::new(ty.clone())),
        }
    }
}
