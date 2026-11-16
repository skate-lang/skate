//! The standard library's natives: the Rust bodies of the `=> native`
//! declarations in `packages/skate/*.sk8`, by symbol (`@skate.string.string.trim`).
//!
//! Natives receive their arguments already checked: a `string`
//! parameter holds a string. They read them with `Value::as_…`, and
//! return a value or a trap.

mod array;
mod bytes;
mod collections;
mod compression;
mod crypto;
mod embed;
pub use crypto::{new_encryption_key, new_signing_key};
mod client;
pub use client::set_destinations;
mod errors;
pub mod files;
pub use files::{Files, set_files};
pub mod http;
pub mod image;
pub mod json;
pub mod lock;
mod log;
mod number;
mod postgres;
mod process;
pub use process::set_profile;
mod redis;
mod regex;
mod route;
pub use route::set_trusted_origins;
mod secret;
pub mod sql;
mod string;
pub mod testing;
mod timestamp;
mod tls;

/// Whether `text` is an instant as a decoder reads one into a `Timestamp`
/// (RFC 3339, or a database's own form): for checking a value before it
/// runs.
pub fn is_wire_timestamp(text: &str) -> bool {
    timestamp::from_wire(text).is_some()
}

use skate_vm::{Args, NativeFn, NativeTable, Trap, TrapKind, Value, Vm};

/// The language's own natives and the standard library's.
pub fn natives() -> NativeTable {
    let mut table = NativeTable::new();
    for (name, native) in array::NATIVES
        .iter()
        .chain(bytes::NATIVES)
        .chain(client::NATIVES)
        .chain(collections::NATIVES)
        .chain(compression::NATIVES)
        .chain(crypto::NATIVES)
        .chain(embed::NATIVES)
        .chain(errors::NATIVES)
        .chain(http::NATIVES)
        .chain(image::NATIVES)
        .chain(json::NATIVES)
        .chain(lock::NATIVES)
        .chain(log::NATIVES)
        .chain(number::NATIVES)
        .chain(process::NATIVES)
        .chain(redis::NATIVES)
        .chain(regex::NATIVES)
        .chain(route::NATIVES)
        .chain(sql::NATIVES)
        .chain(testing::NATIVES)
        .chain(string::NATIVES)
        .chain(timestamp::NATIVES)
        .chain(secret::NATIVES)
    {
        table.register(name, *native);
    }
    table
}

type Natives = &'static [(&'static str, NativeFn)];

/// Ends the thread's current run (a request, a test file, a program's
/// load): its locks are given back, then its connections. A lock on a
/// `Redis` is given back on the run's connection to it, so the locks go
/// first; what couldn't be given back is logged on `vm`.
pub fn end_run(vm: &mut Vm<'_>) {
    lock::release_all(&mut |message| vm.log(skate_log::Level::Warning, message));
    sql::release();
}

/// Lets go of what the process keeps for these resource handles, which
/// no run will use again: the top-level handles of a server's version a
/// reload replaced, once its last request has ended. The idle pooled
/// connections to their databases and Redis servers are closed (the new
/// version opens its own as it needs them), and the settings kept by
/// their ids are forgotten. Connections a run has out are its own until
/// it ends, and go back to the pool as usual.
pub fn retire(resources: &[skate_vm::Resource]) {
    if resources.is_empty() {
        return;
    }
    sql::retire(resources);
    postgres::retire(resources);
    redis::retire(resources);
    client::retire(resources);
}

/// A panic from a native: misuse the types can't rule out.
fn panic(message: impl Into<String>) -> Trap {
    Trap::new(TrapKind::Panic, message)
}

/// A value the checker should have ruled out.
fn wrong(what: &str) -> Trap {
    Trap::new(TrapKind::Unreachable, format!("{what} (a compiler bug)"))
}

/// How two numbers, or two strings, compare; `None` for other values.
/// Strings compare by code point.
fn compare(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    let whole = |v: &Value| match v {
        Value::Int(i) => Some(i128::from(*i)),
        _ => None,
    };
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => Some(x.total_cmp(y)),
        (Value::Decimal(x), Value::Decimal(y)) => Some(x.decimal().cmp(&y.decimal())),
        (Value::Str(x), Value::Str(y)) => Some(x.as_str().cmp(y.as_str())),
        _ => Some(whole(a)?.cmp(&whole(b)?)),
    }
}

/// An `Ordering` value: `'less'`, `'equal'` or `'greater'`.
fn ordering(order: std::cmp::Ordering) -> Value {
    Value::str(match order {
        std::cmp::Ordering::Less => "less",
        std::cmp::Ordering::Equal => "equal",
        std::cmp::Ordering::Greater => "greater",
    })
}

/// `a.compare(b)` for numbers and strings.
fn compare_values(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    compare(vm.arg(args, 0), vm.arg(args, 1))
        .map(ordering)
        .ok_or_else(|| wrong("compared values with no built-in order"))
}
