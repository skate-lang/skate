//! Bytecode interpreter: values, execution and per-request limits.
//!
//! [`Vm`] runs the functions of a compiled [`skate_bytecode::Code`].
//! Values are reference-counted trees with copy-on-write; top-level
//! constants are computed once when a program loads ([`Vm::loading`]),
//! frozen into [`FrozenValue`]s that every worker shares, and made into
//! values again by each thread the first time a session on it reads
//! them ([`Vm::session`]), for every later session there to share.

mod builtins;
mod conform;
pub mod depth;
mod fields;
mod frozen;
pub mod heap;
mod render;
mod trap;
mod value;
mod vm;

pub use conform::holds;
pub use fields::{Narrowing, substitute, written_as, written_fields};
pub use frozen::{FrozenGlobals, FrozenValue, SharedSizes};
pub use render::{redact_url, render, text};
pub use trap::{FailureReport, Location, Trap, TrapDiagnostic, TrapKind, TrapLabel};
pub use value::{
    Blob, Closure, Dec, Failure, Format, Handle, Iter, IterSource, Json, Key, Piece, Query, Record,
    Resource, Selection, Selector, Shared, SqlPiece, Template, Value, Variant, Wrap, equal,
    unshare,
};
pub use vm::{
    Args, BlockedUrl, Limits, Logged, Logging, NativeFn, NativeTable, RefusedBody, Vm, interrupt,
};
