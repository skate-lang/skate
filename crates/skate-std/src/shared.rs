//! `@skate.process`'s `Shared`: one value the process keeps between
//! runs, which any run can replace (decisions: *WebSockets and pub/sub*,
//! 28). The first mutable state runs share, and the smallest: one `Data`
//! value, replaced whole, with no keys and no locks of its own.
//!
//! It reuses what top-level constants have (`skate_vm::frozen`): `set`
//! freezes the value and counts a change; each worker thread thaws it
//! again the first time a run there reads it after that, and keeps that
//! copy for every later read. So `get` costs nothing until the value
//! changes, a change costs one thaw per worker, and a run that changes
//! the copy it got changes its own (values are copied when changed while
//! shared), never another's.
//!
//! Its frozen size is counted under `[limits] shared` with the
//! constants, as each worker's copy: a `set` that would pass the limit
//! panics, naming the setting ([`set_budget`] says what the limit leaves).
//! A `Shared` belongs to the version that made it: a reload's new version
//! makes its own from `initial`, and the old one's go when it's released
//! ([`drop_version`], [`retire`]). One a request makes goes when the
//! request ends.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use skate_vm::{Args, FrozenValue, Resource, Trap, Value, Vm, heap};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.process.Shared.create", create),
    ("@skate.process.Shared.get", get),
    ("@skate.process.Shared.set", set),
];

/// What a frozen value's copy takes, as the memory limit counts it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Size {
    /// Bytes of each worker's copy.
    pub copy: u64,
    /// Bytes of the `bytes` buffers it holds, which every worker shares.
    pub bytes: u64,
}

impl Size {
    fn of(frozen: &FrozenValue) -> Size {
        let mut bytes = 0;
        let copy = frozen.thawed_size(&mut |data| bytes += data.len() as u64);
        Size {
            copy: copy as u64,
            bytes,
        }
    }

    /// What it takes across `workers`.
    fn takes(self, workers: usize) -> u64 {
        self.copy.saturating_mul(workers as u64) + self.bytes
    }
}

/// One `Shared` value.
struct Slot {
    /// The version of the program that made it.
    version: u64,
    stored: Mutex<Stored>,
}

struct Stored {
    /// How many times it has been set: a worker's copy made before the
    /// last change is made again.
    changes: u64,
    frozen: Arc<FrozenValue>,
    size: Size,
}

impl Slot {
    fn stored(&self) -> MutexGuard<'_, Stored> {
        self.stored.lock().unwrap_or_else(|e| e.into_inner())
    }
}

static SLOTS: LazyLock<Mutex<HashMap<u64, Arc<Slot>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// Counts the times values were let go of, so a worker looks for copies
/// of them only when there may be some.
static FORGOTTEN: AtomicU64 = AtomicU64::new(0);

fn slots() -> MutexGuard<'static, HashMap<u64, Arc<Slot>>> {
    SLOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What `[limits] shared` leaves the `Shared` values of a version, once
/// its constants are counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    /// `[limits] shared`, in bytes.
    pub limit: u64,
    /// How many workers keep a copy of each.
    pub workers: usize,
    /// What the version's constants take across them.
    pub constants: u64,
    /// The profile whose limit it is, for the message.
    pub profile: String,
}

static BUDGETS: LazyLock<Mutex<HashMap<u64, Budget>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    /// This worker's copies, by id, each with the change it was made at.
    static COPIES: RefCell<HashMap<u64, (u64, Value)>> = RefCell::new(HashMap::new());
    /// Copies a change replaced, which a run on this thread may still
    /// hold: let go of between runs ([`between_runs`]), when none can.
    static REPLACED: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    /// [`FORGOTTEN`] when this thread last looked.
    static LOOKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Sets what `[limits] shared` leaves version `version`'s `Shared`
/// values (see [`crate::timers::set_version`]).
pub fn set_budget(version: u64, budget: Budget) {
    BUDGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(version, budget);
}

fn budget(version: u64) -> Option<Budget> {
    BUDGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&version)
        .cloned()
}

/// What the `Shared` value `id` holds now takes, if it's still kept: a
/// loaded program's check of `[limits] shared` counts its initial values
/// with the constants.
pub fn size(id: u64) -> Option<Size> {
    let slot = slots().get(&id).cloned()?;
    Some(slot.stored().size)
}

/// Lets go of the copies this thread kept of values set since: called
/// between runs, when no run on the thread can still hold one.
pub fn between_runs() {
    let replaced = REPLACED.with(|r| std::mem::take(&mut *r.borrow_mut()));
    if !replaced.is_empty() {
        heap::release(replaced);
    }
    // A worker's copy of a value nobody keeps any more: gone with it.
    let forgotten = FORGOTTEN.load(Ordering::Relaxed);
    if LOOKED.with(|looked| looked.replace(forgotten)) == forgotten {
        return;
    }
    let live: Vec<u64> = COPIES.with(|c| c.borrow().keys().copied().collect());
    if live.is_empty() {
        return;
    }
    let slots = slots();
    let gone: Vec<u64> = live
        .into_iter()
        .filter(|id| !slots.contains_key(id))
        .collect();
    drop(slots);
    if !gone.is_empty() {
        let copies: Vec<(u64, Value)> = COPIES.with(|c| {
            let mut c = c.borrow_mut();
            gone.iter().filter_map(|id| c.remove(id)).collect()
        });
        heap::release(copies);
    }
}

