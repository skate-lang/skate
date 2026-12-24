//! How deep a walk over a value goes. A value can nest as deep as a
//! loop makes it (`node = { value: i, next: node }`), and a walk that
//! recursed once per level overflowed the worker's stack, which aborts
//! the whole server rather than one request. So every walk is one of:
//!
//! - **without recursion**, over a worklist: dropping, freezing and
//!   thawing a value, and `==`;
//! - **cut off** at [`MAX_DEPTH`], where the answer stays right: a
//!   hash, which may then tell fewer values apart, and a value shown in
//!   a message, which shows `…` past it;
//! - **stopped** at [`MAX_DEPTH`] with a trap, where neither can be:
//!   writing a value as JSON, which no reader would take back, and a
//!   comparison through keys that hold maps or sets, which can't be
//!   made without recursing.
//!
//! A value that can't be made deeper than [`MAX_DEPTH`] is walked by
//! recursion: a `Json` tree (reading one and `Json.fromData` both stop
//! there), a TOML document (its parser stops at 80), and a template
//! (filling one that would nest past it is a trap).

use std::cell::Cell;

use crate::trap::{Trap, TrapKind};

/// How many levels a walk that recurses goes into a value. Each array,
/// record, map, set, `Json` array or object, success, failure, or secret
/// is one level. `Json.decode` reads JSON text nested this deep and no
/// deeper, so what `Json.encode` writes can be read back. The walk with
/// the largest frame, writing JSON, takes about 7.5KB of stack a level in
/// a debug build (measured; a comparison through keys about 1.7KB), so
/// 128 levels take about 1MB of a worker's 16MB, and none of these walks
/// calls back into Skate to start another on top of it.
pub const MAX_DEPTH: usize = 128;

thread_local! {
    /// How many comparisons are running on this thread, one inside
    /// another: comparing two maps or sets looks keys up, which
    /// compares keys, which can hold maps and sets of their own.
    static COMPARING: Cell<usize> = const { Cell::new(0) };
    /// A comparison stopped at [`MAX_DEPTH`] and answered `false`, which
    /// isn't known to be right: the run must stop before it uses that.
    static STOPPED: Cell<bool> = const { Cell::new(false) };
}

/// Runs a comparison, one level deeper in keys than the one running
/// it: `None`, and the run marked to stop, past [`MAX_DEPTH`].
pub(crate) fn enter_comparison<T>(compare: impl FnOnce() -> T) -> Option<T> {
    struct Leave(usize);
    impl Drop for Leave {
        fn drop(&mut self) {
            COMPARING.with(|comparing| comparing.set(self.0));
        }
    }
    let level = COMPARING.with(Cell::get);
    if level >= MAX_DEPTH {
        STOPPED.with(|stopped| stopped.set(true));
        return None;
    }
    COMPARING.with(|comparing| comparing.set(level + 1));
    let _leave = Leave(level);
    Some(compare())
}

/// Whether a comparison has stopped at [`MAX_DEPTH`] since the last
/// call, clearing the mark.
pub fn take_stopped_comparison() -> bool {
    STOPPED.with(|stopped| stopped.replace(false))
}

/// The trap for a comparison that stopped at [`MAX_DEPTH`].
pub(crate) fn stop_comparison() -> Trap {
    Trap::new(
        TrapKind::Panic,
        format!(
            "can't compare these values: they hold maps or sets whose keys hold maps or sets, more than {MAX_DEPTH} deep; use a simple key for each map or set instead, such as an id"
        ),
    )
}

/// The trap for a template nested more than [`MAX_DEPTH`] deep.
pub(crate) fn stop_template() -> Trap {
    Trap::new(
        TrapKind::Panic,
        format!(
            "can't fill this template: the result would nest messages with unfilled placeholders more than {MAX_DEPTH} deep; fill each message's placeholders before you put it in another"
        ),
    )
}
