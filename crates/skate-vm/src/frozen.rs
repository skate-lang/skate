//! Top-level constants after loading: a deep copy with no reference
//! counts, so one loaded program can be shared by every worker thread.
//! A part the value holds more than once is copied once and shared
//! across threads ([`FrozenValue::Shared`]), as the value shared it.
//! Each thread turns a constant back into a `Value` the first time a
//! session on it reads it, and keeps that value for every later session
//! of the program: a session shares it as it shares any value, so
//! changing it copies it, and a request never sees another's changes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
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
    /// its run counts memory, and by a server's idle worker once a
    /// reload has replaced the program, so the old one's copies don't
    /// wait for the thread's next request to go.
    pub fn enter(&self) {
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
    /// Every resource handle the constants hold, at any depth (a
    /// `Database` in a record in a closure's captures), each once: what
    /// a server lets go of when a reload has replaced the program and
    /// its last request has ended.
    pub fn resources(&self) -> Vec<Resource> {
        resources(self.values.iter())
    }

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

impl FrozenValue {
    /// Every resource handle this value holds, at any depth, each once:
    /// the `Shared` values a top-level constant holds, say.
    pub fn resources(&self) -> Vec<Resource> {
        resources(std::iter::once(self))
    }
}

/// Every resource handle in `values`, at any depth, each once.
fn resources<'a>(values: impl Iterator<Item = &'a FrozenValue>) -> Vec<Resource> {
    let mut found: Vec<Resource> = Vec::new();
    let mut pending: Vec<&FrozenValue> = values.collect();
    let mut seen = HashSet::new();
    while let Some(value) = pending.pop() {
        match value {
            FrozenValue::Shared(shared) => {
                if seen.insert(Arc::as_ptr(shared)) {
                    pending.push(shared);
                }
            }
            FrozenValue::Resource(resource) => {
                if !found
                    .iter()
                    .any(|seen| seen.id == resource.id && seen.kind == resource.kind)
                {
                    found.push(resource.clone());
                }
            }
            FrozenValue::Array(items)
            | FrozenValue::Record { fields: items, .. }
            | FrozenValue::Set(items)
            | FrozenValue::Closure {
                captures: items, ..
            } => pending.extend(items),
            FrozenValue::Map(entries) => {
                pending.extend(entries.iter().flat_map(|(k, v)| [k, v]));
            }
            FrozenValue::Failure { error: inner, .. }
            | FrozenValue::Ok(inner)
            | FrozenValue::Secret(inner) => pending.push(inner),
            FrozenValue::Sql(pieces) => pending.extend(pieces.iter().filter_map(|p| match p {
                FrozenSqlPiece::Bind(value, _) => Some(value),
                _ => None,
            })),
            FrozenValue::Json(json) => match &**json {
                Json::Array(items) => pending.extend(items),
                Json::Object(members) => pending.extend(members.values()),
                _ => {}
            },
            _ => {}
        }
    }
    found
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
    /// A part the value held more than once, frozen once and thawed
    /// once, so the copy shares it as the value did. Copying it once per
    /// path to it took as long, and as much memory, as those paths: `a
    /// = [a, a]` forty times is 41 arrays with 2^40 paths through them.
    Shared(Arc<FrozenValue>),
}

#[derive(Debug, Clone)]
pub enum FrozenSqlPiece {
    Text(String),
    Bind(FrozenValue, TypeDesc),
    Placeholder(String),
    Invalid(String),
}

