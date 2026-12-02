//! Counting the memory Skate values take, for the memory limit.
//!
//! Every heap payload of a [`Value`] is a [`Counted`]: making or copying
//! one adds its size to a per-thread count, dropping it takes the size
//! off again, and changing it goes through [`Counted::edit`], which counts
//! any growth. The count is of bytes of Skate values (approximate: the
//! payloads' own sizes and their buffers' capacities, not the allocator's
//! overhead), not of the process's memory: a native's scratch space and
//! a database's own heap aren't in it.
//!
//! A worker thread runs one request at a time, so the count is per run
//! once the run's starting count is subtracted.
//!
//! The thread's own copies of a loaded program's top-level constants
//! ([`resident`]) are counted apart: they're the program's, made once
//! per thread and shared by every run on it, so no run is charged for
//! them. A copy a run makes of one, to change it, is the run's.
//!
//! Dropping is iterative: a payload hands the containers only it holds
//! to a worklist instead of dropping them inside its own `drop`, so a
//! long linked list can't overflow the Rust stack when it goes.

use std::cell::Cell;
use std::mem::size_of;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};

use crate::value::{
    Blob, Closure, Failure, Json, Key, Piece, Query, Record, SqlPiece, Template, Value,
};

thread_local! {
    static USED: Cell<usize> = const { Cell::new(0) };
    /// The part of `USED` that is the thread's resident values.
    static RESIDENT: Cell<usize> = const { Cell::new(0) };
}

/// Bytes of Skate values alive on this thread, leaving out the
/// resident ones.
pub fn used() -> usize {
    USED.with(Cell::get).wrapping_sub(RESIDENT.with(Cell::get))
}

/// Bytes of this thread's resident values.
pub fn kept() -> usize {
    RESIDENT.with(Cell::get)
}

/// Makes values the thread keeps for every run (a loaded program's
/// top-level constants): what `make` counts is resident, not used.
pub fn resident<T>(make: impl FnOnce() -> T) -> T {
    let before = USED.with(Cell::get);
    let made = make();
    let added = USED.with(Cell::get).wrapping_sub(before);
    RESIDENT.with(|resident| resident.set(resident.get().wrapping_add(added)));
    made
}

/// Drops values [`resident`] made, taking them off the resident count.
pub fn release<T>(values: T) {
    let before = USED.with(Cell::get);
    drop(values);
    let freed = before.wrapping_sub(USED.with(Cell::get));
    RESIDENT.with(|resident| resident.set(resident.get().wrapping_sub(freed)));
}

fn charge(bytes: usize) {
    USED.with(|used| used.set(used.get().wrapping_add(bytes)));
}

fn credit(bytes: usize) {
    USED.with(|used| used.set(used.get().wrapping_sub(bytes)));
}

/// What a payload takes: itself, the `Rc` counts around it, and the
/// buffers it owns directly (its elements' own payloads count
/// themselves).
pub trait Footprint {
    fn buffers(&self) -> usize;

    /// Moves out the values it holds, for dropping one at a time,
    /// without changing its buffers' capacities (so its footprint stays
    /// what was counted).
    fn take_children(&mut self, _out: &mut Vec<Value>) {}

    fn footprint(&self) -> usize
    where
        Self: Sized,
    {
        payload::<Self>(self.buffers())
    }
}

/// What a `T` payload counts with `buffers` bytes of buffers: itself,
/// the strong and weak counts of the `Rc` around it, and the buffers.
pub(crate) fn payload<T>(buffers: usize) -> usize {
    (size_of::<T>() + 2 * size_of::<usize>()).saturating_add(buffers)
}

/// What a text value of `bytes` bytes takes in the count: for a native
/// to ask for room ([`crate::Vm::room_for`]) before it makes one.
pub fn estimate_text(bytes: usize) -> usize {
    payload::<String>(bytes)
}

/// What a `Json` node holding `bytes` bytes of text takes in the count.
pub fn estimate_json(bytes: usize) -> usize {
    payload::<Json>(bytes)
}

/// What an array of `items` values takes in the count, leaving out the
/// items' own payloads (a text item's is [`estimate_text`]).
pub fn estimate_array(items: usize) -> usize {
    payload::<Vec<Value>>(items.saturating_mul(size_of::<Value>()))
}

impl Footprint for String {
    fn buffers(&self) -> usize {
        self.capacity()
    }
}

