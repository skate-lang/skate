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
    /// An application's `onStart` failed, so its version doesn't load.
    StartFailure,
    /// A function the runtime called when something happened (a timer
    /// falling due) returned a failure it didn't handle.
    HandlerFailure,
    /// A value a top-level constant can't keep (an iterator).
    CantFreeze,
    /// Standard output's reader has gone (`EPIPE`): the run stops
    /// quietly, as a command-line tool does when `head` has read enough.
    OutputClosed,
    /// The host asked the run to stop (SIGINT or SIGTERM under `skate
    /// run`): it stops at its next step, as at its time limit.
    Interrupted,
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
        // Deep recursion repeats one location, or a few in turn (through
        // a lambda), thousands of times: each run is shown once.
        let stack = &self.stack;
        let mut i = 0;
        while i < stack.len() {
            let (period, repeats) = (1..=4)
                .map(|period| (period, repeats(stack, i, period)))
                .find(|&(_, repeats)| repeats > 0)
                .unwrap_or((1, 0));
            for location in &stack[i..i + period] {
                write!(f, "\n    at {location}")?;
            }
            match (period, repeats) {
                (_, 0) => {}
                (1, n) => write!(f, "\n    … the same call {n} more times")?,
                (p, n) => write!(f, "\n    … the same {p} calls {n} more times")?,
            }
            i += period * (repeats + 1);
        }
        if let Some(failure) = &self.failure {
            write!(f, "\n{failure}")?;
        }
        Ok(())
    }
}

/// How many times the `period` locations from `start` repeat right
/// after themselves.
fn repeats(stack: &[Location], start: usize, period: usize) -> usize {
    let block = match stack.get(start..start + period) {
        Some(block) => block,
        None => return 0,
    };
    let mut count = 0;
    while stack.get(start + period * (count + 1)..start + period * (count + 2)) == Some(block) {
        count += 1;
    }
    count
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
