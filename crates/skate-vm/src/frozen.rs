//! Top-level constants after loading: a deep copy with no reference
//! counts, so one loaded program can be shared by every worker thread.
//! Each thread turns a constant back into a `Value` the first time a
//! session on it reads it, and keeps that value for every later session
//! of the program: a session shares it as it shares any value, so
//! changing it copies it, and a request never sees another's changes.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::{IndexMap, IndexSet};
use skate_bytecode::TypeDesc;

use crate::heap::{self, Counted};
use crate::trap::{Trap, TrapKind};
use crate::value::{Blob, Dec, Json, Key, Query, Resource, SqlPiece, Template, Value};

/// A loaded program's top-level constants, frozen, in the order of the
/// code's globals.
#[derive(Debug)]
pub struct FrozenGlobals {
    /// Tells this program's constants from another's in a thread's
    /// [`THAWED`] (a later program may be loaded at the same address).
    program: u64,
    values: Vec<FrozenValue>,
}

impl FrozenGlobals {
    pub fn new(values: Vec<FrozenValue>) -> FrozenGlobals {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        FrozenGlobals {
            program: NEXT.fetch_add(1, Ordering::Relaxed),
            values,
        }
    }

    pub(crate) fn program(&self) -> u64 {
        self.program
    }

    /// Makes this program's constants the ones this thread keeps,
    /// dropping another program's: called as a session starts, before
    /// its run counts memory.
    pub(crate) fn enter(&self) {
        let old = THAWED.with(|thawed| {
            let mut thawed = thawed.borrow_mut();
            if thawed.program == self.program {
                return None;
            }
            let fresh = Thawed {
                program: self.program,
                values: vec![None; self.values.len()],
            };
            Some(std::mem::replace(&mut *thawed, fresh))
        });
        if let Some(old) = old {
            heap::release(old);
        }
    }
}

impl std::ops::Deref for FrozenGlobals {
    type Target = [FrozenValue];

    fn deref(&self) -> &[FrozenValue] {
        &self.values
    }
}

/// One program's top-level constants as values, each made the first
/// time a session on this thread reads it.
struct Thawed {
    program: u64,
    values: Vec<Option<Value>>,
}

thread_local! {
    static THAWED: RefCell<Thawed> = const {
        RefCell::new(Thawed { program: 0, values: Vec::new() })
    };
}

/// Top-level constant `g` of `program`, frozen as `frozen`, as this
/// thread's value, made on the first read. It's resident (see
/// [`heap::resident`]), so no run is charged for it. A session whose
/// program isn't the one the thread keeps (another's session started
/// since) gets a copy of its own, charged to it.
pub(crate) fn thawed(program: u64, g: u32, frozen: &FrozenValue) -> Value {
    THAWED.with(|thawed| {
        let mut thawed = thawed.borrow_mut();
        if thawed.program != program {
            return frozen.thaw();
        }
        thawed.values[g as usize]
            .get_or_insert_with(|| heap::resident(|| frozen.thaw()))
            .clone()
    })
}

#[derive(Debug, Clone)]
pub enum FrozenValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Decimal(Dec),
    Str(String),
    /// Shared by every session that thaws it, not copied: see `Blob`.
    Bytes(Arc<[u8]>),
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
    Template(Template),
    Sql(Vec<FrozenSqlPiece>),
    Resource(Resource),
    Json(Box<Json<FrozenValue>>),
    Secret(Box<FrozenValue>),
}

#[derive(Debug, Clone)]
pub enum FrozenSqlPiece {
    Text(String),
    Bind(FrozenValue, TypeDesc),
    Placeholder(String),
    Invalid(String),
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
            Value::Str(s) => FrozenValue::Str(s.to_string()),
            Value::Bytes(data) => FrozenValue::Bytes(match &***data {
                Blob::Frozen(shared) => shared.clone(),
                Blob::Own(own) => Arc::from(own.as_slice()),
            }),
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
            Value::Secret(inner) => FrozenValue::Secret(Box::new(FrozenValue::freeze(&inner.0)?)),
            Value::Type(ty) => FrozenValue::Type((**ty).clone()),
            Value::Template(template) => FrozenValue::Template((***template).clone()),
            Value::Sql(query) => FrozenValue::Sql(
                query
                    .pieces
                    .iter()
                    .map(|piece| {
                        Ok(match piece {
                            SqlPiece::Text(text) => FrozenSqlPiece::Text(text.clone()),
                            SqlPiece::Bind(value, ty) => {
                                FrozenSqlPiece::Bind(FrozenValue::freeze(value)?, ty.clone())
                            }
                            SqlPiece::Placeholder(name) => {
                                FrozenSqlPiece::Placeholder(name.clone())
                            }
                            SqlPiece::Invalid(message) => FrozenSqlPiece::Invalid(message.clone()),
                        })
                    })
                    .collect::<Result<_, Trap>>()?,
            ),
            Value::Iterator(_) => {
                return Err(Trap::new(
                    TrapKind::CantFreeze,
                    "a top-level constant can't hold an iterator: it would be used up by the first request that read it",
                ));
            }
            Value::Resource(resource) => FrozenValue::Resource((**resource).clone()),
            Value::Json(json) => FrozenValue::Json(Box::new(json.map(FrozenValue::freeze)?)),
            Value::Handle(_) => {
                return Err(Trap::new(
                    TrapKind::CantFreeze,
                    "a top-level constant can't hold a request's handle, such as an `Output`",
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
            FrozenValue::Str(s) => Value::str(s.clone()),
            FrozenValue::Bytes(data) => {
                Value::Bytes(Rc::new(Counted::new(Blob::Frozen(data.clone()))))
            }
            FrozenValue::Array(items) => Value::array(all(items)),
            FrozenValue::Record { tag, fields } => Value::record(*tag, all(fields)),
            FrozenValue::Map(entries) => Value::map(
                entries
                    .iter()
                    .map(|(k, v)| (Key(k.thaw()), v.thaw()))
                    .collect::<IndexMap<_, _>>(),
            ),
            FrozenValue::Set(items) => {
                Value::set(items.iter().map(|k| Key(k.thaw())).collect::<IndexSet<_>>())
            }
            FrozenValue::Closure { function, captures } => Value::closure(*function, all(captures)),
            FrozenValue::Failure { error, trace } => Value::failure(error.thaw(), trace.clone()),
            FrozenValue::Ok(inner) => Value::ok(inner.thaw()),
            FrozenValue::Secret(inner) => Value::secret(inner.thaw()),
            FrozenValue::Type(ty) => Value::Type(Rc::new(ty.clone())),
            FrozenValue::Template(template) => Value::template(template.clone()),
            FrozenValue::Resource(resource) => Value::Resource(Rc::new(resource.clone())),
            FrozenValue::Json(json) => Value::json(
                json.map(|v| Ok::<_, std::convert::Infallible>(v.thaw()))
                    .unwrap_or_else(|never| match never {}),
            ),
            FrozenValue::Sql(pieces) => Value::sql(Query {
                pieces: pieces
                    .iter()
                    .map(|piece| match piece {
                        FrozenSqlPiece::Text(text) => SqlPiece::Text(text.clone()),
                        FrozenSqlPiece::Bind(value, ty) => SqlPiece::Bind(value.thaw(), ty.clone()),
                        FrozenSqlPiece::Placeholder(name) => SqlPiece::Placeholder(name.clone()),
                        FrozenSqlPiece::Invalid(message) => SqlPiece::Invalid(message.clone()),
                    })
                    .collect(),
            }),
        }
    }
}