/// Lets go of the `Shared` values version `version` made: it was
/// released after a reload, or failed to load.
pub fn drop_version(version: u64) {
    slots().retain(|_, slot| slot.version != version);
    FORGOTTEN.fetch_add(1, Ordering::Relaxed);
    BUDGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&version);
}

/// Forgets these `Shared` values (see [`crate::retire`], and a run's end
/// for one a request made).
pub(crate) fn forget(ids: &[u64]) {
    if ids.is_empty() {
        return;
    }
    slots().retain(|id, _| !ids.contains(id));
    FORGOTTEN.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn retire(resources: &[Resource]) {
    let ids: Vec<u64> = resources
        .iter()
        .filter(|r| r.kind == "Shared")
        .map(|r| r.id)
        .collect();
    forget(&ids);
}

/// The id of the `Shared` value at `i`.
fn id(vm: &Vm<'_>, args: Args) -> Result<u64, Trap> {
    match vm.arg(args, 0) {
        Value::Resource(resource) if resource.kind == "Shared" => Ok(resource.id),
        _ => Err(wrong("a `Shared` function given something else")),
    }
}

/// The `Shared` value `id`, or a panic for one whose run has ended.
fn slot(id: u64) -> Result<Arc<Slot>, Trap> {
    slots().get(&id).cloned().ok_or_else(|| {
        panic(
            "this `Shared` was made by a run that has ended, or by a version of the program that a reload replaced: make it at the top level, where every run reaches the same one",
        )
    })
}

/// `Shared.create(initial)`.
fn create(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let frozen = FrozenValue::freeze(vm.arg(args, 0))?;
    let size = Size::of(&frozen);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let version = crate::timers::version();
    slots().insert(
        id,
        Arc::new(Slot {
            version,
            stored: Mutex::new(Stored {
                changes: 0,
                frozen: Arc::new(frozen),
                size,
            }),
        }),
    );
    // Forgotten when this run ends, unless the program keeps it as a
    // top-level constant.
    crate::configured("Shared", id);
    Ok(Value::Resource(Rc::new(Resource {
        id,
        kind: "Shared".to_string(),
        settings: String::new(),
        ty: None,
    })))
}

/// `shared.get()`: this worker's copy, made again if it has been set
/// since.
fn get(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let id = id(vm, args)?;
    let slot = slot(id)?;
    let (changes, frozen) = {
        let stored = slot.stored();
        (stored.changes, Arc::clone(&stored.frozen))
    };
    if let Some(value) = COPIES.with(|c| {
        c.borrow()
            .get(&id)
            .filter(|(made, _)| *made == changes)
            .map(|(_, value)| value.clone())
    }) {
        return Ok(value);
    }
    // The worker's copy, as a constant's is: no run is charged for it.
    let value = heap::resident(|| frozen.thaw());
    let old = COPIES.with(|c| c.borrow_mut().insert(id, (changes, value.clone())));
    if let Some((_, old)) = old {
        REPLACED.with(|r| r.borrow_mut().push(old));
    }
    Ok(value)
}

/// `shared.set(value)`: replaces it for every run that reads it next.
fn set(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let id = id(vm, args)?;
    let slot = slot(id)?;
    let frozen = FrozenValue::freeze(vm.arg(args, 1))?;
    let size = Size::of(&frozen);
    if let Some(budget) = budget(slot.version) {
        let others: u64 = slots()
            .iter()
            .filter(|(other, s)| **other != id && s.version == slot.version)
            .map(|(_, s)| s.stored().size.takes(budget.workers))
            .sum();
        let total = budget
            .constants
            .saturating_add(others)
            .saturating_add(size.takes(budget.workers));
        if total > budget.limit {
            return Err(over_limit(&budget, total, size));
        }
    }
    let mut stored = slot.stored();
    stored.changes += 1;
    stored.frozen = Arc::new(frozen);
    stored.size = size;
    Ok(Value::Null)
}

/// A `set` that would take more than `[limits] shared` allows.
fn over_limit(budget: &Budget, total: u64, size: Size) -> Trap {
    use skate_config::{show_bytes, show_bytes_up, show_size};
    let workers = match budget.workers {
        1 => "1 worker".to_string(),
        n => format!("{n} workers"),
    };
    panic(format!(
        "this `set` would make what the program keeps between runs take {} across {workers}, more than `[limits] shared` allows ({}): the new value takes {} in each worker's copy. Keep less in it, or raise `shared` under `[profiles.{}.limits]` in `skate.toml`",
        show_bytes_up(total),
        show_size(budget.limit),
        show_bytes(size.copy + size.bytes),
        budget.profile,
    ))
}
