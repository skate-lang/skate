//! Top-level constants after loading: a deep copy with no reference
//! counts, so one loaded program can be shared by every worker thread.
//! Each thread turns a constant back into a `Value` the first time a
//! session on it reads it, and keeps that value for every later session
//! of the program: a session shares it as it shares any value, so
//! changing it copies it, and a request never sees another's changes.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::{IndexMap, IndexSet};
use skate_bytecode::TypeDesc;

use crate::heap::{self, Counted};
use crate::trap::{Trap, TrapKind};
use crate::value::{
    Blob, Closure, Dec, Failure, Hidden, Json, Key, Piece, Query, Record, Resource, SqlPiece,
    Template, Value,
};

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

impl FrozenGlobals {
    /// What the constants take once a worker thread has thawed them all,
    /// worked out from the frozen values without thawing any.
    pub fn sizes(&self) -> SharedSizes {
        let mut seen = HashSet::new();
        let (constants, bytes) = self
            .values
            .iter()
            .map(|value| {
                let mut bytes = 0;
                let copy = value.thawed_size(&mut |data| {
                    // A buffer two constants hold is there once.
                    if seen.insert(Arc::as_ptr(data).cast::<u8>() as usize) {
                        bytes += data.len();
                    }
                });
                (copy, bytes)
            })
            .unzip();
        SharedSizes { constants, bytes }
    }
}

