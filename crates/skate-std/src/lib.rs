//! The standard library's natives: the Rust bodies of the `=> native`
//! declarations in `packages/skate/*.sk8`, by symbol (`@skate.string.string.trim`).
//!
//! Natives receive their arguments already checked: a `string`
//! parameter holds a string. They read them with `Value::as_…`, and
//! return a value or a trap.

mod array;
mod bytes;
pub mod channel;
mod collections;
mod compression;
mod crypto;
mod diagnostics;
mod embed;
pub mod event_stream;
pub use crypto::{new_encryption_key, new_signing_key};
mod client;
pub use client::set_destinations;
pub mod command;
pub use command::{Commands, set_commands};
mod errors;
pub mod files;
pub use files::{Files, Unclaimed, set_files};
pub mod groups;
mod html;
pub mod http;
pub use html::set_resource_origins;
mod i18n;
pub mod image;
pub mod io;
mod io_files;
pub mod json;
pub mod lock;
mod log;
mod markdown;
pub mod multipart;
pub mod network;
mod number;
mod postgres;
mod process;
pub use process::{AllowedLimits, allow_limits, set_profile};
mod qr;
mod ratelimit;
mod recent;
mod redis;
mod regex;
mod route;
#[doc(hidden)]
pub use route::read_both_ways;
pub use route::set_trusted_origins;
mod secret;
mod shapes;
pub mod shared;
pub mod sql;
mod string;
pub mod testing;
pub mod timers;
mod timestamp;
mod tls;
pub mod toml;
pub mod websocket;
mod xml;

/// Whether `text` is an instant as a decoder reads one into a `Timestamp`
/// (RFC 3339, or a database's own form): for checking a value before it
/// runs.
pub fn is_wire_timestamp(text: &str) -> bool {
    timestamp::from_wire(text).is_some()
}

use std::cell::RefCell;

use skate_vm::{Args, NativeFn, NativeTable, Trap, TrapKind, Value, Vm};

/// The language's own natives and the standard library's.
pub fn natives() -> NativeTable {
    let mut table = NativeTable::new();
    for (name, native) in array::NATIVES
        .iter()
        .chain(bytes::NATIVES)
        .chain(channel::NATIVES)
        .chain(client::NATIVES)
        .chain(command::NATIVES)
        .chain(collections::NATIVES)
        .chain(compression::NATIVES)
        .chain(crypto::NATIVES)
        .chain(diagnostics::NATIVES)
        .chain(embed::NATIVES)
        .chain(errors::NATIVES)
        .chain(groups::NATIVES)
        .chain(http::NATIVES)
        .chain(html::NATIVES)
        .chain(i18n::NATIVES)
        .chain(image::NATIVES)
        .chain(io::NATIVES)
        .chain(io_files::NATIVES)
        .chain(json::NATIVES)
        .chain(lock::NATIVES)
        .chain(log::NATIVES)
        .chain(markdown::NATIVES)
        .chain(network::NATIVES)
        .chain(number::NATIVES)
        .chain(process::NATIVES)
        .chain(qr::NATIVES)
        .chain(ratelimit::NATIVES)
        .chain(redis::NATIVES)
        .chain(regex::NATIVES)
        .chain(route::NATIVES)
        .chain(sql::NATIVES)
        .chain(testing::NATIVES)
        .chain(string::NATIVES)
        .chain(timestamp::NATIVES)
        .chain(toml::NATIVES)
        .chain(secret::NATIVES)
        .chain(shapes::NATIVES)
        .chain(shared::NATIVES)
        .chain(timers::NATIVES)
        .chain(websocket::NATIVES)
        .chain(xml::NATIVES)
        .chain(event_stream::NATIVES)
    {
        table.register(name, *native);
    }
    table
}

type Natives = &'static [(&'static str, NativeFn)];

