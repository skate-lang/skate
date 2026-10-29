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
    /// The run took longer than its time limit.
    Timeout,
    /// The run's values took more memory than its limit.
    MemoryLimit,
    /// A Rust panic: a bug in a native or in the VM.
    Internal,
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
    /// The failure that caused it: the one `?? panic(…)` was given, or a
    /// top-level constant's.
    pub failure: Option<Box<FailureReport>>,
}

/// A failed `Result`, as a trap reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct FailureReport {
    /// The error's type: `NotFound`.
    pub error_type: String,
    /// What the error's `message` returned, unless it couldn't run.
    pub message: Option<String>,
    /// The error as Skate would write it.
    pub rendered: String,
    /// The error return trace: where it failed first, then each place
    /// that passed it on.
    pub trace: Vec<Location>,
}

impl Trap {
    pub fn new(kind: TrapKind, message: impl Into<String>) -> Trap {
        Trap {
            kind,
            message: message.into(),
            stack: Vec::new(),
            failure: None,
        }
    }
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        // Deep recursion repeats one location thousands of times.
        let mut locations = self.stack.iter().peekable();
        while let Some(location) = locations.next() {
            write!(f, "\n    at {location}")?;
            let mut repeats = 0;
            while locations.next_if(|next| *next == location).is_some() {
                repeats += 1;
            }
            if repeats > 0 {
                write!(f, "\n    … the same call {repeats} more times")?;
            }
        }
        if let Some(failure) = &self.failure {
            write!(f, "\n{failure}")?;
        }
        Ok(())
    }
}

impl fmt::Display for FailureReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.message {
            Some(message) => write!(f, "caused by: {message} ({})", self.rendered)?,
            None => write!(f, "caused by: {}", self.rendered)?,
        }
        for (i, location) in self.trace.iter().enumerate() {
            let step = if i == 0 { "failed" } else { "passed on" };
            write!(f, "\n    {step} at {location}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}:{}:{})",
            self.function, self.file, self.line, self.column
        )
    }
}