/// One step of a walk over a value with an explicit stack, rather than
/// recursion, so a long list (each record holding the rest) can't
/// overflow the stack: a value's parts are each made first, in order,
/// and then the value from the last `parts` of them.
enum Step<'a, V> {
    Visit(&'a V),
    Build { value: &'a V, parts: usize },
}

/// Walks `value` with [`Step`]s: `known` gives what a part already
/// made makes again (a shared part, met before), `parts` pushes a
/// value's parts, in order, and `build` makes a value from what its
/// parts made.
fn walk<'a, V, Out, E>(
    value: &'a V,
    known: impl Fn(&'a V) -> Option<Out>,
    parts: impl Fn(&'a V, &mut Vec<&'a V>),
    mut build: impl FnMut(&'a V, Vec<Out>) -> Result<Out, E>,
) -> Result<Out, E> {
    let mut steps = vec![Step::Visit(value)];
    let mut found = Vec::new();
    let mut made: Vec<Out> = Vec::new();
    while let Some(step) = steps.pop() {
        match step {
            Step::Visit(value) => {
                if let Some(again) = known(value) {
                    made.push(again);
                    continue;
                }
                parts(value, &mut found);
                steps.push(Step::Build {
                    value,
                    parts: found.len(),
                });
                // Last first, so the first part is made first.
                steps.extend(found.drain(..).rev().map(Step::Visit));
            }
            Step::Build { value, parts } => {
                let of = made.split_off(made.len() - parts);
                made.push(build(value, of)?);
            }
        }
    }
    Ok(made
        .pop()
        .expect("the walk makes the value it started from"))
}

/// The one part a value with one part made.
fn only<T>(parts: Vec<T>) -> T {
    parts.into_iter().next().expect("one part")
}

impl FrozenValue {
    pub fn freeze(value: &Value) -> Result<FrozenValue, Trap> {
        let root = value;
        // Each shared part frozen so far, by its payload's address. The
        // value itself is frozen once whoever else holds it.
        let frozen: RefCell<HashMap<usize, Arc<FrozenValue>>> = RefCell::default();
        let shared = |value: &Value| value.find_shared().filter(|_| !std::ptr::eq(value, root));
        walk(
            value,
            |value| {
                let at = shared(value)?;
                let again = frozen.borrow().get(&at).cloned()?;
                Some(FrozenValue::Shared(again))
            },
            |value, parts| match value {
                Value::Array(items) => parts.extend(items.iter()),
                Value::Record(record) => parts.extend(record.fields.iter()),
                Value::Map(map) => parts.extend(map.iter().flat_map(|(k, v)| [&k.0, v])),
                Value::Set(set) => parts.extend(set.iter().map(|k| &k.0)),
                Value::Closure(closure) => parts.extend(closure.captures.iter()),
                Value::Failure(failure) => parts.push(&failure.error),
                Value::Ok(inner) => parts.push(inner),
                Value::Secret(inner) => parts.push(&inner.0),
                Value::Sql(query) => parts.extend(query.pieces.iter().filter_map(|p| match p {
                    SqlPiece::Bind(value, _) => Some(value),
                    _ => None,
                })),
                Value::Json(json) => match &***json {
                    Json::Array(items) => parts.extend(items.iter()),
                    Json::Object(members) => parts.extend(members.values()),
                    _ => {}
                },
                _ => {}
            },
            |value, parts| {
                let made = FrozenValue::freeze_one(value, parts)?;
                Ok(match shared(value) {
                    Some(at) => {
                        let made = Arc::new(made);
                        frozen.borrow_mut().insert(at, Arc::clone(&made));
                        FrozenValue::Shared(made)
                    }
                    None => made,
                })
            },
        )
    }

    /// `value` frozen, from its parts frozen.
    fn freeze_one(value: &Value, parts: Vec<FrozenValue>) -> Result<FrozenValue, Trap> {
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
            Value::Array(_) => FrozenValue::Array(parts),
            Value::Record(record) => FrozenValue::Record {
                tag: record.tag,
                fields: parts,
            },
            Value::Map(map) => {
                let mut entries = Vec::with_capacity(map.len());
                let mut parts = parts.into_iter();
                while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
                    entries.push((k, v));
                }
                FrozenValue::Map(entries)
            }
            Value::Set(_) => FrozenValue::Set(parts),
            Value::Closure(closure) => FrozenValue::Closure {
                function: closure.function,
                captures: parts,
            },
            Value::Failure(failure) => FrozenValue::Failure {
                error: Box::new(only(parts)),
                trace: failure.trace.clone(),
            },
            Value::Ok(_) => FrozenValue::Ok(Box::new(only(parts))),
            Value::Secret(_) => FrozenValue::Secret(Box::new(only(parts))),
            Value::Type(ty) => FrozenValue::Type((**ty).clone()),
            Value::Template(template) => FrozenValue::Template((***template).clone()),
            Value::Sql(query) => {
                let mut binds = parts.into_iter();
                FrozenValue::Sql(
                    query
                        .pieces
                        .iter()
                        .map(|piece| match piece {
                            SqlPiece::Text(text) => FrozenSqlPiece::Text(text.clone()),
                            SqlPiece::Bind(_, ty) => FrozenSqlPiece::Bind(
                                binds.next().expect("a bound value"),
                                ty.clone(),
                            ),
                            SqlPiece::Placeholder(name) => {
                                FrozenSqlPiece::Placeholder(name.clone())
                            }
                            SqlPiece::Invalid(message) => FrozenSqlPiece::Invalid(message.clone()),
                        })
                        .collect(),
                )
            }
            Value::Iterator(_) => {
                return Err(Trap::new(
                    TrapKind::CantFreeze,
                    "a top-level constant can't hold an iterator: it would be used up by the first request that read it",
                ));
            }
            Value::Resource(resource) => FrozenValue::Resource((**resource).clone()),
            Value::Json(json) => FrozenValue::Json(Box::new(match &***json {
                Json::Null => Json::Null,
                Json::Bool(b) => Json::Bool(*b),
                Json::Number(text) => Json::Number(text.clone()),
                Json::String(text) => Json::String(text.clone()),
                Json::Array(_) => Json::Array(parts),
                Json::Object(members) => Json::Object(members.keys().cloned().zip(parts).collect()),
            })),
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
        // A shared part is thawed once, so it counts once.
        let mut seen = HashSet::new();
        while let Some(value) = pending.pop() {
            total += match value {
                FrozenValue::Shared(shared) => {
                    if seen.insert(Arc::as_ptr(shared)) {
                        pending.push(shared);
                    }
                    0
                }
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
                    template.pieces.len() * size_of::<Piece>() + template.measure_text(),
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
        // Each shared part thawed so far, by its address: thawed once,
        // so the copy shares it as the frozen value does.
        let thawed: RefCell<HashMap<usize, Value>> = RefCell::default();
        let address = |shared: &Arc<FrozenValue>| Arc::as_ptr(shared) as usize;
        let made: Result<Value, std::convert::Infallible> = walk(
            self,
            |frozen| match frozen {
                FrozenValue::Shared(shared) => thawed.borrow().get(&address(shared)).cloned(),
                _ => None,
            },
            |frozen, parts| match frozen {
                FrozenValue::Shared(shared) => parts.push(shared),
                FrozenValue::Array(items)
                | FrozenValue::Record { fields: items, .. }
                | FrozenValue::Set(items)
                | FrozenValue::Closure {
                    captures: items, ..
                } => parts.extend(items.iter()),
                FrozenValue::Map(entries) => parts.extend(entries.iter().flat_map(|(k, v)| [k, v])),
                FrozenValue::Failure { error: inner, .. }
                | FrozenValue::Ok(inner)
                | FrozenValue::Secret(inner) => parts.push(inner),
                FrozenValue::Sql(pieces) => parts.extend(pieces.iter().filter_map(|p| match p {
                    FrozenSqlPiece::Bind(value, _) => Some(value),
                    _ => None,
                })),
                FrozenValue::Json(json) => match &**json {
                    Json::Array(items) => parts.extend(items.iter()),
                    Json::Object(members) => parts.extend(members.values()),
                    _ => {}
                },
                _ => {}
            },
            |frozen, parts| {
                Ok(match frozen {
                    FrozenValue::Shared(shared) => {
                        let value = only(parts);
                        thawed.borrow_mut().insert(address(shared), value.clone());
                        value
                    }
                    FrozenValue::Null => Value::Null,
                    FrozenValue::Bool(b) => Value::Bool(*b),
                    FrozenValue::Int(i) => Value::Int(*i),
                    FrozenValue::Float(f) => Value::Float(*f),
                    FrozenValue::Decimal(d) => Value::Decimal(*d),
                    FrozenValue::Str(s) => Value::str(s.clone()),
                    FrozenValue::Bytes(data) => {
                        Value::Bytes(Rc::new(Counted::new(Blob::Frozen(data.clone()))))
                    }
                    FrozenValue::Array(_) => Value::array(parts),
                    FrozenValue::Record { tag, .. } => Value::record(*tag, parts),
                    FrozenValue::Map(entries) => {
                        let mut map = IndexMap::with_capacity(entries.len());
                        let mut parts = parts.into_iter();
                        while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
                            map.insert(Key(k), v);
                        }
                        Value::map(map)
                    }
                    FrozenValue::Set(items) => {
                        let mut set = IndexSet::with_capacity(items.len());
                        set.extend(parts.into_iter().map(Key));
                        Value::set(set)
                    }
                    FrozenValue::Closure { function, .. } => Value::closure(*function, parts),
                    FrozenValue::Failure { trace, .. } => {
                        Value::failure(only(parts), trace.clone())
                    }
                    FrozenValue::Ok(_) => Value::ok(only(parts)),
                    FrozenValue::Secret(_) => Value::secret(only(parts)),
                    FrozenValue::Type(ty) => Value::Type(Rc::new(ty.clone())),
                    FrozenValue::Template(template) => Value::template(template.clone()),
                    FrozenValue::Resource(resource) => Value::Resource(Rc::new(resource.clone())),
                    // Built here rather than by `Json::map`, which can't
                    // know its length ahead and so over-allocates: a
                    // constant's copy takes exactly what `thawed_size`
                    // says.
                    FrozenValue::Json(json) => Value::json(match &**json {
                        Json::Null => Json::Null,
                        Json::Bool(b) => Json::Bool(*b),
                        Json::Number(text) => Json::Number(text.clone()),
                        Json::String(text) => Json::String(text.clone()),
                        Json::Array(_) => Json::Array(parts),
                        Json::Object(members) => {
                            Json::Object(members.keys().cloned().zip(parts).collect())
                        }
                    }),
                    FrozenValue::Sql(pieces) => {
                        let mut binds = parts.into_iter();
                        Value::sql(Query {
                            pieces: pieces
                                .iter()
                                .map(|piece| match piece {
                                    FrozenSqlPiece::Text(text) => SqlPiece::Text(text.clone()),
                                    FrozenSqlPiece::Bind(_, ty) => SqlPiece::Bind(
                                        binds.next().expect("a bound value"),
                                        ty.clone(),
                                    ),
                                    FrozenSqlPiece::Placeholder(name) => {
                                        SqlPiece::Placeholder(name.clone())
                                    }
                                    FrozenSqlPiece::Invalid(message) => {
                                        SqlPiece::Invalid(message.clone())
                                    }
                                })
                                .collect(),
                        })
                    }
                })
            },
        );
        match made {
            Ok(value) => value,
            Err(never) => match never {},
        }
    }
}

/// Dropped without recursing, so a long list can't overflow the stack:
/// a value's parts that hold parts of their own are moved out onto a
/// list first, and dropped from there, one level deep each.
impl Drop for FrozenValue {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        self.take_parts(&mut pending);
        while let Some(mut value) = pending.pop() {
            value.take_parts(&mut pending);
        }
    }
}

impl FrozenValue {
    /// Whether this holds other values.
    fn has_parts(&self) -> bool {
        match self {
            FrozenValue::Array(items)
            | FrozenValue::Record { fields: items, .. }
            | FrozenValue::Set(items)
            | FrozenValue::Closure {
                captures: items, ..
            } => !items.is_empty(),
            FrozenValue::Map(entries) => !entries.is_empty(),
            FrozenValue::Failure { .. }
            | FrozenValue::Ok(_)
            | FrozenValue::Secret(_)
            | FrozenValue::Shared(_) => true,
            FrozenValue::Sql(pieces) => {
                pieces.iter().any(|p| matches!(p, FrozenSqlPiece::Bind(..)))
            }
            FrozenValue::Json(json) => match &**json {
                Json::Array(items) => !items.is_empty(),
                Json::Object(members) => !members.is_empty(),
                _ => false,
            },
            _ => false,
        }
    }

    /// Moves the parts that hold parts of their own onto `into`, leaving
    /// `Null` in their place; a part holding none drops with this value.
    fn take_parts(&mut self, into: &mut Vec<FrozenValue>) {
        let mut take = |part: &mut FrozenValue| {
            if part.has_parts() {
                into.push(std::mem::replace(part, FrozenValue::Null));
            }
        };
        match self {
            FrozenValue::Array(items)
            | FrozenValue::Record { fields: items, .. }
            | FrozenValue::Set(items)
            | FrozenValue::Closure {
                captures: items, ..
            } => items.iter_mut().for_each(take),
            FrozenValue::Map(entries) => entries.iter_mut().for_each(|(k, v)| {
                take(k);
                take(v);
            }),
            FrozenValue::Failure { error: inner, .. }
            | FrozenValue::Ok(inner)
            | FrozenValue::Secret(inner) => take(inner),
            // Only by the last to hold it: another's drop leaves it be.
            FrozenValue::Shared(shared) => {
                if let Some(inner) = Arc::get_mut(shared) {
                    take(inner);
                }
            }
            FrozenValue::Sql(pieces) => pieces.iter_mut().for_each(|p| {
                if let FrozenSqlPiece::Bind(value, _) = p {
                    take(value);
                }
            }),
            FrozenValue::Json(json) => match &mut **json {
                Json::Array(items) => items.iter_mut().for_each(take),
                Json::Object(members) => members.values_mut().for_each(take),
                _ => {}
            },
            _ => {}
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

    fn resource(id: u64) -> FrozenValue {
        FrozenValue::Resource(Resource {
            id,
            kind: "Database".to_string(),
            settings: format!("sqlite:{id}.db"),
            ty: None,
        })
    }

    /// A reload lets go of the handles the old program's constants hold,
    /// wherever they are in them, and of each once; a constant with none
    /// adds nothing.
    #[test]
    fn the_resources_the_constants_hold_are_found_at_any_depth() {
        let globals = FrozenGlobals::new(vec![
            resource(1),
            FrozenValue::Int(7),
            FrozenValue::Record {
                tag: 0,
                fields: vec![FrozenValue::Closure {
                    function: 0,
                    captures: vec![resource(2)],
                }],
            },
            FrozenValue::Map(vec![(FrozenValue::Str("db".into()), resource(1))]),
            FrozenValue::Ok(Box::new(FrozenValue::Secret(Box::new(resource(3))))),
            FrozenValue::Json(Box::new(Json::Array(vec![resource(4)]))),
        ]);
        let mut ids: Vec<u64> = globals.resources().iter().map(|r| r.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3, 4]);
        assert!(
            FrozenGlobals::new(vec![FrozenValue::Int(1)])
                .resources()
                .is_empty()
        );
    }

    /// Each kind of handle numbers its own (a `Regex`'s is its pattern's
    /// hash), so a `Database` and a `Redis` can share an id: both are
    /// found, each once.
    #[test]
    fn handles_of_two_kinds_with_one_id_are_both_found() {
        let redis = FrozenValue::Resource(Resource {
            id: 1,
            kind: "Redis".to_string(),
            settings: "redis://cache.internal".to_string(),
            ty: None,
        });
        let globals = FrozenGlobals::new(vec![resource(1), redis.clone(), redis, resource(1)]);
        let mut found: Vec<(String, u64)> = globals
            .resources()
            .into_iter()
            .map(|r| (r.kind, r.id))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [("Database".to_string(), 1), ("Redis".to_string(), 1)]
        );
    }

    /// A constant's set of a `Database` and a `Redis` that share an id
    /// thaws holding both, each still its own kind: thawing adds each
    /// item to the set again, which tells them apart as `==` does.
    #[test]
    fn a_set_of_handles_of_two_kinds_with_one_id_thaws_whole() {
        let redis = FrozenValue::Resource(Resource {
            id: 1,
            kind: "Redis".to_string(),
            settings: "redis://cache.internal".to_string(),
            ty: None,
        });
        let frozen = FrozenValue::Set(vec![resource(1), redis]);
        let Value::Set(set) = frozen.thaw() else {
            panic!("a set");
        };
        let kinds: Vec<(&str, u64)> = set
            .iter()
            .map(|key| match &key.0 {
                Value::Resource(resource) => (resource.kind.as_str(), resource.id),
                other => panic!("a handle: {other:?}"),
            })
            .collect();
        assert_eq!(kinds, [("Database", 1), ("Redis", 1)]);
        let again = FrozenValue::freeze(&Value::Set(set.clone())).expect("frozen again");
        assert!(matches!(&again, FrozenValue::Set(items) if items.len() == 2));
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
    }

    /// A top-level list a million long (each record holding the rest) is
    /// frozen, dropped and thawed without recursing: each one overflowed
    /// the stack. The thawed list holds every number in order, ending in
    /// `null`, so a walk that dropped or reordered a part shows.
    #[test]
    fn a_long_list_freezes_thaws_and_drops_without_deep_recursion() {
        const LONG: i64 = 1_000_000;
        let mut list = Value::Null;
        for i in 0..LONG {
            list = Value::record(0, vec![Value::Int(i), list]);
        }
        let frozen = FrozenValue::freeze(&list).expect("frozen");
        drop(list);
        let mut at = &frozen;
        let mut expected = LONG;
        while let FrozenValue::Record { fields, .. } = at {
            expected -= 1;
            assert!(
                matches!(fields[0], FrozenValue::Int(i) if i == expected),
                "{:?} frozen where {expected} was expected",
                fields[0]
            );
            at = &fields[1];
        }
        assert_eq!(expected, 0, "{} entries missing when frozen", expected);
        let thawed = frozen.thaw();
        drop(frozen);
        let mut at = &thawed;
        let mut expected = LONG;
        while let Value::Record(record) = at {
            expected -= 1;
            assert!(
                matches!(record.fields[0], Value::Int(i) if i == expected),
                "{:?} where {expected} was expected",
                record.fields[0]
            );
            at = &record.fields[1];
        }
        assert_eq!(expected, 0, "{} entries missing", expected);
        assert!(matches!(at, Value::Null), "{at:?}");
    }

    /// `depth` records, each holding the next in both its fields, the
    /// innermost holding `last`: 2^`depth` paths through them.
    fn double(depth: usize, last: Value) -> Value {
        let mut value = last;
        for _ in 0..depth {
            value = Value::record(0, vec![value.clone(), value]);
        }
        value
    }

    /// A part a value holds many times over is frozen once and thawed
    /// once: 40 records, each holding the next twice, have 2^40 paths
    /// through them, and copying once per path took hours and more
    /// memory than the machine has. The copy is the value, and shares
    /// as it did, so it counts 40 records, as its size says.
    #[test]
    fn a_shared_part_is_frozen_and_thawed_once() {
        let started = std::time::Instant::now();
        let frozen = FrozenValue::freeze(&double(40, Value::Int(0))).expect("frozen");
        let thawed = frozen.thaw();
        assert!(crate::value::equal(&thawed, &double(40, Value::Int(0))));
        assert!(!crate::value::equal(&thawed, &double(40, Value::Int(1))));
        let one = heap::payload::<Record>(2 * std::mem::size_of::<Value>());
        assert_eq!(frozen.thawed_size(&mut |_| {}), 40 * one);
        assert_eq!(counted(&frozen), 40 * one);
        let handle = FrozenValue::freeze(&double(40, resource(1).thaw())).expect("frozen");
        assert_eq!(handle.resources().len(), 1);
        drop((frozen, thawed, handle));
        let took = started.elapsed();
        // Milliseconds; once per path took hours.
        assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
    }

    /// Text a value holds many times over is copied once, and counted
    /// once: a thousand items of one 1,000-byte text take one text's
    /// bytes, not a thousand.
    #[test]
    fn shared_text_is_copied_once() {
        let line = text(1000);
        let value = Value::array(vec![line; 1000]);
        let frozen = FrozenValue::freeze(&value).expect("frozen");
        let size = frozen.thawed_size(&mut |_| {});
        assert_eq!(size, counted(&frozen));
        assert!(size < 1000 * 1000, "{size}");
        assert!(size > 1000 * std::mem::size_of::<Value>() + 1000, "{size}");
    }

    /// Every kind thaws to what was frozen, nested and alone: freezing
    /// and thawing visit each part, in order. (Compared frozen, since a
    /// thawed `bytes` shares its buffer where the original owned it.)
    #[test]
    fn every_kind_thaws_to_what_was_frozen() {
        let mut kinds = every_kind();
        kinds.push(Value::array(every_kind()));
        kinds.push(Value::map(
            [
                (Key(text(1)), Value::array(vec![text(2), Value::Int(3)])),
                (Key(Value::Int(4)), Value::ok(text(5))),
            ]
            .into_iter()
            .collect(),
        ));
        for value in kinds {
            let frozen = FrozenValue::freeze(&value).expect("frozen");
            let again = FrozenValue::freeze(&frozen.thaw()).expect("frozen again");
            assert_eq!(format!("{again:?}"), format!("{frozen:?}"));
            assert_eq!(format!("{frozen:?}"), format!("{:?}", frozen.clone()));
        }
        // A witness that the comparison can fail: another order.
        let one = FrozenValue::freeze(&Value::array(vec![text(1), text(2)])).expect("frozen");
        let other = FrozenValue::freeze(&Value::array(vec![text(2), text(1)])).expect("frozen");
        assert_ne!(format!("{one:?}"), format!("{other:?}"));
    }
}