thread_local! {
    /// The handles the thread's current run has configured that the
    /// process keeps settings for by id (a SQLite file's path, a
    /// `Redis`'s or an `HttpClient`'s settings), by kind and id. A run's
    /// values end with it, so the settings go when it ends, unless
    /// [`keep`] says the program holds the handle.
    static CONFIGURED: RefCell<Vec<(&'static str, u64)>> = const { RefCell::new(Vec::new()) };
}

/// Records that the thread's current run configured the handle `id` of
/// `kind`, whose settings the process now keeps.
fn configured(kind: &'static str, id: u64) {
    CONFIGURED.with(|configured| configured.borrow_mut().push((kind, id)));
}

/// Calls `f`, a part of a run that a panic would stop. If it stops with
/// a trap, the files it opened for writing and left open are ended as a
/// panic ends them: a `FileWriter` opened with `'replace'` is thrown
/// away, leaving the old file and no temporary one. What it closed, and
/// what it leaves open when it returns, the run's end deals with.
pub fn stopping_writers<T>(f: impl FnOnce() -> Result<T, Trap>) -> Result<T, Trap> {
    let mark = io_files::mark();
    let result = f();
    if result.is_err() {
        io_files::abandon_since(mark);
    }
    result
}

/// Removes the temporary folders the thread's current run made
/// (`File.createTemporaryFolder`), now rather than when the run ends: a
/// server calls it once `onRequest` has answered, so they're gone by the
/// time the response is sent. What couldn't be removed is logged on `vm`.
pub fn remove_temporary_folders(vm: &mut Vm<'_>) {
    files::remove_temporary_folders(&mut |message| vm.log(skate_log::Level::Warning, message));
}

/// Ends the thread's current run (a request, a test file, a program's
/// load): the files it left open are closed, the temporary folders it
/// made removed, its locks given back,
/// then its connections, and then the settings kept for the handles it
/// configured are forgotten. A lock on
/// a `Redis` is given back on the run's connection to it, so the locks
/// go first; what couldn't be given back is logged on `vm`. Pooled
/// connections are kept by the settings they were opened with, not by
/// handle, so the next run's handle with the same settings reuses them.
pub fn end_run(vm: &mut Vm<'_>) {
    io_files::close_all(&mut |message| vm.log(skate_log::Level::Warning, message));
    remove_temporary_folders(vm);
    lock::release_all(&mut |message| vm.log(skate_log::Level::Warning, message));
    sql::release();
    let configured = CONFIGURED.with(|configured| configured.take());
    let of = |kind: &str| -> Vec<u64> {
        configured
            .iter()
            .filter(|(of, _)| *of == kind)
            .map(|(_, id)| *id)
            .collect()
    };
    sql::forget(&of("Database"));
    redis::forget(&of("Redis"));
    client::forget(&of("HttpClient"));
    command::forget(&of("Command"));
    shared::forget(&of("Shared"));
    groups::forget(&of("ConnectionGroups"));
    websocket::forget_upgrades();
    event_stream::forget_streams();
    channel::forget(&of("Channel"));
}

/// Keeps what the process holds for these handles past the end of the
/// run that configured them: a program's top-level handles, which every
/// request uses, made by the run that loads it. They're the program's
/// until [`retire`] lets them go.
pub fn keep(resources: &[skate_vm::Resource]) {
    CONFIGURED.with(|configured| {
        configured.borrow_mut().retain(|(kind, id)| {
            !resources
                .iter()
                .any(|resource| resource.kind == *kind && resource.id == *id)
        });
    });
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
    command::retire(resources);
    shared::retire(resources);
    channel::retire(resources);
    groups::retire(resources);
}

/// What the process keeps for the handles configured with one set of
/// settings (see [`kept`]).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    /// Handles whose settings it remembers by their ids.
    pub handles: usize,
    /// Idle connections waiting in its pools for them.
    pub idle: usize,
}

/// What the process keeps for the handles configured with `settings`,
/// the text a handle holds (`sqlite:/srv/app/data.db`,
/// `postgres://db.internal/app`, `redis://cache.internal/2`,
/// `https://api.example.com`). For tests, which show that configuring a
/// handle in every request doesn't make it grow.
#[doc(hidden)]
pub fn kept(settings: &str) -> Kept {
    [
        sql::kept_for(settings),
        postgres::kept_for(settings),
        redis::kept_for(settings),
        client::kept_for(settings),
    ]
    .into_iter()
    .fold(Kept::default(), |all, one| Kept {
        handles: all.handles + one.handles,
        idle: all.idle + one.idle,
    })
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