/// The memory a loaded program's top-level constants take, as the
/// memory limit counts it (see [`heap`]), each in the order of the
/// code's globals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedSizes {
    /// Bytes of each constant's thawed copy: what each worker thread
    /// keeps of its own.
    pub constants: Vec<usize>,
    /// Bytes of the `bytes` buffers each constant holds (an embedded
    /// file's), which every thread shares: there once whatever the
    /// number of threads, and in none of `constants`. A buffer two
    /// constants hold counts in the first.
    pub bytes: Vec<usize>,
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

    /// Bytes [`FrozenValue::thaw`]'s value counts (see [`heap`]),
    /// worked out without making it: a payload's size, its `Rc`'s counts
    /// and its buffers, each exactly as long as the frozen one, as
    /// thawing makes them. A `bytes` buffer is shared, not copied, so it
    /// counts nothing here; each one met is handed to `buffer`.
    pub fn thawed_size(&self, buffer: &mut dyn FnMut(&Arc<[u8]>)) -> usize {
        use heap::{INDEXED, payload};
        use std::mem::size_of;
        const VALUE: usize = size_of::<Value>();
        // A worklist rather than recursion, so a long list can't
        // overflow the stack.
        let mut pending = vec![self];
        let mut total = 0;
        while let Some(value) = pending.pop() {
            total += match value {
                FrozenValue::Null
                | FrozenValue::Bool(_)
                | FrozenValue::Int(_)
                | FrozenValue::Float(_)
                | FrozenValue::Decimal(_)
                // Not counted: see `Value`.
                | FrozenValue::Type(_)
                | FrozenValue::Resource(_) => 0,
                FrozenValue::Str(text) => payload::<String>(text.len()),
                FrozenValue::Bytes(data) => {
                    buffer(data);
                    payload::<Blob>(0)
                }
                FrozenValue::Array(items) => {
                    pending.extend(items);
                    payload::<Vec<Value>>(items.len() * VALUE)
                }
                FrozenValue::Record { fields, .. } => {
                    pending.extend(fields);
                    payload::<Record>(fields.len() * VALUE)
                }
                FrozenValue::Map(entries) => {
                    pending.extend(entries.iter().flat_map(|(k, v)| [k, v]));
                    payload::<IndexMap<Key, Value>>(
                        entries.len() * (size_of::<(Key, Value)>() + INDEXED),
                    )
                }
                FrozenValue::Set(items) => {
                    pending.extend(items);
                    payload::<IndexSet<Key>>(items.len() * (size_of::<Key>() + INDEXED))
                }
                FrozenValue::Closure { captures, .. } => {
                    pending.extend(captures);
                    payload::<Closure>(captures.len() * VALUE)
                }
                FrozenValue::Failure { error, trace } => {
                    pending.push(error);
                    payload::<Failure>(trace.len() * size_of::<u32>())
                }
                FrozenValue::Ok(inner) => {
                    pending.push(inner);
                    payload::<Value>(0)
                }
                FrozenValue::Secret(inner) => {
                    pending.push(inner);
                    payload::<Hidden>(0)
                }
                FrozenValue::Template(template) => payload::<Template>(
                    template.pieces.len() * size_of::<Piece>()
                        + template
                            .pieces
                            .iter()
                            .map(|piece| match piece {
                                Piece::Text(text) | Piece::Placeholder(text, _) => text.len(),
                            })
                            .sum::<usize>(),
                ),
                FrozenValue::Sql(pieces) => payload::<Query>(
                    pieces.len() * size_of::<SqlPiece>()
                        + pieces
                            .iter()
                            .map(|piece| match piece {
                                FrozenSqlPiece::Text(text)
                                | FrozenSqlPiece::Placeholder(text)
                                | FrozenSqlPiece::Invalid(text) => text.len(),
                                FrozenSqlPiece::Bind(value, _) => {
                                    pending.push(value);
                                    0
                                }
                            })
                            .sum::<usize>(),
                ),
                FrozenValue::Json(json) => payload::<Json>(match &**json {
                    Json::Null | Json::Bool(_) => 0,
                    Json::Number(text) | Json::String(text) => text.len(),
                    Json::Array(items) => {
                        pending.extend(items);
                        items.len() * VALUE
                    }
                    Json::Object(members) => {
                        pending.extend(members.values());
                        members.len() * (size_of::<(String, Value)>() + INDEXED)
                            + members.keys().map(String::len).sum::<usize>()
                    }
                }),
            };
        }
        total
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
            // Built here rather than by `Json::map`, which can't know
            // its length ahead and so over-allocates: a constant's copy
            // takes exactly what `thawed_size` says.
            FrozenValue::Json(json) => Value::json(match &**json {
                Json::Null => Json::Null,
                Json::Bool(b) => Json::Bool(*b),
                Json::Number(text) => Json::Number(text.clone()),
                Json::String(text) => Json::String(text.clone()),
                Json::Array(items) => Json::Array(all(items)),
                Json::Object(members) => Json::Object(
                    members
                        .iter()
                        .map(|(name, v)| (name.clone(), v.thaw()))
                        .collect(),
                ),
            }),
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

#[cfg(test)]
mod tests {
    use super::*;
    use skate_bytecode::SlotId;

    /// What thawing `frozen` adds to this thread's count.
    fn counted(frozen: &FrozenValue) -> usize {
        let before = heap::used();
        let value = frozen.thaw();
        let added = heap::used() - before;
        drop(value);
        added
    }

    fn text(n: usize) -> Value {
        Value::str("x".repeat(n))
    }

    /// Every kind of payload, and maps and sets of the lengths where a
    /// hash table's capacity steps (none, one, under and over eight).
    fn every_kind() -> Vec<Value> {
        let mut kinds = vec![
            text(0),
            text(37),
            Value::bytes(vec![7; 1000]),
            Value::array((0..13).map(text).collect()),
            Value::record(3, vec![Value::Int(1), text(5), Value::Null]),
            Value::closure(2, vec![text(3), Value::Float(1.5)]),
            Value::failure(text(9), vec![1, 2, 3]),
            Value::ok(Value::failure(Value::Null, Vec::new())),
            Value::secret(text(12)),
            Value::template(Template {
                pieces: vec![
                    Piece::Text("<p>".into()),
                    Piece::Placeholder("name".into(), SlotId(0)),
                ],
            }),
            Value::sql(Query {
                pieces: vec![
                    SqlPiece::Text("SELECT * FROM t WHERE id = ".into()),
                    SqlPiece::Bind(text(4), TypeDesc::String),
                    SqlPiece::Placeholder("limit".into()),
                    SqlPiece::Invalid("why".into()),
                ],
            }),
            Value::json(Json::Number("1.25".into())),
            Value::json(Json::Array(vec![
                Value::json(Json::String("a".into())),
                Value::json(Json::Null),
            ])),
            Value::json(Json::Object(
                (0..9)
                    .map(|i| (format!("key{i}"), Value::json(Json::Bool(i % 2 == 0))))
                    .collect(),
            )),
        ];
        for n in [0, 1, 3, 4, 7, 8, 9, 15, 16, 100] {
            kinds.push(Value::map(
                (0..n)
                    .map(|i| (Key(Value::Int(i as i64)), text(i)))
                    .collect(),
            ));
            kinds.push(Value::set((0..n).map(|i| Key(text(i))).collect()));
        }
        kinds
    }

    #[test]
    fn a_constant_s_size_is_what_thawing_it_counts() {
        for value in every_kind() {
            let frozen = FrozenValue::freeze(&value).unwrap();
            let size = frozen.thawed_size(&mut |_| {});
            assert_eq!(size, counted(&frozen), "{value:?}");
        }
        // And all of them nested in one.
        let all = FrozenValue::freeze(&Value::array(every_kind())).unwrap();
        assert_eq!(all.thawed_size(&mut |_| {}), counted(&all));
    }

    #[test]
    fn a_shared_buffer_is_counted_once_and_in_no_constant() {
        let frozen = FrozenValue::freeze(&Value::bytes(vec![1; 5000])).unwrap();
        // Two constants holding the same buffer, and one with its own.
        let globals = FrozenGlobals::new(vec![
            frozen.clone(),
            FrozenValue::Array(vec![frozen.clone(), frozen]),
            FrozenValue::freeze(&Value::bytes(vec![2; 300])).unwrap(),
        ]);
        let sizes = globals.sizes();
        assert_eq!(sizes.bytes, [5000, 0, 300]);
        assert!(sizes.constants.iter().all(|&size| size < 300), "{sizes:?}");
        assert_eq!(sizes.constants[1], counted(&globals[1]));
    }

    #[test]
    fn a_long_list_is_measured_without_deep_recursion() {
        let mut list = FrozenValue::Null;
        for i in 0..1_000_000 {
            list = FrozenValue::Record {
                tag: 0,
                fields: vec![FrozenValue::Int(i), list],
            };
        }
        let one = heap::payload::<Record>(2 * std::mem::size_of::<Value>());
        assert_eq!(list.thawed_size(&mut |_| {}), 1_000_000 * one);
        // Dropping a frozen list this long recurses: leak it instead.
        std::mem::forget(list);
    }
}