impl Footprint for Blob {
    fn buffers(&self) -> usize {
        match self {
            Blob::Own(data) => data.capacity(),
            // The loaded program's, not the run's: see `Blob`.
            Blob::Frozen(_) => 0,
        }
    }
}

impl Footprint for Vec<Value> {
    fn buffers(&self) -> usize {
        self.capacity() * size_of::<Value>()
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        for value in self.drain(..) {
            defer(value, out);
        }
    }
}

impl Footprint for Record {
    fn buffers(&self) -> usize {
        self.fields.capacity() * size_of::<Value>()
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        self.fields.take_children(out);
    }
}

impl Footprint for Closure {
    fn buffers(&self) -> usize {
        self.captures.capacity() * size_of::<Value>()
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        self.captures.take_children(out);
    }
}

impl Footprint for Failure {
    fn buffers(&self) -> usize {
        self.trace.capacity() * size_of::<u32>()
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        defer(std::mem::take(&mut self.error), out);
    }
}

/// An entry and its slot in the hash index.
pub(crate) const INDEXED: usize = 2 * size_of::<usize>();

impl Footprint for IndexMap<Key, Value> {
    fn buffers(&self) -> usize {
        self.capacity() * (size_of::<(Key, Value)>() + INDEXED)
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        for (key, value) in self.drain(..) {
            defer(key.0, out);
            defer(value, out);
        }
    }
}

impl Footprint for Json {
    fn buffers(&self) -> usize {
        match self {
            Json::Null | Json::Bool(_) => 0,
            Json::Number(text) | Json::String(text) => text.capacity(),
            Json::Array(items) => items.capacity() * size_of::<Value>(),
            Json::Object(members) => {
                members.capacity() * (size_of::<(String, Value)>() + INDEXED)
                    + members.keys().map(String::capacity).sum::<usize>()
            }
        }
    }

    // Names stay, so the footprint stays what was counted.
    fn take_children(&mut self, out: &mut Vec<Value>) {
        match self {
            Json::Array(items) => items.iter_mut().for_each(|v| defer(std::mem::take(v), out)),
            Json::Object(members) => members
                .values_mut()
                .for_each(|v| defer(std::mem::take(v), out)),
            _ => {}
        }
    }
}

impl Footprint for IndexSet<Key> {
    fn buffers(&self) -> usize {
        self.capacity() * (size_of::<Key>() + INDEXED)
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        for key in self.drain(..) {
            defer(key.0, out);
        }
    }
}

impl Footprint for Template {
    fn buffers(&self) -> usize {
        self.pieces.capacity() * size_of::<Piece>() + self.measure_text()
    }
}

impl Footprint for Query {
    fn buffers(&self) -> usize {
        self.pieces.capacity() * size_of::<SqlPiece>()
            + self
                .pieces
                .iter()
                .map(|piece| match piece {
                    SqlPiece::Text(text)
                    | SqlPiece::Placeholder(text)
                    | SqlPiece::Invalid(text) => text.capacity(),
                    // The type a bound value carries is the compiler's
                    // own data, not the request's: bounded by the
                    // program, so it isn't counted against the run.
                    SqlPiece::Bind(..) => 0,
                })
                .sum::<usize>()
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        for piece in &mut self.pieces {
            if let SqlPiece::Bind(value, _) = piece {
                defer(std::mem::take(value), out);
            }
        }
    }
}

impl Footprint for crate::value::Hidden {
    fn buffers(&self) -> usize {
        0
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        defer(std::mem::take(&mut self.0), out);
    }
}

impl Footprint for Value {
    fn buffers(&self) -> usize {
        0
    }

    fn take_children(&mut self, out: &mut Vec<Value>) {
        defer(std::mem::take(self), out);
    }
}

/// Drops a value now unless it's a container only this one holds: that
/// goes on the worklist, so its own children don't drop inside this
/// drop.
fn defer(value: Value, out: &mut Vec<Value>) {
    let unique_container = match &value {
        Value::Array(rc) => Rc::strong_count(rc) == 1,
        Value::Record(rc) => Rc::strong_count(rc) == 1,
        Value::Map(rc) => Rc::strong_count(rc) == 1,
        Value::Set(rc) => Rc::strong_count(rc) == 1,
        Value::Closure(rc) => Rc::strong_count(rc) == 1,
        Value::Failure(rc) => Rc::strong_count(rc) == 1,
        Value::Ok(rc) => Rc::strong_count(rc) == 1,
        Value::Secret(rc) => Rc::strong_count(rc) == 1,
        Value::Json(rc) => Rc::strong_count(rc) == 1,
        _ => false,
    };
    if unique_container {
        out.push(value);
    }
}

