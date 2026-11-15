//! Bytecode interpreter: values, execution and per-request limits.
//!
//! [`Vm`] runs the functions of a compiled [`skate_bytecode::Code`].
//! Values are reference-counted trees with copy-on-write; top-level
//! constants are computed once when a program loads ([`Vm::loading`]),
//! frozen into [`FrozenValue`]s that every worker shares, and made into
//! values again by each session that reads them ([`Vm::session`]).

mod builtins;
mod frozen;
pub mod heap;
mod render;
mod trap;
mod value;
mod vm;

pub use frozen::FrozenValue;
pub use render::{redact_url, render, text};
pub use trap::{FailureReport, Location, Trap, TrapKind};
pub use value::{
    Blob, Closure, Dec, Failure, Handle, Iter, IterSource, Json, Key, Piece, Query, Record,
    Resource, Shared, SqlPiece, Value, equal, unshare,
};
pub use vm::{Args, BlockedUrl, Limits, Logged, Logging, NativeFn, NativeTable, RefusedBody, Vm};
