//! Traps: why a run stopped. A plain value (kind, message, stack trace)
//! that `skate test`, the dev error page and the loader all report.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum TrapKind {
    Panic,
    IntegerOverflow,
    DivisionByZero,
    IndexOutOfRange,
    /// A write through `[ ]` that couldn't happen (past an array's end).
    SetFailed,
    StackOverflow,
    NativeDepth,
    /// A native the program needs isn't available.
    MissingNative,
    /// Code the compiler marked as never running did run, or a function
    /// the compiler couldn't compile was called.
    Unreachable,
    /// A top-level constant read while it's being computed: the constants
    /// in the cycle, from the one read.
    LoadCycle {
        constants: Vec<String>,
    },
    /// A top-level constant's initialiser failed (`try` at the top level).
    TopLevelFailure,
    /// A value a top-level constant can't keep (an iterator).
    CantFreeze,
}

/// A source location in a stack trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub function: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trap {
    pub kind: TrapKind,
    pub message: String,
    /// Innermost call first.
    pub stack: Vec<Location>,
}

impl Trap {
    pub fn new(kind: TrapKind, message: impl Into<String>) -> Trap {
        Trap {
            kind,
            message: message.into(),
            stack: Vec::new(),
        }
    }
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        // Deep recursion repeats one location thousands of times.
        let mut locations = self.stack.iter().peekable();
        while let Some(location) = locations.next() {
            write!(
                f,
                "\n    at {} ({}:{}:{})",
                location.function, location.file, location.line, location.column
            )?;
            let mut repeats = 0;
            while locations.next_if(|next| *next == location).is_some() {
                repeats += 1;
            }
            if repeats > 0 {
                write!(f, "\n    … the same call {repeats} more times")?;
            }
        }
        Ok(())
    }
}