/// Moves a unique container's children onto the worklist.
fn take_children(value: &mut Value, out: &mut Vec<Value>) {
    fn from<T: Footprint>(rc: &mut Rc<Counted<T>>, out: &mut Vec<Value>) {
        if let Some(counted) = Rc::get_mut(rc) {
            counted.0.take_children(out);
        }
    }
    match value {
        Value::Array(rc) => from(rc, out),
        Value::Record(rc) => from(rc, out),
        Value::Map(rc) => from(rc, out),
        Value::Set(rc) => from(rc, out),
        Value::Closure(rc) => from(rc, out),
        Value::Failure(rc) => from(rc, out),
        Value::Ok(rc) => from(rc, out),
        Value::Secret(rc) => from(rc, out),
        Value::Json(rc) => from(rc, out),
        _ => {}
    }
}

/// A payload whose size is in the count while it exists.
#[derive(Debug)]
pub struct Counted<T: Footprint>(T);

impl<T: Footprint> Counted<T> {
    pub fn new(value: T) -> Counted<T> {
        charge(value.footprint());
        Counted(value)
    }

    /// Changes the payload; the count follows if it grows or shrinks.
    pub fn edit(&mut self) -> Edit<'_, T> {
        let before = self.0.footprint();
        Edit {
            counted: self,
            before,
        }
    }
}

impl<T: Footprint + Default> Counted<T> {
    /// The payload, no longer counted.
    pub fn into_inner(mut self) -> T {
        let before = self.0.footprint();
        let value = std::mem::take(&mut self.0);
        // `self` credits what's left (the empty value) when dropped.
        credit(before - self.0.footprint());
        value
    }
}

impl<T: Footprint + Clone> Clone for Counted<T> {
    fn clone(&self) -> Self {
        Counted::new(self.0.clone())
    }
}

impl<T: Footprint> Drop for Counted<T> {
    fn drop(&mut self) {
        credit(self.0.footprint());
        let mut pending = Vec::new();
        self.0.take_children(&mut pending);
        while let Some(mut value) = pending.pop() {
            take_children(&mut value, &mut pending);
            // Holds no containers of its own now: dropping it goes one
            // level deep.
            drop(value);
        }
    }
}

impl<T: Footprint> Deref for Counted<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// A payload being changed; counted again when the change is done.
pub struct Edit<'a, T: Footprint> {
    counted: &'a mut Counted<T>,
    before: usize,
}

impl<T: Footprint> Deref for Edit<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.counted.0
    }
}

impl<T: Footprint> DerefMut for Edit<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.counted.0
    }
}

impl<T: Footprint> Drop for Edit<'_, T> {
    fn drop(&mut self) {
        let after = self.counted.0.footprint();
        if after > self.before {
            charge(after - self.before);
        } else {
            credit(self.before - after);
        }
    }
}

/// A shared payload made unique (copied if it's shared), to change.
pub fn edit<T: Footprint + Clone>(shared: &mut Rc<Counted<T>>) -> Edit<'_, T> {
    Rc::make_mut(shared).edit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_counted_while_they_live() {
        let start = used();
        let text = Value::str("hello");
        assert!(used() > start);
        drop(text);
        assert_eq!(used(), start);
    }

    #[test]
    fn copies_and_growth_are_counted() {
        let start = used();
        let mut items = Rc::new(Counted::new(vec![Value::Int(1)]));
        let shared = items.clone();
        let one = used() - start;
        // Changing a shared array copies it.
        edit(&mut items).push(Value::Int(2));
        assert!(used() - start > 2 * one - 1);
        for i in 0..1000 {
            edit(&mut items).push(Value::Int(i));
        }
        assert!(used() - start >= 1000 * size_of::<Value>());
        drop(items);
        drop(shared);
        assert_eq!(used(), start);
    }

    #[test]
    fn taking_the_payload_out_stops_counting_it() {
        let start = used();
        let items = Counted::new(vec![Value::Int(1); 100]);
        let inner = items.into_inner();
        assert_eq!(used(), start);
        assert_eq!(inner.len(), 100);
    }

    #[test]
    fn a_long_list_drops_without_deep_recursion() {
        let start = used();
        let mut list = Value::Null;
        for i in 0..1_000_000 {
            list = Value::record(0, vec![Value::Int(i), list]);
        }
        drop(list);
        assert_eq!(used(), start);
    }
}
