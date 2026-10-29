//! The standard library's natives: the Rust bodies of the `=> native`
//! declarations in `std/*.sk8`, by symbol (`@skate.text.string.trim`).
//!
//! Natives receive their arguments already checked: a `string`
//! parameter holds a string. They read them with `Value::as_…`, and
//! return a value or a trap.

mod array;
mod collections;
mod errors;
pub mod http;
mod number;
pub mod sql;
pub mod testing;
mod text;

use skate_vm::{NativeFn, NativeTable, Trap, TrapKind};

/// The language's own natives and the standard library's.
pub fn natives() -> NativeTable {
    let mut table = NativeTable::new();
    for (name, native) in array::NATIVES
        .iter()
        .chain(collections::NATIVES)
        .chain(errors::NATIVES)
        .chain(http::NATIVES)
        .chain(number::NATIVES)
        .chain(sql::NATIVES)
        .chain(testing::NATIVES)
        .chain(text::NATIVES)
    {
        table.register(name, *native);
    }
    table
}

type Natives = &'static [(&'static str, NativeFn)];

/// A panic from a native: misuse the types can't rule out.
fn panic(message: impl Into<String>) -> Trap {
    Trap::new(TrapKind::Panic, message)
}

/// A value the checker should have ruled out.
fn wrong(what: &str) -> Trap {
    Trap::new(TrapKind::Unreachable, format!("{what} (a compiler bug)"))
}
