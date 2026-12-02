//! Traps: why a run stopped. A plain value (kind, message, stack trace,
//! and any diagnostics a check that refused the program gave) that
//! `skate test`, the dev error page and the loader all report.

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
    /// What a check that refused the program found, said as a checker
    /// error is: a route table's conflicts, which `finish` finds as the
    /// program loads. A tool that has the program's source renders them
    /// with it, as it renders the checker's; without, [`Trap`]'s text
    /// gives each with its lines.
    pub diagnostics: Vec<TrapDiagnostic>,
}

/// A diagnostic a trap carries: a code (Skate's own, or a library's with
/// who refused in front), a headline, the program's lines it's about, and
/// what to do, as the checker would have said it. `refuse` from
/// `@skate.diagnostics` makes them, so a library's check that can only run
/// as the program loads reports like one that runs when it's checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapDiagnostic {
    /// `E0692`.
    pub code: String,
    /// One line saying what is wrong.
    pub message: String,
    /// The lines it's about, the primary one first.
    pub labels: Vec<TrapLabel>,
    pub notes: Vec<String>,
    pub help: Vec<String>,
}

/// A line of the program a [`TrapDiagnostic`] points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapLabel {
    pub at: Location,
    /// Short text shown there.
    pub message: String,
    /// Whether this is where the problem is, rather than context.
    pub primary: bool,
}

impl TrapDiagnostic {
    pub fn error(code: impl Into<String>, message: impl Into<String>) -> TrapDiagnostic {
        TrapDiagnostic {
            code: code.into(),
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
            help: Vec::new(),
        }
    }

    pub fn primary(mut self, at: Location, message: impl Into<String>) -> TrapDiagnostic {
        self.labels.push(TrapLabel {
            at,
            message: message.into(),
            primary: true,
        });
        self
    }

    pub fn secondary(mut self, at: Location, message: impl Into<String>) -> TrapDiagnostic {
        self.labels.push(TrapLabel {
            at,
            message: message.into(),
            primary: false,
        });
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> TrapDiagnostic {
        self.notes.push(note.into());
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> TrapDiagnostic {
        self.help.push(help.into());
        self
    }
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
            diagnostics: Vec::new(),
        }
    }

    /// A panic that refuses the program with `diagnostics`, `message`
    /// summing them up in a line.
    pub fn refusing(message: impl Into<String>, diagnostics: Vec<TrapDiagnostic>) -> Trap {
        Trap {
            diagnostics,
            ..Trap::new(TrapKind::Panic, message)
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
        for diagnostic in &self.diagnostics {
            write!(f, "\n{diagnostic}")?;
        }
        Ok(())
    }
}

/// Without the source at hand: the headline, then each line it's about
/// as `file:line:column`, which terminals and editors open.
impl fmt::Display for TrapDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error[{}]: {}", self.code, self.message)?;
        for label in &self.labels {
            let at = &label.at;
            write!(
                f,
                "\n    {}:{}:{}: {}",
                at.file, at.line, at.column, label.message
            )?;
        }
        for note in &self.notes {
            write!(f, "\n    note: {note}")?;
        }
        for help in &self.help {
            write!(f, "\n    help: {help}")?;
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
