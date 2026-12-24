//! The interpreter: runs functions of a compiled program.
//!
//! Registers live in one `Vec`; each call pushes a frame (function, pc,
//! base) on an explicit stack, so deep recursion is a trap, never a
//! crashed thread. A call's arguments are in a window of the caller's
//! registers, which becomes the start of the callee's frame; the result
//! is left at the window's start.

use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use indexmap::{IndexMap, IndexSet};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use skate_bytecode::{CmpOp, Code, Constant, Kind, Op, Origin, Reg, SlotId, TypeDesc, Width};
use skate_html::Fill;

use crate::conform;
use crate::depth;
use crate::frozen::{self, FrozenGlobals, FrozenValue};
use crate::heap;
use crate::trap::{FailureReport, Location, Trap, TrapKind};
use crate::value::{
    Closure, Dec, Failure, Format, IterSource, Key, Piece, Query, Selection, Selector, Shared,
    SqlPiece, Template, Value, Variant, Wrap, equal,
};

/// A function implemented in Rust: the standard library's `native`
/// declarations and the language's own operations.
pub type NativeFn = fn(&mut Vm<'_>, Args) -> Result<Value, Trap>;

/// Where a native's arguments are: a window of registers.
#[derive(Debug, Clone, Copy)]
pub struct Args {
    base: usize,
    count: usize,
}

impl Args {
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// The natives a program can call, by symbol.
#[derive(Clone, Default)]
pub struct NativeTable {
    by_name: HashMap<String, NativeFn>,
}

impl NativeTable {
    /// The language's own natives (iteration, building maps and sets).
    pub fn new() -> NativeTable {
        let mut table = NativeTable::default();
        crate::builtins::register(&mut table);
        table
    }

    pub fn register(&mut self, name: &str, native: NativeFn) {
        self.by_name.insert(name.to_string(), native);
    }

    pub fn get(&self, name: &str) -> Option<NativeFn> {
        self.by_name.get(name).copied()
    }

    /// Each native `code` calls, by its index there, or `None` where
    /// this table has none (calling it traps). Done once per program, so
    /// a session doesn't look every name up again.
    pub fn resolve(&self, code: &Code) -> Vec<Option<NativeFn>> {
        code.natives
            .iter()
            .map(|native| self.get(&native.name))
            .collect()
    }
}

/// What a run may use: how deep calls may go, how long it may take and
/// how much memory its values may take.
/// A run is one outermost [`Vm::call`] (a request, a test, a script)
/// or one [`Vm::compute_globals`].
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_frames: usize,
    pub max_native_depth: u32,
    /// Wall-clock time; none means no limit.
    pub time: Option<Duration>,
    /// Bytes of Skate values made during the run and still alive (see
    /// [`crate::heap`]): not the process's memory. None means no limit.
    pub memory: Option<usize>,
    /// Test every call's arguments, and what it returns, against the
    /// callee's signature, and trap as a compiler bug on a value that
    /// isn't of its type: what the checker promised and the VM was
    /// handed disagree. For test runs; it costs every call a walk over
    /// its values, so a server's runs leave it off.
    pub checked: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_frames: 10_000,
            max_native_depth: 64,
            time: None,
            memory: None,
            checked: false,
        }
    }
}

impl Limits {
    /// These limits, with every call checked (see [`Limits::checked`]).
    pub fn enable_checks(self) -> Limits {
        Limits {
            checked: true,
            ..self
        }
    }
}

/// The limits of the run going on: [`Limits`]' as it starts, which a
/// native may change for the rest of it (`setLimits`).
#[derive(Debug, Clone, Copy)]
struct RunLimits {
    started: Instant,
    time: Option<Duration>,
    memory: Option<usize>,
}

impl RunLimits {
    /// A run starting now under `limits`.
    fn starting(limits: &Limits) -> RunLimits {
        RunLimits {
            started: Instant::now(),
            time: limits.time,
            memory: limits.memory,
        }
    }

    /// When it must stop: its time limit from when it started.
    fn deadline(&self) -> Option<Instant> {
        self.time.map(|time| self.started + time)
    }
}

/// Whether the host has asked every run in the process to stop.
static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks every run in the process to stop at its next step, as its time
/// limit would stop it, with an `Interrupted` trap: `skate run` on
/// SIGINT or SIGTERM. Safe to call from a signal-watching thread.
pub fn interrupt() {
    INTERRUPTED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Calls and backward jumps between looks at the clock: straight-line
/// code can't run long without one, so a run stops soon after its
/// deadline without reading the clock on every step.
const CLOCK_EVERY: u32 = 1024;

enum Slot<'c> {
    NotComputed,
    Computing,
    Frozen(&'c FrozenValue),
    Done(Value),
}

/// Where a returning frame's value goes.
enum Ret {
    /// The caller's window.
    Window,
    /// Out of `run`, to Rust.
    Exit,
    /// A top-level constant computed on demand while loading, and the
    /// register that asked for it.
    Global { g: u32, dest: usize },
}

struct Frame {
    function: u32,
    pc: usize,
    base: usize,
    /// Where the registers in use end: this frame's, or its caller's
    /// when the call window sits low in the caller's frame.
    end: usize,
    closure: Option<Shared<Closure>>,
    ret: Ret,
}

pub struct Vm<'c> {
    code: &'c Code,
    /// `code.natives` resolved by [`NativeTable::resolve`].
    natives: &'c [Option<NativeFn>],
    regs: Vec<Value>,
    frames: Vec<Frame>,
    /// The constant pool, made into values on first use.
    constants: Vec<Option<Value>>,
    globals: Vec<Slot<'c>>,
    /// Whose frozen constants `globals` holds, for the thread's thawed
    /// copies: see [`FrozenGlobals`]. 0 while loading.
    program: u64,
    /// Constants being computed while loading, outermost first.
    computing: Vec<u32>,
    native_depth: u32,
    limits: Limits,
    /// Runs in progress: entries from Rust, nested by natives.
    runs: u32,
    /// The running run's own limits: `limits`' as it starts, and what
    /// it set itself since ([`Vm::limit_time`], [`Vm::limit_memory`]).
    run: RunLimits,
    deadline: Option<Instant>,
    /// The thread's count of value bytes when the run started.
    baseline: usize,
    /// Bytes of values made for the next run before it starts, which
    /// it's charged for as though it had made them ([`Vm::charge_next_run`]).
    precharged: usize,
    /// Calls and backward jumps left until the clock is read.
    countdown: u32,
    /// State the program's host keeps for its natives (a test runner's
    /// results), reached by type.
    host: Option<Box<dyn Any>>,
    /// URLs an HTML template blocked, for the host to log.
    blocked: Vec<BlockedUrl>,
    refused: Vec<RefusedBody>,
    /// Where the run first sent `text/html` through `setBody`, for the
    /// development server to suggest `setHtml`.
    html_body: Option<Location>,
    /// The cookies last read, with the `cookie` headers they were read
    /// from, so asking again costs a comparison, not a parse.
    cookies: Option<(Vec<String>, Value)>,
    /// What routing last found, most recent last: a route, the raw path
    /// it took and the values it decoded from it, so a handler matching
    /// its route against the request costs a comparison, not a second
    /// match. A few, for a handler that dispatches another table.
    matched: Vec<(Value, Value, Value)>,
    /// The project's directory (where `skate.toml` is), which relative
    /// paths in the program's settings are relative to.
    directory: Option<std::path::PathBuf>,
    /// The profile's parameters, as a frozen `Json`, if the host gave
    /// them: what `ProfileParameters.read()` returns.
    parameters: Option<&'c FrozenValue>,
    /// Where the program's `log` calls go.
    logging: Logging,
}

/// Where a run's log entries go.
pub enum Logging {
    /// Standard error, from `info` up: what a run gets when its host says
    /// nothing, such as computing the top-level constants.
    Stderr,
    /// A host's log, with the reference of the request the run is for.
    To {
        log: std::sync::Arc<skate_log::Log>,
        reference: Option<skate_log::Reference>,
    },
    /// Kept for the host to read, every level: a test's entries.
    Capture(Vec<Logged>),
}

/// The log on standard error, from `info` up, shared by every run that
/// has no host's log.
fn stderr_log() -> &'static std::sync::Arc<skate_log::Log> {
    static STDERR: std::sync::OnceLock<std::sync::Arc<skate_log::Log>> = std::sync::OnceLock::new();
    STDERR.get_or_init(|| std::sync::Arc::new(skate_log::Log::stderr(skate_log::Level::Info)))
}

/// An entry a run logged, as the app wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct Logged {
    pub level: skate_log::Level,
    pub message: String,
    pub at: Location,
}

/// A value an HTML template wrote as `about:invalid#blocked` because
/// its URL scheme isn't allowed.
#[derive(Debug, Clone, PartialEq)]
/// A body a reader turned down because the request didn't say it was
/// the kind it reads. Logged for the operator in development.
pub struct RefusedBody {
    pub at: Location,
    /// The content type the reader wanted.
    pub expected: String,
    /// What the request said, or `None` when it said nothing.
    pub found: Option<String>,
}

pub struct BlockedUrl {
    pub at: Location,
    /// The attribute, as written (`href`).
    pub attribute: String,
    /// The value's first 64 characters.
    pub value: String,
}

impl<'c> Vm<'c> {
    /// A VM for loading: top-level constants are computed when read.
    /// `natives` is `code`'s, resolved by [`NativeTable::resolve`].
    pub fn loading(code: &'c Code, natives: &'c [Option<NativeFn>], limits: Limits) -> Vm<'c> {
        let globals = code.globals.iter().map(|_| Slot::NotComputed).collect();
        Vm::new(code, natives, globals, limits)
    }

    /// A VM over a loaded program: top-level constants are the frozen
    /// values, made into values on the thread's first use and shared by
    /// its later sessions. `natives` is `code`'s, resolved by
    /// [`NativeTable::resolve`] once for every session.
    pub fn session(
        code: &'c Code,
        natives: &'c [Option<NativeFn>],
        globals: &'c FrozenGlobals,
        limits: Limits,
    ) -> Vm<'c> {
        globals.enter();
        let slots = globals.iter().map(Slot::Frozen).collect();
        let mut vm = Vm::new(code, natives, slots, limits);
        vm.program = globals.program();
        vm
    }

    fn new(
        code: &'c Code,
        natives: &'c [Option<NativeFn>],
        globals: Vec<Slot<'c>>,
        limits: Limits,
    ) -> Vm<'c> {
        Vm {
            code,
            natives,
            regs: Vec::new(),
            frames: Vec::new(),
            constants: vec![None; code.constants.len()],
            globals,
            program: 0,
            computing: Vec::new(),
            native_depth: 0,
            limits,
            runs: 0,
            run: RunLimits::starting(&limits),
            deadline: None,
            baseline: 0,
            precharged: 0,
            countdown: CLOCK_EVERY,
            host: None,
            blocked: Vec::new(),
            refused: Vec::new(),
            html_body: None,
            cookies: None,
            matched: Vec::new(),
            logging: Logging::Stderr,
            directory: None,
            parameters: None,
        }
    }

    pub fn code(&self) -> &'c Code {
        self.code
    }

    // ---- entry points ----

    /// Runs a function with these arguments.
    pub fn call(&mut self, function: u32, args: Vec<Value>) -> Result<Value, Trap> {
        self.in_run(|vm| vm.call_with(function, args, None))
    }

    /// Runs `f` as part of a run, which starts the run's clock unless
    /// one is going already.
    fn in_run<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, Trap>) -> Result<T, Trap> {
        if self.runs == 0 {
            self.start_run();
        }
        self.runs += 1;
        let result = f(self);
        self.runs -= 1;
        result
    }

    /// Starts a run's clock and memory count, under `limits`.
    fn start_run(&mut self) {
        self.run = RunLimits::starting(&self.limits);
        self.deadline = self.run.deadline();
        self.baseline = heap::used().wrapping_sub(std::mem::take(&mut self.precharged));
        self.countdown = CLOCK_EVERY;
    }

    /// The limits each run starts with.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// When the running run started: what its time limit counts from.
    pub fn started_at(&self) -> Instant {
        self.run.started
    }

    /// Gives the running run `time` from when it started, not from now:
    /// a run that has had that long already stops at its next check.
    /// The caller decides whether the run may have it.
    pub fn limit_time(&mut self, time: Duration) {
        self.run.time = Some(time);
        self.deadline = self.run.deadline();
    }

    /// Gives the running run `bytes` of values, counted as its memory
    /// always is, from when it started.
    pub fn limit_memory(&mut self, bytes: usize) {
        self.run.memory = Some(bytes);
    }

    /// Counts `bytes` of values already made against the next run's
    /// memory, as though the run had made them: what a host builds to
    /// hand a run (a WebSocket message) is the run's like any value it
    /// makes, though it was made before the run's count began.
    pub fn charge_next_run(&mut self, bytes: usize) {
        self.precharged = bytes;
    }

    /// Stops a native's long loop when the run is out of time or
    /// memory, or the host has asked every run to stop ([`interrupt`]).
    pub fn check_limits(&self) -> Result<(), Trap> {
        self.check_memory()?;
        if INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Trap::new(TrapKind::Interrupted, "interrupted"));
        }
        match self.deadline {
            Some(deadline) if Instant::now() >= deadline => Err(self.timeout()),
            _ => Ok(()),
        }
    }

    /// Counts a call or a backward jump: checks the memory limit, and
    /// reads the clock every `CLOCK_EVERY`.
    #[inline]
    fn tick(&mut self) -> Result<(), Trap> {
        self.check_memory()?;
        self.countdown -= 1;
        if self.countdown == 0 {
            self.countdown = CLOCK_EVERY;
            return self.check_limits();
        }
        Ok(())
    }

    /// How many more bytes of values the run may take before its memory
    /// limit: for a native about to make a large value, which should
    /// refuse before allocating rather than be stopped after. `usize::MAX`
    /// with no limit.
    pub fn room_left(&self) -> usize {
        match self.run.memory {
            Some(limit) => room(limit, heap::used(), self.baseline),
            None => usize::MAX,
        }
    }

    /// The memory-limit trap if `bytes` more wouldn't fit: called by a
    /// native before it allocates them.
    pub fn room_for(&self, bytes: usize) -> Result<(), Trap> {
        match self.run.memory {
            Some(limit) if bytes > self.room_left() => Err(self.out_of_memory(limit)),
            _ => Ok(()),
        }
    }

    #[inline]
    fn check_memory(&self) -> Result<(), Trap> {
        // After every native, which may have compared values.
        check_comparison()?;
        if let Some(limit) = self.run.memory
            && heap::used().wrapping_sub(self.baseline) as isize > limit as isize
        {
            return Err(self.out_of_memory(limit));
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn out_of_memory(&self, limit: usize) -> Trap {
        Trap::new(
            TrapKind::MemoryLimit,
            format!(
                "stopped when its values took more than {}, the memory limit for a run",
                bytes_text(limit)
            ),
        )
    }

    #[cold]
    #[inline(never)]
    fn timeout(&self) -> Trap {
        let time = self.run.time.unwrap_or_default();
        Trap::new(
            TrapKind::Timeout,
            format!(
                "stopped after {}, the time limit for a run",
                duration_text(time)
            ),
        )
    }

    /// Gives natives the host's state (see [`Vm::host_mut`]).
    pub fn set_directory(&mut self, directory: std::path::PathBuf) {
        self.directory = Some(directory);
    }

    /// Gives `ProfileParameters.read()` the profile's parameters.
    pub fn set_parameters(&mut self, parameters: &'c FrozenValue) {
        self.parameters = Some(parameters);
    }

    /// The profile's parameters, if the host gave them.
    pub fn parameters(&self) -> Option<&'c FrozenValue> {
        self.parameters
    }

    /// The project's directory, if the host gave one: relative paths in
    /// settings (`sqlite:data.db`) are relative to it.
    pub fn directory(&self) -> Option<&std::path::Path> {
        self.directory.as_deref()
    }

    /// Where the program's `log` calls go from now on.
    pub fn set_logging(&mut self, logging: Logging) {
        self.logging = logging;
    }

    /// The entries captured since the last call, when logging is
    /// [`Logging::Capture`].
    pub fn take_logged(&mut self) -> Vec<Logged> {
        match &mut self.logging {
            Logging::Capture(entries) => std::mem::take(entries),
            _ => Vec::new(),
        }
    }

    /// The entries captured so far, oldest first, left in place.
    pub fn logged(&self) -> &[Logged] {
        match &self.logging {
            Logging::Capture(entries) => entries,
            _ => &[],
        }
    }

    /// Writes one entry for the running native's caller: the app's
    /// `log(level, message)`, which ends with where it was written. A
    /// standard-library function that logs (`response.answer`) is
    /// placed at the app's line that called it, the one a reader can
    /// act on.
    pub fn log(&mut self, level: skate_log::Level, message: &str) {
        let at = self.app_caller();
        let position = format!("{}:{}", at.file, at.line);
        match &mut self.logging {
            Logging::Stderr => {
                stderr_log().write(&skate_log::Entry {
                    position: Some(&position),
                    ..skate_log::Entry::new(level, message)
                });
            }
            Logging::To { log, reference } => log.write(&skate_log::Entry {
                reference: reference.as_ref(),
                position: Some(&position),
                ..skate_log::Entry::new(level, message)
            }),
            Logging::Capture(entries) => entries.push(Logged {
                level,
                message: message.to_string(),
                at,
            }),
        }
    }

    /// Where a line about this run goes when it's written later, from
    /// another thread, once the run may have ended: the host's log with
    /// the run's reference, or standard error when the run has none (a
    /// test's captured entries have been read by then).
    pub fn log_for_later(&self) -> (std::sync::Arc<skate_log::Log>, Option<skate_log::Reference>) {
        match &self.logging {
            Logging::To { log, reference } => (std::sync::Arc::clone(log), reference.clone()),
            Logging::Stderr | Logging::Capture(_) => (std::sync::Arc::clone(stderr_log()), None),
        }
    }

    pub fn set_host(&mut self, host: Box<dyn Any>) {
        self.host = Some(host);
    }

    pub fn take_host(&mut self) -> Option<Box<dyn Any>> {
        self.host.take()
    }

    /// The host's state, if it's a `T`.
    pub fn host_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.host.as_mut()?.downcast_mut()
    }

    /// How many calls are running: a trap's stack has one location per
    /// call, innermost first.
    pub fn depth(&self) -> usize {
        self.frames.len()
    }

    /// Calls a function value as a run of its own, under fresh limits
    /// (a test inside a test file's run).
    pub fn call_value_as_run(&mut self, callee: &Value, args: Vec<Value>) -> Result<Value, Trap> {
        let saved = (self.run, self.deadline, self.baseline, self.countdown);
        self.start_run();
        let result = self.call_value(callee, args);
        (self.run, self.deadline, self.baseline, self.countdown) = saved;
        result
    }

    /// Calls a function value (a closure) from a native.
    pub fn call_value(&mut self, callee: &Value, args: Vec<Value>) -> Result<Value, Trap> {
        let Value::Closure(closure) = callee else {
            return Err(Trap::new(
                TrapKind::Unreachable,
                "called a value that isn't a function",
            ));
        };
        if self.native_depth >= self.limits.max_native_depth {
            return Err(Trap::new(
                TrapKind::NativeDepth,
                format!(
                    "calls through functions such as `map` are nested more than {} deep",
                    self.limits.max_native_depth
                ),
            ));
        }
        self.native_depth += 1;
        let result = self.call_with(closure.function, args, Some(closure.clone()));
        self.native_depth -= 1;
        result
    }

    fn call_with(
        &mut self,
        function: u32,
        args: Vec<Value>,
        closure: Option<Shared<Closure>>,
    ) -> Result<Value, Trap> {
        let base = self.regs.len();
        let count = args.len();
        self.regs.extend(args);
        let depth = self.frames.len();
        if let Err(trap) = self.enter(function, base, count, closure, Ret::Exit) {
            self.regs.truncate(base);
            return Err(self.traced(trap));
        }
        // A native ran to completion, leaving its result.
        if self.frames.len() == depth {
            let value = std::mem::take(&mut self.regs[base]);
            self.regs.truncate(base);
            return Ok(value);
        }
        self.run(depth)
    }

    /// Computes every top-level constant, in order (reading one not
    /// computed yet computes it first).
    pub fn compute_globals(&mut self) -> Result<Vec<Value>, Trap> {
        self.in_run(Vm::compute_each_global)
    }

    fn compute_each_global(&mut self) -> Result<Vec<Value>, Trap> {
        for g in 0..self.globals.len() {
            if matches!(self.globals[g], Slot::NotComputed) {
                self.compute_global(g as u32)?;
            }
        }
        Ok(self
            .globals
            .iter()
            .map(|slot| match slot {
                Slot::Done(value) => value.clone(),
                _ => Value::Null,
            })
            .collect())
    }

    /// Computes a constant that hasn't been, and keeps it.
    fn compute_global(&mut self, g: u32) -> Result<Value, Trap> {
        self.globals[g as usize] = Slot::Computing;
        self.computing.push(g);
        let init = self.code.globals[g as usize].init.0;
        let value = self.call(init, Vec::new())?;
        let value = self.finish_global(g, value)?;
        self.computing.pop();
        self.globals[g as usize] = Slot::Done(value.clone());
        Ok(value)
    }

    /// A top-level constant's value, for a host that reads one the
    /// program exports: the server reads the entrypoint's `app`. A
    /// session's constants were computed when the program loaded, and
    /// are thawed here on first use as the program's own reads are.
    pub fn global_value(&mut self, g: u32) -> Result<Value, Trap> {
        match &self.globals[g as usize] {
            Slot::Done(value) => Ok(value.clone()),
            Slot::Frozen(frozen) => {
                let value = frozen::thawed(self.program, g, frozen);
                self.globals[g as usize] = Slot::Done(value.clone());
                Ok(value)
            }
            Slot::NotComputed => self.in_run(|vm| vm.compute_global(g)),
            Slot::Computing => Err(Trap::new(
                TrapKind::Unreachable,
                "read a top-level constant from outside the program while it was being computed",
            )),
        }
    }

    /// Runs a function value with these arguments, as [`Vm::call`] runs
    /// a function: a host calling a function the program handed it, as
    /// the server calls an application's `onRequest`.
    pub fn call_closure(&mut self, callee: &Value, args: Vec<Value>) -> Result<Value, Trap> {
        let Value::Closure(closure) = callee else {
            return Err(Trap::new(
                TrapKind::Unreachable,
                "called a value that isn't a function",
            ));
        };
        let closure = closure.clone();
        self.in_run(|vm| vm.call_with(closure.function, args, Some(closure)))
    }

    /// What a failed `Result` holds, as a trap reports it, for a host
    /// that was handed one: `None` for any other value.
    pub fn failure(&mut self, value: &Value) -> Option<FailureReport> {
        match value {
            Value::Failure(failure) => Some(self.failure_report(failure)),
            _ => None,
        }
    }

    /// A computed constant: a failure stops the load unless the
    /// constant's type is a `Result`.
    fn finish_global(&mut self, g: u32, value: Value) -> Result<Value, Trap> {
        let global = &self.code.globals[g as usize];
        if let Value::Failure(failure) = &value
            && !global.result
        {
            let mut trap = Trap::new(
                TrapKind::TopLevelFailure,
                format!("computing the top-level constant `{}` failed", global.name),
            );
            trap.failure = Some(Box::new(self.failure_report(failure)));
            return Err(trap);
        }
        Ok(value)
    }

    // ---- arguments for natives ----

    pub fn arg(&self, args: Args, i: usize) -> &Value {
        &self.regs[args.base + i]
    }

    /// Moves an argument out, so a unique value stays unique.
    pub fn take_arg(&mut self, args: Args, i: usize) -> Value {
        std::mem::take(&mut self.regs[args.base + i])
    }

    /// An argument to change in place: a `mutable self` native changes
    /// its receiver here, and the caller gets the final value back.
    pub fn arg_mut(&mut self, args: Args, i: usize) -> &mut Value {
        &mut self.regs[args.base + i]
    }

    /// The empty record, `{}`: a request's `params` before a route has
    /// matched it.
    pub fn empty_record(&self) -> Value {
        let tag = self
            .code
            .layouts
            .iter()
            .position(|layout| !layout.named && layout.fields.is_empty())
            .expect("the compiler always lays out the empty record");
        Value::record(tag as u16, Vec::new())
    }

    /// A value of a standard-library record type, its fields by name
    /// (missing ones `null`); `null` if the program doesn't have the type.
    pub fn std_record(&self, type_name: &str, values: &[(&str, Value)]) -> Value {
        let tag = self
            .code
            .std_types
            .iter()
            .find(|(name, _)| name == type_name)
            .map(|(_, tag)| *tag);
        self.error_record(tag, values)
    }

    /// Whether `value` is a record of the standard-library type named
    /// `type_name`.
    pub fn is_std_record(&self, value: &Value, type_name: &str) -> bool {
        let Value::Record(record) = value else {
            return false;
        };
        self.code
            .std_types
            .iter()
            .any(|(name, tag)| name == type_name && tag.0 == record.tag)
    }

    /// When the running request or test must stop: a native that waits
    /// never waits past it.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// The URLs HTML templates blocked since the last call.
    pub fn take_blocked_urls(&mut self) -> Vec<BlockedUrl> {
        std::mem::take(&mut self.blocked)
    }

    /// A body a reader turned down since the last call: the client
    /// didn't say what it was sending. The client gets a 415 either
    /// way; this is for the operator, who otherwise sees nothing.
    pub fn take_refused_bodies(&mut self) -> Vec<RefusedBody> {
        std::mem::take(&mut self.refused)
    }

    /// Where the run first gave `setBody` a `text/html` body since the
    /// last call, if it did.
    pub fn take_html_body(&mut self) -> Option<Location> {
        self.html_body.take()
    }

    /// Records the caller as having sent HTML through `setBody`; only
    /// the first is kept.
    pub fn note_html_body(&mut self) {
        if self.html_body.is_none() {
            self.html_body = Some(self.caller());
        }
    }

    /// The cookies read from exactly these `cookie` headers, if they're
    /// the ones last read.
    pub fn find_cookies(&self, headers: &[String]) -> Option<Value> {
        let (read, cookies) = self.cookies.as_ref()?;
        (read.as_slice() == headers).then(|| cookies.clone())
    }

    /// Keeps the cookies read from `headers`, for [`Vm::find_cookies`].
    pub fn keep_cookies(&mut self, headers: Vec<String>, cookies: Value) {
        self.cookies = Some((headers, cookies));
    }

    /// The values kept with [`Vm::keep_matched`] for a route and raw
    /// path that `same` says are the ones asked about, the most recent
    /// first.
    pub fn find_matched(&self, same: impl Fn(&Value, &Value) -> bool) -> Option<Value> {
        self.matched
            .iter()
            .rev()
            .find(|(route, path, _)| same(route, path))
            .map(|(_, _, values)| values.clone())
    }

    /// Keeps the values a route decoded from a raw path, for
    /// [`Vm::find_matched`], forgetting the oldest beyond a few.
    pub fn keep_matched(&mut self, route: Value, path: Value, values: Value) {
        const KEPT: usize = 4;
        if self.matched.len() == KEPT {
            self.matched.remove(0);
        }
        self.matched.push((route, path, values));
    }

    /// Records one, for a native that refused a body over its type.
    pub fn refuse_body(&mut self, expected: &str, found: Option<&str>) {
        self.refused.push(RefusedBody {
            at: self.caller(),
            expected: expected.to_string(),
            found: found.map(str::to_string),
        });
    }

    #[cold]
    fn blocked_url(&mut self, slot: SlotId, value: String) {
        let attribute = self.code.slots[usize::from(slot.0)]
            .attribute
            .clone()
            .unwrap_or_default();
        let at = self.caller();
        self.blocked.push(BlockedUrl {
            at,
            attribute,
            value,
        });
    }

    /// Where the running native was called from.
    /// The innermost caller outside the standard library: the app's line
    /// a standard-library function was called from.
    pub fn app_caller(&self) -> Location {
        for frame in self.frames.iter().rev() {
            let function = &self.code.functions[frame.function as usize];
            let in_std = self
                .code
                .files
                .get(function.file as usize)
                .is_some_and(|file| file.starts_with("<@"));
            if !in_std {
                return self.location(frame.function, frame.pc.saturating_sub(1));
            }
        }
        self.caller()
    }

    /// Where the function the running native was called from was itself
    /// called: the frame above the native's caller, at its call. `None`
    /// when Skate itself called that function (a top-level constant's
    /// computation, `main`, a test), so no line of the program did.
    pub fn find_outer_caller(&self) -> Option<Location> {
        let mut frames = self.frames.iter().rev();
        let inner = frames.next()?;
        if !matches!(inner.ret, Ret::Window | Ret::Exit) {
            return None;
        }
        let outer = frames.next()?;
        Some(self.location(outer.function, outer.pc.saturating_sub(1)))
    }

    /// Who wrote the function the running native was called from: the
    /// standard library, the app or a package. The standard library
    /// counts only when it called the native by name: one handed the
    /// native as a value (a callback a std function calls) speaks for
    /// whoever handed it over, the innermost caller outside std.
    pub fn find_caller_origin(&self) -> Origin {
        let mut frames = self.frames.iter().rev();
        let Some(frame) = frames.next() else {
            return Origin::App;
        };
        let origin = self.origin_of(frame.function);
        let function = &self.code.functions[frame.function as usize];
        let by_name = matches!(
            function.ops.get(frame.pc.wrapping_sub(1)),
            Some(Op::Call { .. })
        );
        if origin != Origin::Std || by_name {
            return origin;
        }
        frames
            .map(|frame| self.origin_of(frame.function))
            .find(|origin| *origin != Origin::Std)
            .unwrap_or(Origin::App)
    }

    /// Who wrote `function`. A program compiled without the table (a
    /// hand-built one) tells the standard library by its files' names,
    /// `<@skate.http>`.
    fn origin_of(&self, function: u32) -> Origin {
        let file = self.code.functions[function as usize].file as usize;
        if let Some(origin) = self.code.origins.get(file) {
            return origin.clone();
        }
        match self.code.files.get(file) {
            Some(name) if name.starts_with("<@") => Origin::Std,
            _ => Origin::App,
        }
    }

    pub fn caller(&self) -> Location {
        match self.frames.last() {
            Some(frame) => self.location(frame.function, frame.pc.saturating_sub(1)),
            None => Location {
                file: String::new(),
                line: 0,
                column: 0,
                function: String::new(),
            },
        }
    }

    /// A copy of the record with one field replaced, keeping its type
    /// and its other fields. For a native that derives a value from the
    /// one it was given, as a message's header helpers do.
    pub fn with_field(&self, record: &Value, name: &str, value: Value) -> Value {
        let Value::Record(record) = record else {
            return Value::Null;
        };
        let layout = &self.code.layouts[usize::from(record.tag)];
        let Some(at) = layout
            .fields
            .iter()
            .position(|f| self.code.fields[usize::from(f.0)] == name)
        else {
            return Value::Record(record.clone());
        };
        let mut fields = record.fields.clone();
        fields[at] = value;
        Value::record(record.tag, fields)
    }

    /// A record's field by name; `null` if it has none by that name.
    pub fn field(&self, record: &Value, name: &str) -> Value {
        let Value::Record(record) = record else {
            return Value::Null;
        };
        let layout = &self.code.layouts[usize::from(record.tag)];
        layout
            .fields
            .iter()
            .position(|f| self.code.fields[usize::from(f.0)] == name)
            .map(|i| record.fields[i].clone())
            .unwrap_or_default()
    }

    /// A field moved out of a record nothing else holds, so a unique
    /// value in it stays unique; a shared record's field is cloned, as
    /// [`Vm::field`] does.
    pub fn take_field(&self, record: &mut Value, name: &str) -> Value {
        let Value::Record(shared) = record else {
            return Value::Null;
        };
        let layout = &self.code.layouts[usize::from(shared.tag)];
        let Some(at) = layout
            .fields
            .iter()
            .position(|f| self.code.fields[usize::from(f.0)] == name)
        else {
            return Value::Null;
        };
        match Rc::get_mut(shared) {
            Some(unique) => std::mem::take(&mut unique.edit().fields[at]),
            None => shared.fields[at].clone(),
        }
    }

    /// A value as Skate would write it.
    pub fn render(&self, value: &Value) -> String {
        crate::render::render(self.code, value)
    }

    // ---- frames ----

    fn enter(
        &mut self,
        function: u32,
        base: usize,
        count: usize,
        closure: Option<Shared<Closure>>,
        ret: Ret,
    ) -> Result<(), Trap> {
        self.tick()?;
        let f = &self.code.functions[function as usize];
        // A function value may take fewer parameters than its type
        // passes: the arguments it doesn't take are dropped here, so its
        // registers past them start empty, as for any call.
        let count = count.min(usize::from(f.params));
        if self.limits.checked {
            let captures = closure.as_ref().map(|c| c.captures.as_slice());
            self.check_arguments(function, base, count, captures)?;
        }
        if let Some(native) = f.native {
            let Some(native_fn) = self.natives[usize::from(native)] else {
                let name = &self.code.natives[usize::from(native)];
                return Err(Trap::new(
                    TrapKind::MissingNative,
                    format!("`{}` isn't available yet", name.name),
                ));
            };
            let result = native_fn(self, Args { base, count })?;
            self.check_memory()?;
            let f = &self.code.functions[function as usize];
            if self.limits.checked {
                let final_self = f.mutable_self.then(|| &self.regs[base]);
                self.check_result(function, &result, final_self)?;
            }
            // A `mutable self` native changed its receiver in place: it
            // goes back to the caller in `base + 1`, as from a Skate
            // function.
            let reach = if f.mutable_self { base + 2 } else { base + 1 };
            if self.regs.len() < reach {
                self.regs.resize(reach, Value::Null);
            }
            if f.mutable_self {
                self.regs[base + 1] = std::mem::take(&mut self.regs[base]);
            }
            self.regs[base] = result;
            return Ok(());
        }
        if f.not_compiled {
            return Err(Trap::new(
                TrapKind::Unreachable,
                format!("`{}` uses something the compiler can't run yet", f.name),
            ));
        }
        if self.frames.len() >= self.limits.max_frames {
            return Err(Trap::new(
                TrapKind::StackOverflow,
                format!("calls are nested more than {} deep", self.limits.max_frames),
            ));
        }
        let end = base + usize::from(f.frame_size);
        // Registers above the arguments start empty.
        let clear_to = end.min(self.regs.len());
        for reg in &mut self.regs[(base + count).min(clear_to)..clear_to] {
            *reg = Value::Null;
        }
        if self.regs.len() < end {
            self.regs.resize(end, Value::Null);
        }
        self.frames.push(Frame {
            function,
            pc: 0,
            base,
            end: self.regs.len(),
            closure,
            ret,
        });
        Ok(())
    }

    /// Pops the current frame with its result; the value when it was the
    /// frame `run` was called for.
    fn leave(&mut self, value: Value) -> Result<Option<Value>, Trap> {
        if self.limits.checked {
            // Before the frame goes, so a trap's stack has it.
            let frame = self.frames.last().expect("a frame to return from");
            let f = &self.code.functions[frame.function as usize];
            let final_self = f.mutable_self.then(|| &self.regs[frame.base]);
            self.check_result(frame.function, &value, final_self)?;
        }
        let frame = self.frames.pop().expect("a frame to return from");
        let f = &self.code.functions[frame.function as usize];
        let final_self = f
            .mutable_self
            .then(|| std::mem::take(&mut self.regs[frame.base]));
        match frame.ret {
            Ret::Exit => {
                self.regs.truncate(frame.base);
                Ok(Some(value))
            }
            Ret::Window => {
                self.truncate_to_caller();
                self.regs[frame.base] = value;
                if let Some(final_self) = final_self {
                    self.regs[frame.base + 1] = final_self;
                }
                Ok(None)
            }
            Ret::Global { g, dest } => {
                self.truncate_to_caller();
                let value = self.finish_global(g, value)?;
                self.computing.pop();
                self.globals[g as usize] = Slot::Done(value.clone());
                self.regs[dest] = value;
                Ok(None)
            }
        }
    }

    fn truncate_to_caller(&mut self) {
        if let Some(caller) = self.frames.last() {
            self.regs.truncate(caller.end);
        }
    }

    // ---- checked runs ----

    /// A checked run's test of a call's arguments, in the window at
    /// `base` (`count` of them passed; any parameter past them is
    /// `null`), and of a closure's captures, against the callee's
    /// signature.
    fn check_arguments(
        &self,
        function: u32,
        base: usize,
        count: usize,
        captures: Option<&[Value]>,
    ) -> Result<(), Trap> {
        let f = &self.code.functions[function as usize];
        let null = Value::Null;
        for (at, ty) in f.signature.params.iter().enumerate() {
            let value = if at < count {
                self.regs.get(base + at).unwrap_or(&null)
            } else {
                &null
            };
            if !conform::fits(self.code, ty, value) {
                let what = format!("parameter `{}`", register_name(f, at));
                return Err(self.mistyped(&f.name, &what, ty, value));
            }
        }
        for (at, (ty, value)) in f
            .signature
            .captures
            .iter()
            .zip(captures.unwrap_or_default())
            .enumerate()
        {
            if !conform::fits(self.code, ty, value) {
                let what = format!(
                    "capture `{}`",
                    register_name(f, f.signature.params.len() + at)
                );
                return Err(self.mistyped(&f.name, &what, ty, value));
            }
        }
        Ok(())
    }

    /// A checked run's test of what a call returned, and of the final
    /// `self` a `mutable self` function gives back, against its
    /// signature.
    fn check_result(
        &self,
        function: u32,
        value: &Value,
        final_self: Option<&Value>,
    ) -> Result<(), Trap> {
        let f = &self.code.functions[function as usize];
        if !conform::fits(self.code, &f.signature.ret, value) {
            return Err(self.mistyped(&f.name, "result", &f.signature.ret, value));
        }
        if let (Some(value), Some(ty)) = (final_self, f.signature.params.first())
            && !conform::fits(self.code, ty, value)
        {
            return Err(self.mistyped(&f.name, "final `self`", ty, value));
        }
        Ok(())
    }

    /// A checked run's test of a call of one of the language's own
    /// natives, which has no function of its own: its arguments before
    /// the call (`result` `None`), or its result after.
    fn check_native(
        &self,
        native: usize,
        base: usize,
        count: usize,
        result: Option<&Value>,
    ) -> Result<(), Trap> {
        let entry = &self.code.natives[native];
        let signature = &entry.signature;
        if let Some(value) = result {
            if !conform::fits(self.code, &signature.ret, value) {
                return Err(self.mistyped(&entry.name, "result", &signature.ret, value));
            }
            return Ok(());
        }
        for (at, ty) in signature.params.iter().enumerate().take(count) {
            let value = &self.regs[base + at];
            if !conform::fits(self.code, ty, value) {
                let what = format!("argument {}", at + 1);
                return Err(self.mistyped(&entry.name, &what, ty, value));
            }
        }
        Ok(())
    }

    /// A checked run's trap: `what` of `function` held a value that
    /// isn't of its type in the signature.
    #[cold]
    #[inline(never)]
    fn mistyped(&self, function: &str, what: &str, ty: &TypeDesc, value: &Value) -> Trap {
        internal(&format!(
            "checked call: the {what} of `{function}` was {}, where its signature says `{}` \
             -- the checker promised one type and the VM got another",
            conform::describe_value(self.code, value),
            skate_bytecode::type_text(self.code, ty),
        ))
    }

    /// Runs until the frame at `depth` returns.
    fn run(&mut self, depth: usize) -> Result<Value, Trap> {
        match self.run_loop() {
            Ok(value) => Ok(value),
            Err(trap) => {
                let trap = self.traced(trap);
                // Drop the frames of this run.
                if let Some(frame) = self.frames.get(depth) {
                    let base = frame.base;
                    self.regs.truncate(base);
                }
                self.frames.truncate(depth);
                Err(trap)
            }
        }
    }

    /// The trap with the stack it happened in, if it has none yet.
    fn traced(&self, mut trap: Trap) -> Trap {
        if trap.stack.is_empty() {
            trap.stack = self
                .frames
                .iter()
                .rev()
                .map(|frame| self.location(frame.function, frame.pc.saturating_sub(1)))
                .collect();
        }
        trap
    }

    fn location(&self, function: u32, pc: usize) -> Location {
        let f = &self.code.functions[function as usize];
        let entry = f
            .source_map
            .iter()
            .take_while(|(at, _)| *at as usize <= pc)
            .last()
            .map(|(_, location)| location);
        match entry {
            Some(location) => self.located(location),
            None => Location {
                file: self.file_name(f.file),
                line: 0,
                column: 0,
                function: f.name.clone(),
            },
        }
    }

    /// A failure as a trap reports it, with what its error's `message`
    /// says (unless that traps too).
    #[cold]
    fn failure_report(&mut self, failure: &Failure) -> FailureReport {
        let error = &failure.error;
        let tag = match error {
            Value::Record(record) => Some(record.tag),
            _ => None,
        };
        let function = tag.and_then(|tag| {
            let message = self.code.errors.message?;
            let dispatch = &self.code.requirements[usize::from(message.0)];
            dispatch
                .table
                .iter()
                .find(|(t, _)| t.0 == tag)
                .map(|(_, f)| f.0)
        });
        let message = function
            .and_then(|f| self.call_with(f, vec![error.clone()], None).ok())
            .map(|value| text(&value).to_string());
        FailureReport {
            error_type: match tag {
                Some(tag) => self.code.layouts[usize::from(tag)].name.clone(),
                None => String::from("error"),
            },
            message,
            rendered: crate::render::render(self.code, error),
            trace: failure
                .trace
                .iter()
                .map(|&site| self.site_location(site))
                .collect(),
        }
    }

    fn site_location(&self, site: u32) -> Location {
        self.located(&self.code.sites[site as usize])
    }

    fn located(&self, location: &skate_bytecode::Location) -> Location {
        Location {
            file: self.file_name(location.file),
            line: location.line,
            column: location.column,
            function: location.function.clone(),
        }
    }

    fn file_name(&self, file: u32) -> String {
        self.code
            .files
            .get(file as usize)
            .cloned()
            .unwrap_or_default()
    }

    // ---- the loop ----

    fn run_loop(&mut self) -> Result<Value, Trap> {
        let code = self.code;
        loop {
            let frame = self.frames.last_mut().expect("a running frame");
            let f = &code.functions[frame.function as usize];
            let op = f.ops[frame.pc];
            frame.pc += 1;
            let base = frame.base;
            macro_rules! reg {
                ($r:expr) => {
                    self.regs[base + usize::from($r.0)]
                };
            }
            match op {
                Op::LoadNull { d } => reg!(d) = Value::Null,
                Op::LoadBool { d, value } => reg!(d) = Value::Bool(value),
                Op::LoadInt { d, value } => reg!(d) = Value::Int(i64::from(value)),
                Op::LoadConst { d, k } => {
                    let index = (f.consts.start + u32::from(k.0)) as usize;
                    reg!(d) = self.constant(index);
                }
                Op::LoadGlobal { d, g } => {
                    if let Some(value) = self.global(g.0, base + usize::from(d.0))? {
                        reg!(d) = value;
                    }
                }
                Op::Copy { d, a } => reg!(d) = reg!(a).clone(),
                Op::Move { d, a } => reg!(d) = std::mem::take(&mut reg!(a)),
                Op::GetCapture { d, c } => {
                    let value = self
                        .frames
                        .last()
                        .and_then(|frame| frame.closure.as_ref())
                        .map(|closure| closure.captures[usize::from(c.0)].clone());
                    reg!(d) = value.unwrap_or_default();
                }

                Op::AddS64 { d, a, b } => reg!(d) = s64(&reg!(a), &reg!(b), Arith::Add)?,
                Op::SubS64 { d, a, b } => reg!(d) = s64(&reg!(a), &reg!(b), Arith::Sub)?,
                Op::MulS64 { d, a, b } => reg!(d) = s64(&reg!(a), &reg!(b), Arith::Mul)?,
                Op::RemS64 { d, a, b } => reg!(d) = s64(&reg!(a), &reg!(b), Arith::Rem)?,
                Op::DivS64 { d, a, b } => reg!(d) = s64(&reg!(a), &reg!(b), Arith::Div)?,
                Op::NegS64 { d, a } => reg!(d) = s64(&Value::Int(0), &reg!(a), Arith::Neg)?,
                Op::AddF64 { d, a, b } => reg!(d) = Value::Float(float(&reg!(a)) + float(&reg!(b))),
                Op::SubF64 { d, a, b } => reg!(d) = Value::Float(float(&reg!(a)) - float(&reg!(b))),
                Op::MulF64 { d, a, b } => reg!(d) = Value::Float(float(&reg!(a)) * float(&reg!(b))),
                Op::DivF64 { d, a, b } => {
                    reg!(d) = sized(&reg!(a), &reg!(b), Width::F64, Arith::Div)?
                }
                Op::RemF64 { d, a, b } => {
                    reg!(d) = sized(&reg!(a), &reg!(b), Width::F64, Arith::Rem)?
                }
                Op::NegF64 { d, a } => reg!(d) = Value::Float(-float(&reg!(a))),
                Op::AddDec { d, a, b } => reg!(d) = dec(&reg!(a), &reg!(b), Arith::Add)?,
                Op::SubDec { d, a, b } => reg!(d) = dec(&reg!(a), &reg!(b), Arith::Sub)?,
                Op::MulDec { d, a, b } => reg!(d) = dec(&reg!(a), &reg!(b), Arith::Mul)?,
                Op::DivDec { d, a, b } => reg!(d) = dec(&reg!(a), &reg!(b), Arith::Div)?,
                Op::RemDec { d, a, b } => reg!(d) = dec(&reg!(a), &reg!(b), Arith::Rem)?,
                Op::NegDec { d, a } => {
                    reg!(d) = Value::Decimal(Dec::from_decimal(-decimal(&reg!(a))))
                }
                Op::AddW { d, a, b, w } => reg!(d) = sized(&reg!(a), &reg!(b), w, Arith::Add)?,
                Op::SubW { d, a, b, w } => reg!(d) = sized(&reg!(a), &reg!(b), w, Arith::Sub)?,
                Op::MulW { d, a, b, w } => reg!(d) = sized(&reg!(a), &reg!(b), w, Arith::Mul)?,
                Op::DivW { d, a, b, w } => reg!(d) = sized(&reg!(a), &reg!(b), w, Arith::Div)?,
                Op::RemW { d, a, b, w } => reg!(d) = sized(&reg!(a), &reg!(b), w, Arith::Rem)?,
                Op::NegW { d, a, w } => reg!(d) = sized(&Value::Int(0), &reg!(a), w, Arith::Neg)?,
                Op::Convert { d, a, from, to } => {
                    reg!(d) = match convert(&reg!(a), from, to) {
                        Some(value) => value,
                        None => self.out_of_range(&reg!(a), to),
                    };
                }

                Op::CmpS64 { d, a, b, op } => {
                    reg!(d) = Value::Bool(ordered(op, int(&reg!(a)).cmp(&int(&reg!(b)))))
                }
                Op::CmpF64 { d, a, b, op } => {
                    let (x, y) = (float(&reg!(a)), float(&reg!(b)));
                    reg!(d) = Value::Bool(match op {
                        CmpOp::Lt => x < y,
                        CmpOp::Le => x <= y,
                        CmpOp::Gt => x > y,
                        CmpOp::Ge => x >= y,
                    });
                }
                Op::CmpDec { d, a, b, op } => {
                    reg!(d) = Value::Bool(ordered(op, decimal(&reg!(a)).cmp(&decimal(&reg!(b)))))
                }
                Op::CmpStr { d, a, b, op } => {
                    reg!(d) = Value::Bool(ordered(op, text(&reg!(a)).cmp(text(&reg!(b)))))
                }
                Op::LtW { d, a, b, w } => {
                    reg!(d) = Value::Bool(compare_sized(&reg!(a), &reg!(b), w, CmpOp::Lt))
                }
                Op::LeW { d, a, b, w } => {
                    reg!(d) = Value::Bool(compare_sized(&reg!(a), &reg!(b), w, CmpOp::Le))
                }
                Op::GtW { d, a, b, w } => {
                    reg!(d) = Value::Bool(compare_sized(&reg!(a), &reg!(b), w, CmpOp::Gt))
                }
                Op::GeW { d, a, b, w } => {
                    reg!(d) = Value::Bool(compare_sized(&reg!(a), &reg!(b), w, CmpOp::Ge))
                }
                Op::Eq { d, a, b } | Op::Ne { d, a, b } => {
                    let same = equal(&reg!(a), &reg!(b));
                    // A comparison stopped too deep answers `false`.
                    if !same {
                        check_comparison()?;
                    }
                    reg!(d) = Value::Bool(same == matches!(op, Op::Eq { .. }));
                }
                Op::ConcatStr { d, a, b } => {
                    let joined = format!("{}{}", text(&reg!(a)), text(&reg!(b)));
                    reg!(d) = Value::str(joined);
                    self.check_memory()?;
                }
                Op::ConcatBytes { d, a, b } => {
                    let mut joined = bytes(&reg!(a)).to_vec();
                    joined.extend_from_slice(bytes(&reg!(b)));
                    reg!(d) = Value::bytes(joined);
                    self.check_memory()?;
                }

                Op::Jump { off } => self.jump(off.0)?,
                Op::JumpIfFalse { r, off } => {
                    if !truth(&reg!(r)) {
                        self.jump(off.0)?;
                    }
                }
                Op::JumpIfTrue { r, off } => {
                    if truth(&reg!(r)) {
                        self.jump(off.0)?;
                    }
                }
                Op::Return { r } => {
                    let value = std::mem::take(&mut reg!(r));
                    if let Some(value) = self.leave(value)? {
                        return Ok(value);
                    }
                }
                Op::ReturnNull {} => {
                    if let Some(value) = self.leave(Value::Null)? {
                        return Ok(value);
                    }
                }
                Op::Unreachable {} => {
                    return Err(Trap::new(
                        TrapKind::Unreachable,
                        "reached code that should never run (a compiler bug)",
                    ));
                }

                Op::MakeRecord { d, t, base: window } => {
                    let count = code.layouts[usize::from(t.0)].fields.len();
                    let fields = self.take_window(base, window, count);
                    reg!(d) = Value::record(t.0, fields);
                }
                Op::GetField { d, a, f: field, h } => {
                    let value = match &reg!(a) {
                        Value::Record(record) => {
                            let index = self.field_index(record.tag, field.0, h.0);
                            record.fields[index].clone()
                        }
                        _ => return Err(internal("a field read from a value that isn't a record")),
                    };
                    reg!(d) = value;
                }
                Op::SetField { a, f: field, h, v } => {
                    let value = std::mem::take(&mut reg!(v));
                    let tag = record_tag(&reg!(a))?;
                    let index = self.field_index(tag, field.0, h.0);
                    if let Value::Record(record) = &mut reg!(a) {
                        heap::edit(record).fields[index] = value;
                    }
                }
                Op::TakeField { d, a, f: field, h } => {
                    let tag = record_tag(&reg!(a))?;
                    let index = self.field_index(tag, field.0, h.0);
                    let value = match &mut reg!(a) {
                        Value::Record(record) => {
                            std::mem::take(&mut heap::edit(record).fields[index])
                        }
                        _ => Value::Null,
                    };
                    reg!(d) = value;
                }
                Op::IsTag { d, a, t } => {
                    let is = match &reg!(a) {
                        Value::Record(record) => {
                            code.layouts[usize::from(record.tag)].ancestors.contains(&t)
                        }
                        // A configured service (`Database`, `HttpClient`)
                        // has no tag, only its type's name.
                        Value::Resource(resource) => code
                            .layouts
                            .get(usize::from(t.0))
                            .is_some_and(|layout| layout.name == resource.kind),
                        _ => false,
                    };
                    reg!(d) = Value::Bool(is);
                }
                Op::IsNull { d, a } => reg!(d) = Value::Bool(matches!(reg!(a), Value::Null)),
                Op::IsNotNull { d, a } => {
                    reg!(d) = Value::Bool(!matches!(reg!(a), Value::Null));
                }
                Op::IsKind { d, a, kind } => reg!(d) = Value::Bool(is_kind(&reg!(a), kind)),

                Op::MakeArray {
                    d,
                    base: window,
                    count,
                } => {
                    let items = self.take_window(base, window, usize::from(count.0));
                    reg!(d) = Value::array(items);
                }
                Op::ArrayLen { d, a } => {
                    let len = match &reg!(a) {
                        Value::Array(items) => items.len(),
                        _ => 0,
                    };
                    reg!(d) = Value::Int(len as i64);
                }
                Op::ArrayElement { d, a, i } => {
                    let index = int(&reg!(i));
                    let value = match &reg!(a) {
                        Value::Array(items) => usize::try_from(index)
                            .ok()
                            .and_then(|i| items.get(i).cloned()),
                        _ => None,
                    };
                    reg!(d) = value.ok_or_else(|| {
                        Trap::new(
                            TrapKind::IndexOutOfRange,
                            format!("index {index} is out of range"),
                        )
                    })?;
                }
                Op::IndexGet { d, a, k } => {
                    let found = match &reg!(a) {
                        Value::Array(items) => usize::try_from(int(&reg!(k)))
                            .ok()
                            .and_then(|i| items.get(i).cloned()),
                        Value::Map(map) => map.get(&Key(reg!(k).clone())).cloned(),
                        Value::Bytes(data) => usize::try_from(int(&reg!(k)))
                            .ok()
                            .and_then(|i| data.get(i).map(|&b| Value::Int(b.into()))),
                        _ => None,
                    };
                    if found.is_none() {
                        check_comparison()?;
                    }
                    reg!(d) = match found {
                        Some(value) => Value::ok(value),
                        None => self.absent(&reg!(a), &reg!(k)),
                    };
                }
                Op::IndexSet { a, k, v } => {
                    let value = std::mem::take(&mut reg!(v));
                    let key = reg!(k).clone();
                    set_index(&mut reg!(a), key, value)?;
                    check_comparison()?;
                }
                Op::IndexTake { d, a, k } => {
                    let key = reg!(k).clone();
                    let value = match &mut reg!(a) {
                        Value::Array(items) => usize::try_from(int(&key))
                            .ok()
                            .and_then(|i| heap::edit(items).get_mut(i).map(std::mem::take)),
                        Value::Map(map) => heap::edit(map).get_mut(&Key(key)).map(std::mem::take),
                        _ => None,
                    };
                    if value.is_none() {
                        check_comparison()?;
                    }
                    reg!(d) = value.ok_or_else(|| {
                        Trap::new(
                            TrapKind::SetFailed,
                            "there's no entry to update at this key",
                        )
                    })?;
                }

                Op::MakeClosure {
                    base: window,
                    f: function,
                } => {
                    let count = usize::from(code.functions[function.0 as usize].captures);
                    let start = base + usize::from(window.0) + 1;
                    let captures = self.regs[start..start + count]
                        .iter_mut()
                        .map(std::mem::take)
                        .collect();
                    reg!(window) = Value::closure(function.0, captures);
                }
                Op::Call {
                    base: window,
                    f: function,
                } => {
                    let count = usize::from(code.functions[function.0 as usize].params);
                    self.enter(
                        function.0,
                        base + usize::from(window.0),
                        count,
                        None,
                        Ret::Window,
                    )?;
                }
                Op::CallNative {
                    base: window,
                    n,
                    count,
                } => {
                    let Some(native) = self.natives[usize::from(n.0)] else {
                        return Err(Trap::new(
                            TrapKind::MissingNative,
                            format!(
                                "`{}` isn't available yet",
                                code.natives[usize::from(n.0)].name
                            ),
                        ));
                    };
                    let at = base + usize::from(window.0);
                    let count = usize::from(count.0);
                    if self.limits.checked {
                        self.check_native(usize::from(n.0), at, count, None)?;
                    }
                    let result = native(self, Args { base: at, count })?;
                    self.check_memory()?;
                    if self.limits.checked {
                        self.check_native(usize::from(n.0), at, count, Some(&result))?;
                    }
                    self.regs[at] = result;
                }
                Op::CallClosure {
                    c,
                    base: window,
                    count,
                } => {
                    let Value::Closure(closure) = reg!(c).clone() else {
                        return Err(internal("called a value that isn't a function"));
                    };
                    self.enter(
                        closure.function,
                        base + usize::from(window.0),
                        usize::from(count.0),
                        Some(closure),
                        Ret::Window,
                    )?;
                }
                Op::CallRequired {
                    base: window,
                    req,
                    count,
                } => {
                    let tag = record_tag(&reg!(window))?;
                    let function = code.requirements[usize::from(req.0)]
                        .table
                        .iter()
                        .find(|(t, _)| t.0 == tag)
                        .map(|(_, f)| f.0)
                        .ok_or_else(|| {
                            internal("no function provides this requirement for the value's type")
                        })?;
                    self.enter(
                        function,
                        base + usize::from(window.0),
                        usize::from(count.0),
                        None,
                        Ret::Window,
                    )?;
                }
                Op::CallHook {
                    base: window,
                    hook,
                    count,
                } => {
                    let at = base + usize::from(window.0);
                    let table = &code.hooks[usize::from(hook.0)];
                    let tag = match &self.regs[at] {
                        Value::Record(record) => Some(record.tag),
                        _ => None,
                    };
                    match tag {
                        Some(tag) => {
                            let ancestors = &code.layouts[usize::from(tag)].ancestors;
                            let function = ancestors
                                .iter()
                                .find_map(|a| {
                                    table.table.iter().find(|(t, _)| t == a).map(|(_, f)| f.0)
                                })
                                .ok_or_else(|| internal("no hook for the value's type"))?;
                            self.enter(function, at, usize::from(count.0), None, Ret::Window)?;
                        }
                        None => {
                            let args: Vec<Value> =
                                self.regs[at..at + usize::from(count.0)].to_vec();
                            self.regs[at] = builtin_hook(&table.name, &args)?;
                        }
                    }
                }

                Op::ToText { d, a, w } => {
                    reg!(d) = to_text(&reg!(a), w);
                    self.check_memory()?;
                }
                Op::TemplateNew { d } => reg!(d) = Value::template(Template::default()),
                Op::TemplateText { d, k } => {
                    let text = self.constant((f.consts.start + u32::from(k.0)) as usize);
                    template_add(&mut reg!(d), text.as_str(), None);
                }
                Op::TemplateSlot { d, k, s } => {
                    let name = self.constant((f.consts.start + u32::from(k.0)) as usize);
                    template_add(&mut reg!(d), name.as_str(), Some(s));
                }
                Op::TemplateAppend { d, a } => {
                    let part = reg!(a).clone();
                    template_append(&mut reg!(d), &part);
                    self.check_memory()?;
                }
                Op::TemplateSelect { d, k } => {
                    let index = (f.consts.start + u32::from(k.0)) as usize;
                    template_select(&mut reg!(d), &self.code.constants[index]);
                    self.check_memory()?;
                }
                Op::TemplateVariant { d, k, a } => {
                    let index = (f.consts.start + u32::from(k.0)) as usize;
                    let pattern = reg!(a).clone();
                    template_variant(&mut reg!(d), &self.code.constants[index], &pattern);
                    self.check_memory()?;
                }
                Op::TemplateFormat { d, k, s } => {
                    let index = (f.consts.start + u32::from(k.0)) as usize;
                    template_format(&mut reg!(d), &self.code.constants[index], s);
                }
                Op::TemplateWrap { d, k, a } => {
                    let name = self.constant((f.consts.start + u32::from(k.0)) as usize);
                    let content = reg!(a).clone();
                    template_wrap(&mut reg!(d), name.as_str(), &content);
                    self.check_memory()?;
                }
                Op::TemplateFill { t, k, v } | Op::TemplateFillMarkup { t, k, v } => {
                    let name = self.constant((f.consts.start + u32::from(k.0)) as usize);
                    let value = reg!(v).clone();
                    let markup = matches!(op, Op::TemplateFillMarkup { .. });
                    let blocked =
                        template_fill(self.code, &mut reg!(t), name.as_str(), &value, markup)?;
                    for (slot, value) in blocked {
                        self.blocked_url(slot, value);
                    }
                    self.check_memory()?;
                }
                Op::SqlNew { d } => reg!(d) = Value::sql(Query::default()),
                Op::SqlText { d, k } | Op::SqlSlot { d, k } => {
                    let text = self.constant((f.consts.start + u32::from(k.0)) as usize);
                    let slot = matches!(op, Op::SqlSlot { .. });
                    sql_add(&mut reg!(d), text.as_str(), slot);
                }
                Op::SqlBind { d, a, t } => {
                    let ty = self.constant_type((f.consts.start + u32::from(t.0)) as usize);
                    let value = reg!(a).clone();
                    sql_bind(&mut reg!(d), value, ty);
                    self.check_memory()?;
                }
                Op::SqlAppend { d, a } => {
                    let part = reg!(a).clone();
                    sql_append(&mut reg!(d), part);
                    self.check_memory()?;
                }
                Op::SqlFill { t, k, v } => {
                    let (name, ty) = self.constant_fill((f.consts.start + u32::from(k.0)) as usize);
                    let value = reg!(v).clone();
                    sql_fill(&mut reg!(t), &name, &value, &ty);
                    self.check_memory()?;
                }
                Op::SqlIdentifier { d, a } | Op::SqlDirection { d, a } => {
                    let part = reg!(a).clone();
                    sql_add_word(
                        &mut reg!(d),
                        part.as_str(),
                        matches!(op, Op::SqlDirection { .. }),
                    );
                    self.check_memory()?;
                }
                Op::Escape { d, a, s } => {
                    let (escaped, blocked) = escape(self.code, &reg!(a), s);
                    reg!(d) = escaped;
                    if let Some(value) = blocked {
                        self.blocked_url(s, value);
                    }
                    self.check_memory()?;
                }
                Op::TemplateFinish { d, a } => reg!(d) = template_finish(&reg!(a))?,
                Op::MakeOk { d, a } => reg!(d) = Value::ok(reg!(a).clone()),
                Op::MakeFailure { d, a, site } => {
                    let error = reg!(a).clone();
                    reg!(d) = Value::failure(error, vec![f.sites.start + u32::from(site.0)]);
                }
                Op::IsFailure { d, a } => {
                    reg!(d) = Value::Bool(matches!(reg!(a), Value::Failure(_)))
                }
                Op::UnwrapOk { d, a } => reg!(d) = unwrap_success(reg!(a).clone())?,
                Op::UnwrapFailure { d, a } => {
                    let error = match &reg!(a) {
                        Value::Failure(failure) => failure.error.clone(),
                        _ => return Err(internal("unwrapped the error of a successful result")),
                    };
                    reg!(d) = error;
                }
                Op::AppendTrace { r, site } => {
                    if let Value::Failure(failure) = &mut reg!(r) {
                        heap::edit(failure)
                            .trace
                            .push(f.sites.start + u32::from(site.0));
                    }
                }
                Op::ContinueTrace { r, from } => {
                    if let (Value::Failure(handled), Value::Failure(_)) = (&reg!(from), &reg!(r)) {
                        let earlier = handled.trace.clone();
                        if let Value::Failure(failure) = &mut reg!(r) {
                            heap::edit(failure).trace.splice(0..0, earlier);
                        }
                    }
                }
                Op::Panic { r } => {
                    return Err(Trap::new(TrapKind::Panic, text(&reg!(r)).to_string()));
                }
                Op::PanicWithCause { r, c } => {
                    let mut trap = Trap::new(TrapKind::Panic, text(&reg!(r)).to_string());
                    if let Value::Failure(failure) = reg!(c).clone() {
                        trap.failure = Some(Box::new(self.failure_report(&failure)));
                    }
                    return Err(trap);
                }
            }
        }
    }

    fn jump(&mut self, off: i32) -> Result<(), Trap> {
        // A loop goes back. (Before jumping, so a trap is located at the
        // jump.)
        if off < 0 {
            self.tick()?;
        }
        let frame = self.frames.last_mut().expect("a running frame");
        frame.pc = (frame.pc as i64 + i64::from(off)) as usize;
        Ok(())
    }

    fn take_window(&mut self, base: usize, window: Reg, count: usize) -> Vec<Value> {
        let start = base + usize::from(window.0);
        self.regs[start..start + count]
            .iter_mut()
            .map(std::mem::take)
            .collect()
    }

    fn field_index(&self, tag: u16, field: u16, hint: u8) -> usize {
        let fields = &self.code.layouts[usize::from(tag)].fields;
        let hint = usize::from(hint);
        if fields.get(hint).is_some_and(|f| f.0 == field) {
            return hint;
        }
        cold_field_index(fields, field)
    }

    fn constant(&mut self, index: usize) -> Value {
        if let Some(value) = &self.constants[index] {
            return value.clone();
        }
        let value = match &self.code.constants[index] {
            Constant::Int(i) => Value::Int(*i),
            Constant::Float(f) => Value::Float(*f),
            Constant::Decimal(bits) => Value::Decimal(Dec::from_bits(*bits)),
            Constant::Str(s) => Value::str(s.clone()),
            Constant::Type(ty) => Value::Type(Rc::new(ty.clone())),
            Constant::Fill { .. }
            | Constant::Selection { .. }
            | Constant::Keys(_)
            | Constant::Format { .. } => {
                // Only `SqlFill`, `TemplateSelect` and `TemplateVariant`
                // name these, and they read the constant themselves:
                // nothing loads one into a register.
                debug_assert!(false, "an instruction's constant read as a value");
                Value::Null
            }
            Constant::Embedded(i) => {
                // The verifier checked the index.
                let file = &self.code.embedded[*i as usize];
                let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                self.std_record(
                    "EmbeddedFileData",
                    &[
                        ("storedPath", Value::str(file.path.clone())),
                        ("storedName", Value::str(name.to_string())),
                        ("storedContents", Value::bytes(file.contents.clone())),
                        ("storedHash", Value::bytes(file.hash.to_vec())),
                    ],
                )
            }
        };
        self.constants[index] = Some(value.clone());
        value
    }

    /// The type a `SqlBind` names.
    fn constant_type(&self, index: usize) -> TypeDesc {
        match &self.code.constants[index] {
            Constant::Type(ty) => ty.clone(),
            _ => TypeDesc::Null,
        }
    }

    /// The placeholder name and type a `SqlFill` names.
    fn constant_fill(&self, index: usize) -> (String, TypeDesc) {
        match &self.code.constants[index] {
            Constant::Fill { name, ty } => (name.clone(), ty.clone()),
            _ => (String::new(), TypeDesc::Null),
        }
    }

    /// A top-level constant: its value, or `None` when it has to be
    /// computed first (its initialiser's frame is pushed and will write
    /// `dest`).
    fn global(&mut self, g: u32, dest: usize) -> Result<Option<Value>, Trap> {
        match &self.globals[g as usize] {
            Slot::Done(value) => Ok(Some(value.clone())),
            Slot::Frozen(frozen) => {
                let value = frozen::thawed(self.program, g, frozen);
                self.globals[g as usize] = Slot::Done(value.clone());
                Ok(Some(value))
            }
            Slot::Computing => {
                let start = self.computing.iter().position(|&c| c == g).unwrap_or(0);
                let mut constants: Vec<String> = self.computing[start..]
                    .iter()
                    .map(|&c| self.code.globals[c as usize].name.clone())
                    .collect();
                constants.push(self.code.globals[g as usize].name.clone());
                let message = format!(
                    "the top-level constants {} depend on each other, so none can be computed first",
                    constants
                        .iter()
                        .map(|c| format!("`{c}`"))
                        .collect::<Vec<_>>()
                        .join(" → ")
                );
                Err(Trap::new(TrapKind::LoadCycle { constants }, message))
            }
            Slot::NotComputed => {
                self.globals[g as usize] = Slot::Computing;
                self.computing.push(g);
                let init = self.code.globals[g as usize].init.0;
                let base = self.regs.len();
                self.enter(init, base, 0, None, Ret::Global { g, dest })?;
                Ok(None)
            }
        }
    }

    /// The failure of `@get` on a missing key or index.
    fn absent(&self, collection: &Value, key: &Value) -> Value {
        let errors = self.code.errors;
        let error = match collection {
            Value::Array(items) => self.error_record(
                errors.index_out_of_range,
                &[
                    ("index", key.clone()),
                    ("length", Value::Int(items.len() as i64)),
                ],
            ),
            Value::Bytes(data) => self.error_record(
                errors.index_out_of_range,
                &[
                    ("index", key.clone()),
                    ("length", Value::Int(data.len() as i64)),
                ],
            ),
            _ => {
                let shown = match key {
                    Value::Str(text) => text.to_string(),
                    other => crate::render::render(self.code, other),
                };
                self.error_record(errors.missing_key, &[("key", Value::str(shown))])
            }
        };
        Value::failure(error, Vec::new())
    }

    fn out_of_range(&self, value: &Value, to: Width) -> Value {
        let error = self.error_record(
            self.code.errors.out_of_range,
            &[
                ("value", Value::str(crate::render::render(self.code, value))),
                ("target", Value::str(to.name())),
            ],
        );
        Value::failure(error, Vec::new())
    }

    /// A record of a standard error type, its fields by name.
    fn error_record(&self, tag: Option<skate_bytecode::Tag>, values: &[(&str, Value)]) -> Value {
        let Some(tag) = tag else {
            return Value::Null;
        };
        let layout = &self.code.layouts[usize::from(tag.0)];
        let fields = layout
            .fields
            .iter()
            .map(|f| {
                let name = &self.code.fields[usize::from(f.0)];
                values
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            })
            .collect();
        Value::record(tag.0, fields)
    }
}

#[cold]
fn cold_field_index(fields: &[skate_bytecode::FieldId], field: u16) -> usize {
    fields.iter().position(|f| f.0 == field).unwrap_or(0)
}

// Templates' instructions, out of the loop: their locals would otherwise
// grow `run_loop`'s frame, which natives calling back into Skate nest.

#[inline(never)]
fn to_text(value: &Value, w: Width) -> Value {
    Value::str(crate::render::text(value, w))
}

#[inline(never)]
fn template_add(target: &mut Value, text: &str, placeholder: Option<SlotId>) {
    if let Value::Template(template) = target {
        let mut template = heap::edit(template);
        match placeholder {
            Some(slot) => template
                .pieces
                .push(Piece::Placeholder(text.to_string(), slot)),
            None => template.push_text(text),
        }
    }
}

#[inline(never)]
fn template_append(target: &mut Value, part: &Value) {
    let Value::Template(template) = target else {
        return;
    };
    let mut template = heap::edit(template);
    match part {
        Value::Template(other) => {
            for piece in &other.pieces {
                match piece {
                    Piece::Text(text) => template.push_text(text),
                    placeholder => template.pieces.push(placeholder.clone()),
                }
            }
        }
        other => template.push_text(other.as_str()),
    }
}

/// Adds a selection with no variants yet, its selectors each waiting for
/// their placeholder's value.
#[inline(never)]
fn template_select(target: &mut Value, constant: &Constant) {
    let (Value::Template(template), Constant::Selection { locale, selectors }) = (target, constant)
    else {
        return;
    };
    let selectors = selectors
        .iter()
        .map(|(name, plural)| Selector {
            plural: *plural,
            value: Template {
                pieces: vec![Piece::Placeholder(name.clone(), SlotId::NONE)],
            },
        })
        .collect();
    heap::edit(template)
        .pieces
        .push(Piece::Select(Box::new(Selection {
            locale: locale.clone(),
            selectors,
            variants: Vec::new(),
        })));
}

/// Adds a translated message's placeholder.
#[inline(never)]
fn template_format(target: &mut Value, constant: &Constant, slot: SlotId) {
    let (
        Value::Template(template),
        Constant::Format {
            name,
            locale,
            number,
        },
    ) = (target, constant)
    else {
        return;
    };
    heap::edit(template)
        .pieces
        .push(Piece::Format(Box::new(Format {
            name: name.clone(),
            slot,
            locale: locale.clone(),
            number: *number,
        })));
}

/// Adds a translated message's markup around `content`: a template, or
/// text with no placeholders.
#[inline(never)]
fn template_wrap(target: &mut Value, name: &str, content: &Value) {
    let Value::Template(template) = target else {
        return;
    };
    let content = match content {
        Value::Template(other) => (***other).clone(),
        text => {
            let mut only = Template::default();
            only.push_text(text.as_str());
            only
        }
    };
    heap::edit(template).pieces.push(Piece::Wrap(Box::new(Wrap {
        name: name.to_string(),
        content,
    })));
}

/// Adds a variant to the last selection: its keys, and its text (a
/// `string`, or a template).
#[inline(never)]
fn template_variant(target: &mut Value, constant: &Constant, pattern: &Value) {
    let (Value::Template(template), Constant::Keys(keys)) = (target, constant) else {
        return;
    };
    let pattern = match pattern {
        Value::Template(other) => (***other).clone(),
        text => {
            let mut only = Template::default();
            only.push_text(text.as_str());
            only
        }
    };
    let mut template = heap::edit(template);
    if let Some(Piece::Select(selection)) = template.pieces.last_mut() {
        selection.variants.push(Variant {
            keys: keys.clone(),
            pattern,
        });
    }
}

// SQL queries' instructions, out of the loop for the same reason.

#[inline(never)]
fn sql_add(target: &mut Value, text: &str, placeholder: bool) {
    if let Value::Sql(query) = target {
        let mut query = heap::edit(query);
        if placeholder {
            query.pieces.push(SqlPiece::Placeholder(text.to_string()));
        } else {
            query.push_text(text);
        }
    }
}

#[inline(never)]
fn sql_bind(target: &mut Value, value: Value, ty: TypeDesc) {
    if let Value::Sql(query) = target {
        heap::edit(query).pieces.push(SqlPiece::Bind(value, ty));
    }
}

/// Another query inserted: its text, values and placeholders.
#[inline(never)]
fn sql_append(target: &mut Value, part: Value) {
    if let (Value::Sql(query), Value::Sql(other)) = (&mut *target, &part) {
        heap::edit(query).append(other);
    }
}

#[inline(never)]
fn sql_fill(target: &mut Value, name: &str, value: &Value, ty: &TypeDesc) {
    if let Value::Sql(query) = target {
        heap::edit(query).fill(name, value, ty);
    }
}

/// An identifier, quoted, or a sort direction.
#[inline(never)]
fn sql_add_word(target: &mut Value, text: &str, direction: bool) {
    let Value::Sql(query) = target else {
        return;
    };
    let mut query = heap::edit(query);
    if !direction {
        query.push_text(&format!("\"{}\"", text.replace('"', "\"\"")));
    } else if text.eq_ignore_ascii_case("asc") || text.eq_ignore_ascii_case("desc") {
        query.push_text(&text.to_ascii_uppercase());
    } else {
        let shown: String = text.chars().take(64).collect();
        query.pieces.push(SqlPiece::Invalid(format!(
            "{shown:?} isn't a sort direction: only `ASC` and `DESC` can follow an `ORDER BY` item"
        )));
    }
}

/// Fills a template's placeholders; returns the URLs it blocked, by
/// slot.
#[inline(never)]
fn template_fill(
    code: &Code,
    target: &mut Value,
    name: &str,
    value: &Value,
    markup: bool,
) -> Result<Vec<(SlotId, String)>, Trap> {
    let mut blocked = Vec::new();
    if let Value::Template(template) = target {
        // A template of the same language: its parts, placeholders and
        // all, as an interpolation puts them in. Put in a selector still
        // waiting for a value, it nests, and a loop could nest it without
        // end.
        if markup && let Value::Template(other) = value {
            let mut template = heap::edit(template);
            template.splice(name, other);
            if template.measure_depth() > depth::MAX_DEPTH {
                return Err(depth::stop_template());
            }
            return Ok(blocked);
        }
        heap::edit(template).fill(name, |slot, shown, out| {
            if markup || slot == SlotId::NONE {
                out.push_str(shown.unwrap_or(value.as_str()));
                return;
            }
            let written = match shown {
                Some(text) => write_slot(code, slot, &Value::str(text), out),
                None => write_slot(code, slot, value, out),
            };
            if let Some(value) = written {
                blocked.push((slot, value));
            }
        });
    }
    Ok(blocked)
}

/// A value written in an HTML template's slot, escaped for it, and the
/// start of the value if it was a blocked URL.
#[inline(never)]
fn escape(code: &Code, value: &Value, slot: SlotId) -> (Value, Option<String>) {
    let mut out = String::new();
    let blocked = write_slot(code, slot, value, &mut out);
    (Value::str(out), blocked)
}

/// Writes a value in a slot. A blocked URL is written as
/// `about:invalid#blocked`; its first 64 characters come back.
fn write_slot(code: &Code, slot: SlotId, value: &Value, out: &mut String) -> Option<String> {
    let fill = match value {
        Value::Bool(value) => Fill::Bool(*value),
        Value::Null => Fill::Null,
        other => Fill::Text(other.as_str()),
    };
    let allowed = code.slots[usize::from(slot.0)].write(fill, out);
    (!allowed).then(|| value.as_str().chars().take(64).collect())
}

#[inline(never)]
fn template_finish(value: &Value) -> Result<Value, Trap> {
    let text = match value {
        Value::Template(template) => template.finish(),
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    };
    text.map(Value::str)
        .ok_or_else(|| internal("a template rendered with a placeholder left open"))
}

/// `UnwrapOk`: the success value of a `Result`. A success is stored
/// bare unless it's a `Result` itself, so any value but a failure is
/// one; a failure here means the checker let a failed result through.
fn unwrap_success(value: Value) -> Result<Value, Trap> {
    match value {
        Value::Failure(_) => Err(internal("unwrapped the value of a failed result")),
        success => Ok(success.unwrap_ok()),
    }
}

/// A register's name in a function, for a message: the local's, or its
/// number where it holds none.
fn register_name(function: &skate_bytecode::Function, at: usize) -> String {
    match function.register_names.get(at) {
        Some(name) if !name.is_empty() => name.clone(),
        _ => format!("#{}", at + 1),
    }
}

#[cold]
fn internal(message: &str) -> Trap {
    Trap::new(TrapKind::Unreachable, format!("{message} (a compiler bug)"))
}

/// A size as a person would say it: `512 bytes`, `64 KB`, `1.5 MB`.
fn bytes_text(bytes: usize) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if size.fract() == 0.0 {
        format!("{size} {}", UNITS[unit])
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

/// A duration as a person would say it: `250 ms`, `30 s`, `1.5 s`.
fn duration_text(time: Duration) -> String {
    let ms = time.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{:.1} s", time.as_secs_f64())
    }
}

/// An arithmetic result that doesn't fit its type: `200 + 100` on `u8`s.
#[cold]
#[inline(never)]
fn overflow(a: &Value, b: &Value, w: Width, op: Arith) -> Trap {
    let range = match int_range(w) {
        Some((min, max)) => format!(" ({min} to {max})"),
        None => String::new(),
    };
    let name = match w {
        Width::S64 => "integer",
        _ => w.name(),
    };
    Trap::new(
        TrapKind::IntegerOverflow,
        format!(
            "`{}` is out of range for `{name}`{range}",
            operation(a, b, w, op)
        ),
    )
}

#[cold]
#[inline(never)]
fn division_by_zero(a: &Value, b: &Value, w: Width, op: Arith) -> Trap {
    Trap::new(
        TrapKind::DivisionByZero,
        format!("`{}` divides by zero", operation(a, b, w, op)),
    )
}

/// The operation as written: `200 + 100`, `-x`.
fn operation(a: &Value, b: &Value, w: Width, op: Arith) -> String {
    let number = |value: &Value| match value {
        Value::Int(_) => wide(value, w).to_string(),
        Value::Float(f) => f.to_string(),
        Value::Decimal(d) => d.decimal().to_string(),
        _ => String::from("?"),
    };
    match op {
        Arith::Neg => match number(b) {
            negative if negative.starts_with('-') => format!("-({negative})"),
            positive => format!("-{positive}"),
        },
        _ => format!("{} {} {}", number(a), op.symbol(), number(b)),
    }
}

fn record_tag(value: &Value) -> Result<u16, Trap> {
    match value {
        Value::Record(record) => Ok(record.tag),
        _ => Err(internal("expected a record")),
    }
}

fn truth(value: &Value) -> bool {
    matches!(value, Value::Bool(true))
}

pub(crate) fn int(value: &Value) -> i64 {
    match value {
        Value::Int(i) => *i,
        _ => 0,
    }
}

fn float(value: &Value) -> f64 {
    match value {
        Value::Float(f) => *f,
        _ => 0.0,
    }
}

fn decimal(value: &Value) -> Decimal {
    match value {
        Value::Decimal(d) => d.decimal(),
        _ => Decimal::ZERO,
    }
}

pub(crate) fn text(value: &Value) -> &str {
    match value {
        Value::Str(s) => s.as_str(),
        _ => "",
    }
}

fn bytes(value: &Value) -> &[u8] {
    match value {
        Value::Bytes(data) => data,
        _ => &[],
    }
}

fn s64(a: &Value, b: &Value, op: Arith) -> Result<Value, Trap> {
    let (x, y) = (int(a), int(b));
    let r = match op {
        Arith::Add => x.checked_add(y),
        Arith::Sub => x.checked_sub(y),
        Arith::Mul => x.checked_mul(y),
        Arith::Div => return divide_ints(a, b, Width::S64),
        Arith::Rem if y == 0 => return Err(division_by_zero(a, b, Width::S64, op)),
        // `MIN % -1` is 0, though `MIN / -1` overflows.
        Arith::Rem => Some(x.wrapping_rem(y)),
        Arith::Neg => y.checked_neg(),
    };
    r.map(Value::Int)
        .ok_or_else(|| overflow(a, b, Width::S64, op))
}

fn dec(a: &Value, b: &Value, op: Arith) -> Result<Value, Trap> {
    let (x, y) = (decimal(a), decimal(b));
    let places = |d: Decimal| i64::from(d.scale());
    let r = match op {
        Arith::Add => x.checked_add(y),
        Arith::Sub => x.checked_sub(y),
        Arith::Mul => x.checked_mul(y),
        Arith::Div | Arith::Rem if y.is_zero() => {
            return Err(division_by_zero(a, b, Width::Decimal, op));
        }
        Arith::Div => x
            .checked_div(y)
            .map(|q| quotient_places(q, places(x) - places(y), x.is_zero())),
        Arith::Rem => x
            .checked_rem(y)
            .map(|r| at_least_places(r, places(x).max(places(y)))),
        Arith::Neg => Some(-y),
    };
    r.map(|d| Value::Decimal(Dec::from_decimal(d)))
        .ok_or_else(|| overflow(a, b, Width::Decimal, op))
}

/// A quotient's places: as few as show it exactly, and no fewer than
/// `ideal`, which is the dividend's places less the divisor's. This is
/// IEEE 754-2008's preferred exponent, which `+`, `-`, `*` and `%`
/// already follow, and it is what C#'s `decimal` gives; `rust_decimal`
/// leaves the scale to its long division, so `1 / 2` arrives as `0.50`.
fn quotient_places(quotient: Decimal, ideal: i64, dividend_was_zero: bool) -> Decimal {
    // A quotient too small to represent arrives as zero. There are no
    // places to keep in a value the division didn't reach.
    if quotient.is_zero() && !dividend_was_zero {
        return quotient;
    }
    at_least_places(quotient.normalize(), ideal)
}

/// `value` with trailing zeros out to `ideal` decimal places. Scaling up never
/// changes the value: it stops at the most places the mantissa holds.
fn at_least_places(value: Decimal, ideal: i64) -> Decimal {
    let Ok(ideal) = u32::try_from(ideal) else {
        return value;
    };
    if value.scale() >= ideal {
        return value;
    }
    let mut padded = value;
    padded.rescale(ideal.min(Decimal::MAX_SCALE));
    padded
}

/// `/` on whole numbers of width `w`: a `decimal`.
fn divide_ints(a: &Value, b: &Value, w: Width) -> Result<Value, Trap> {
    let (x, y) = (wide(a, w), wide(b, w));
    if y == 0 {
        return Err(division_by_zero(a, b, w, Arith::Div));
    }
    let too_large = || overflow(a, b, Width::Decimal, Arith::Div);
    let x = Decimal::try_from_i128_with_scale(x, 0).map_err(|_| too_large())?;
    let y = Decimal::try_from_i128_with_scale(y, 0).map_err(|_| too_large())?;
    // Whole numbers have no decimal places, so the quotient's preferred scale
    // is zero: `7 / 2` is `3.5`, not `3.50`.
    x.checked_div(y)
        .map(|d| Value::Decimal(Dec::from_decimal(quotient_places(d, 0, x.is_zero()))))
        .ok_or_else(too_large)
}

fn ordered(op: CmpOp, ordering: std::cmp::Ordering) -> bool {
    use std::cmp::Ordering::*;
    match op {
        CmpOp::Lt => ordering == Less,
        CmpOp::Le => ordering != Greater,
        CmpOp::Gt => ordering == Greater,
        CmpOp::Ge => ordering != Less,
    }
}

fn is_kind(value: &Value, kind: Kind) -> bool {
    match kind {
        Kind::Bool => matches!(value, Value::Bool(_)),
        Kind::Int => matches!(value, Value::Int(_)),
        Kind::Float => matches!(value, Value::Float(_)),
        Kind::Decimal => matches!(value, Value::Decimal(_)),
        Kind::String => matches!(value, Value::Str(_)),
        Kind::Array => matches!(value, Value::Array(_)),
        Kind::Map => matches!(value, Value::Map(_)),
        Kind::Set => matches!(value, Value::Set(_)),
        Kind::Function => matches!(value, Value::Closure(_)),
        Kind::Bytes => matches!(value, Value::Bytes(_)),
        Kind::Json => matches!(value, Value::Json(_)),
    }
}

/// Stops the run if a comparison stopped too deep since the last check
/// (see [`crate::depth`]): its `false` isn't known to be right.
#[inline]
fn check_comparison() -> Result<(), Trap> {
    if depth::take_stopped_comparison() {
        return Err(depth::stop_comparison());
    }
    Ok(())
}

fn set_index(target: &mut Value, key: Value, value: Value) -> Result<(), Trap> {
    match target {
        Value::Array(items) => {
            let index = int(&key);
            let mut items = heap::edit(items);
            match usize::try_from(index).ok().filter(|&i| i < items.len()) {
                Some(i) => items[i] = value,
                None => {
                    return Err(Trap::new(
                        TrapKind::SetFailed,
                        match items.len() {
                            0 => format!("can't write at index {index}: the array is empty"),
                            1 => format!(
                                "can't write at index {index}: the array has 1 item (index 0)"
                            ),
                            len => format!(
                                "can't write at index {index}: the array has {len} items (indexes 0 to {})",
                                len - 1
                            ),
                        },
                    ));
                }
            }
        }
        Value::Map(map) => {
            heap::edit(map).insert(Key(key), value);
        }
        _ => return Err(internal("wrote by key into a value that has no keys")),
    }
    Ok(())
}

// ---- numbers of other widths ----

#[derive(Clone, Copy)]
enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    /// Of the second operand.
    Neg,
}

impl Arith {
    fn symbol(self) -> &'static str {
        match self {
            Arith::Add => "+",
            Arith::Sub => "-",
            Arith::Mul => "*",
            Arith::Div => "/",
            Arith::Rem => "%",
            Arith::Neg => "-",
        }
    }
}

/// A whole number of width `w`, widened.
fn wide(value: &Value, w: Width) -> i128 {
    match value {
        Value::Int(i) if w == Width::U64 => i128::from(*i as u64),
        Value::Int(i) => i128::from(*i),
        _ => 0,
    }
}

fn int_range(w: Width) -> Option<(i128, i128)> {
    Some(match w {
        Width::S8 => (i8::MIN.into(), i8::MAX.into()),
        Width::S16 => (i16::MIN.into(), i16::MAX.into()),
        Width::S32 => (i32::MIN.into(), i32::MAX.into()),
        Width::S64 => (i64::MIN.into(), i64::MAX.into()),
        Width::U8 => (0, u8::MAX.into()),
        Width::U16 => (0, u16::MAX.into()),
        Width::U32 => (0, u32::MAX.into()),
        Width::U64 => (0, u64::MAX.into()),
        _ => return None,
    })
}

/// A whole number as a value of width `w`, if it fits.
fn narrow(x: i128, w: Width) -> Option<Value> {
    let (min, max) = int_range(w)?;
    if x < min || x > max {
        return None;
    }
    Some(match w {
        Width::U64 => Value::Int(x as u64 as i64),
        _ => Value::Int(x as i64),
    })
}

fn sized(a: &Value, b: &Value, w: Width, op: Arith) -> Result<Value, Trap> {
    match w {
        Width::F32 | Width::F64 => {
            let (x, y) = (float(a), float(b));
            if matches!(op, Arith::Div | Arith::Rem) && y == 0.0 {
                return Err(division_by_zero(a, b, w, op));
            }
            let r = match op {
                Arith::Add => x + y,
                Arith::Sub => x - y,
                Arith::Mul => x * y,
                Arith::Div => x / y,
                Arith::Rem => x % y,
                Arith::Neg => -y,
            };
            Ok(Value::Float(if w == Width::F32 {
                f64::from(r as f32)
            } else {
                r
            }))
        }
        Width::Decimal => dec(a, b, op),
        Width::S64 => s64(a, b, op),
        _ => {
            let (x, y) = (wide(a, w), wide(b, w));
            let r = match op {
                Arith::Add => x.checked_add(y),
                Arith::Sub => x.checked_sub(y),
                Arith::Mul => x.checked_mul(y),
                Arith::Div => return divide_ints(a, b, w),
                Arith::Rem if y == 0 => return Err(division_by_zero(a, b, w, op)),
                Arith::Rem => Some(x.wrapping_rem(y)),
                Arith::Neg => y.checked_neg(),
            };
            r.and_then(|r| narrow(r, w))
                .ok_or_else(|| overflow(a, b, w, op))
        }
    }
}

fn compare_sized(a: &Value, b: &Value, w: Width, op: CmpOp) -> bool {
    match w {
        Width::F32 | Width::F64 => {
            let (x, y) = (float(a), float(b));
            match op {
                CmpOp::Lt => x < y,
                CmpOp::Le => x <= y,
                CmpOp::Gt => x > y,
                CmpOp::Ge => x >= y,
            }
        }
        Width::Decimal => ordered(op, decimal(a).cmp(&decimal(b))),
        _ => ordered(op, wide(a, w).cmp(&wide(b, w))),
    }
}

/// A number converted exactly to width `to`, or `None` when it isn't
/// exactly a value of that type.
fn convert(value: &Value, from: Width, to: Width) -> Option<Value> {
    enum N {
        I(i128),
        F(f64),
        D(Decimal),
    }
    let n = match from {
        Width::F32 | Width::F64 => N::F(float(value)),
        Width::Decimal => N::D(decimal(value)),
        _ => N::I(wide(value, from)),
    };
    match (n, to) {
        (N::I(x), Width::F32 | Width::F64) => {
            let f = x as f64;
            let f = if to == Width::F32 {
                f64::from(f as f32)
            } else {
                f
            };
            (f as i128 == x
                && f.abs()
                    <= if to == Width::F32 {
                        16_777_216.0
                    } else {
                        9_007_199_254_740_992.0
                    })
            .then_some(Value::Float(f))
        }
        (N::I(x), Width::Decimal) => Decimal::try_from_i128_with_scale(x, 0)
            .ok()
            .map(|d| Value::Decimal(Dec::from_decimal(d))),
        (N::I(x), _) => narrow(x, to),
        (N::F(f), Width::F64) => Some(Value::Float(f)),
        (N::F(f), Width::F32) => (f64::from(f as f32) == f).then_some(Value::Float(f)),
        (N::F(f), Width::Decimal) => Decimal::try_from(f)
            .ok()
            .filter(|d| d.to_f64() == Some(f))
            .map(|d| Value::Decimal(Dec::from_decimal(d))),
        (N::F(f), _) => (f.fract() == 0.0 && f.is_finite() && f.abs() < 1.7e38)
            .then(|| narrow(f as i128, to))
            .flatten(),
        (N::D(d), Width::Decimal) => Some(Value::Decimal(Dec::from_decimal(d))),
        (N::D(d), Width::F32 | Width::F64) => {
            let f = d.to_f64()?;
            let f = if to == Width::F32 {
                f64::from(f as f32)
            } else {
                f
            };
            (Decimal::try_from(f).ok() == Some(d)).then_some(Value::Float(f))
        }
        (N::D(d), _) => d
            .fract()
            .is_zero()
            .then(|| d.to_i128().and_then(|x| narrow(x, to)))
            .flatten(),
    }
}

/// An operator hook on values of a built-in type, for `CallHook` in a
/// generic body.
fn builtin_hook(name: &str, args: &[Value]) -> Result<Value, Trap> {
    let (a, b) = (&args[0], args.get(1).unwrap_or(&Value::Null));
    let arith = |op: Arith| -> Result<Value, Trap> {
        match a {
            Value::Int(_) => sized(a, b, Width::S64, op),
            Value::Float(_) => sized(a, b, Width::F64, op),
            Value::Decimal(_) => sized(a, b, Width::Decimal, op),
            _ => Err(internal("an operator hook on a value without one")),
        }
    };
    match name {
        "@add" => match (a, b) {
            (Value::Str(x), Value::Str(y)) => {
                Ok(Value::str(format!("{}{}", x.as_str(), y.as_str())))
            }
            _ => arith(Arith::Add),
        },
        "@subtract" => arith(Arith::Sub),
        "@multiply" => arith(Arith::Mul),
        "@divide" => arith(Arith::Div),
        "@remainder" => arith(Arith::Rem),
        "@negate" => match a {
            Value::Int(_) => s64(&Value::Int(0), a, Arith::Neg),
            Value::Float(f) => Ok(Value::Float(-f)),
            Value::Decimal(d) => Ok(Value::Decimal(Dec::from_decimal(-d.decimal()))),
            _ => Err(internal("`-` on a value without `@negate`")),
        },
        "@toString" => Ok(Value::str(crate::render::text(a, Width::S64))),
        "@compare" => {
            let ordering = match (a, b) {
                (Value::Int(x), Value::Int(y)) => x.cmp(y),
                (Value::Float(x), Value::Float(y)) => {
                    x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal)
                }
                (Value::Decimal(x), Value::Decimal(y)) => x.decimal().cmp(&y.decimal()),
                (Value::Str(x), Value::Str(y)) => x.cmp(y),
                _ => return Err(internal("`@compare` on values without one")),
            };
            Ok(Value::str(match ordering {
                std::cmp::Ordering::Less => "less",
                std::cmp::Ordering::Equal => "equal",
                std::cmp::Ordering::Greater => "greater",
            }))
        }
        _ => Err(internal("an unknown hook")),
    }
}

// Re-exported for the language's natives.
pub(crate) fn new_map() -> IndexMap<Key, Value> {
    IndexMap::new()
}

pub(crate) fn new_set() -> IndexSet<Key> {
    IndexSet::new()
}

pub(crate) fn iterator(source: IterSource) -> Value {
    Value::iterator(source)
}

/// The bytes a run may still take under `limit`, when the thread's count
/// is `used` and was `baseline` as the run began. A run that has let go
/// of values made before it began (its request's own, say) is below its
/// baseline, and has the whole limit left, as `check_memory` sees it: not
/// none, which a count that wrapped below zero would say.
fn room(limit: usize, used: usize, baseline: usize) -> usize {
    let taken = used.wrapping_sub(baseline) as isize;
    if taken <= 0 {
        limit
    } else {
        limit.saturating_sub(taken as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run below its baseline (it dropped values older than itself)
    /// has the whole limit left; one above it has what it hasn't taken;
    /// one past it has none. Before, the first wrapped to a count near
    /// `usize::MAX` and left no room at all, so a Redis command in a
    /// request that had released part of its request failed as out of
    /// memory.
    #[test]
    fn room_left_counts_a_run_below_its_baseline_as_taking_nothing() {
        assert_eq!(room(1000, 90, 100), 1000);
        assert_eq!(room(1000, 100, 100), 1000);
        assert_eq!(room(1000, 400, 100), 700);
        assert_eq!(room(1000, 1200, 100), 0);
    }

    fn number(x: i128, w: Width) -> Value {
        narrow(x, w).expect("a value of the width")
    }

    fn message(result: Result<Value, Trap>) -> String {
        result.expect_err("a trap").message
    }

    #[test]
    fn every_integer_width_traps_past_its_range() {
        let widths = [
            Width::S8,
            Width::S16,
            Width::S32,
            Width::S64,
            Width::U8,
            Width::U16,
            Width::U32,
            Width::U64,
        ];
        for w in widths {
            let (min, max) = int_range(w).unwrap();
            let one = number(1, w);
            let name = if w == Width::S64 { "integer" } else { w.name() };
            let range = format!("is out of range for `{name}` ({min} to {max})");
            let trap = sized(&number(max, w), &one, w, Arith::Add).unwrap_err();
            assert_eq!(trap.kind, TrapKind::IntegerOverflow);
            assert_eq!(trap.message, format!("`{max} + 1` {range}"));
            assert_eq!(
                message(sized(&number(min, w), &one, w, Arith::Sub)),
                format!("`{min} - 1` {range}")
            );
            assert_eq!(
                message(sized(&number(max, w), &number(2, w), w, Arith::Mul)),
                format!("`{max} * 2` {range}")
            );
            // In range, the same operations work.
            assert!(sized(&number(max - 1, w), &one, w, Arith::Add).is_ok());
        }
    }

    /// No program reaches this: the checker only unwraps a result it
    /// knows succeeded. A lowering bug that broke that promise used to
    /// pass the failure on as the success value, silently; it traps,
    /// as unwrapping the error of a success already did.
    #[test]
    fn unwrapping_the_value_of_a_failure_traps() {
        let trap = unwrap_success(Value::failure(Value::Null, Vec::new())).unwrap_err();
        assert_eq!(trap.kind, TrapKind::Unreachable);
        assert_eq!(
            trap.message,
            "unwrapped the value of a failed result (a compiler bug)"
        );
        // A bare value is a success; a nested result loses one layer.
        assert!(matches!(unwrap_success(Value::Int(4)), Ok(Value::Int(4))));
        let nested = Value::ok(Value::failure(Value::Null, Vec::new()));
        assert!(matches!(unwrap_success(nested), Ok(Value::Failure(_))));
    }

    #[test]
    fn negating_the_smallest_signed_value_traps() {
        let trap = sized(&Value::Int(0), &Value::Int(-128), Width::S8, Arith::Neg).unwrap_err();
        assert_eq!(
            trap.message,
            "`-(-128)` is out of range for `s8` (-128 to 127)"
        );
        let trap = s64(&Value::Int(0), &Value::Int(i64::MIN), Arith::Neg).unwrap_err();
        assert_eq!(trap.kind, TrapKind::IntegerOverflow);
    }

    #[test]
    fn the_smallest_value_remainder_minus_one_is_zero() {
        let r = s64(&Value::Int(i64::MIN), &Value::Int(-1), Arith::Rem).unwrap();
        assert!(matches!(r, Value::Int(0)));
    }

    #[test]
    fn dividing_by_zero_traps_for_every_number_type() {
        let zero_int = Value::Int(0);
        let zero_dec = Value::Decimal(Dec::from_decimal(Decimal::ZERO));
        let cases = [
            (Width::S64, Value::Int(7), zero_int.clone()),
            (Width::U8, Value::Int(7), zero_int.clone()),
            (Width::F64, Value::Float(7.0), Value::Float(0.0)),
            (
                Width::Decimal,
                Value::Decimal(Dec::from_decimal(7.into())),
                zero_dec,
            ),
        ];
        for (w, a, b) in cases {
            for (op, symbol) in [(Arith::Div, "/"), (Arith::Rem, "%")] {
                let trap = sized(&a, &b, w, op).unwrap_err();
                assert_eq!(trap.kind, TrapKind::DivisionByZero, "{}", w.name());
                assert_eq!(trap.message, format!("`7 {symbol} 0` divides by zero"));
            }
        }
    }
}

#[cfg(test)]
mod decimal_scales {
    use super::*;
    use std::str::FromStr;

    fn div(a: &str, b: &str) -> String {
        let (x, y) = (Decimal::from_str(a).unwrap(), Decimal::from_str(b).unwrap());
        quotient_places(
            x.checked_div(y).unwrap(),
            i64::from(x.scale()) - i64::from(y.scale()),
            x.is_zero(),
        )
        .to_string()
    }

    fn rem(a: &str, b: &str) -> String {
        let (x, y) = (Decimal::from_str(a).unwrap(), Decimal::from_str(b).unwrap());
        at_least_places(
            x.checked_rem(y).unwrap(),
            i64::from(x.scale()).max(i64::from(y.scale())),
        )
        .to_string()
    }

    /// Every value here is what C# 10's `decimal` gives for the same
    /// division, which is IEEE 754-2008's preferred exponent.
    #[test]
    fn a_quotient_keeps_the_places_it_prefers() {
        assert_eq!(div("1", "2"), "0.5");
        assert_eq!(div("7", "2"), "3.5");
        assert_eq!(div("5.0", "2.0"), "2.5");
        assert_eq!(div("10.00", "4.00"), "2.5");
        // The divisor has fewer places, so the dividend's are kept.
        assert_eq!(div("10.00", "4"), "2.50");
        assert_eq!(div("100.00", "4"), "25.00");
        assert_eq!(div("1.00", "1"), "1.00");
        // More places in the divisor than the dividend prefers a whole
        // number, and the quotient is already one.
        assert_eq!(div("1", "1.00"), "1");
        assert_eq!(div("10.50", "0.25"), "42");
        assert_eq!(div("0.00", "2.0"), "0.0");
        // Inexact: every place the type holds.
        assert_eq!(div("1", "3"), "0.3333333333333333333333333333");
        assert_eq!(div("10.00", "3"), "3.3333333333333333333333333333");
        // Too small to represent: zero, with no places invented for it.
        assert_eq!(div("0.0000000000000000000000000001", "10"), "0");
    }

    #[test]
    fn a_remainder_keeps_the_places_of_its_operands() {
        assert_eq!(rem("10.00", "3"), "1.00");
        assert_eq!(rem("1.50", "2.00"), "1.50");
        assert_eq!(rem("10.5", "3"), "1.5");
        assert_eq!(rem("7", "2"), "1");
        // `rust_decimal` gives a bare `0` here.
        assert_eq!(rem("1.50", "1.5"), "0.00");
    }
}

// describes: "tools/test"
#[cfg(test)]
mod checked_calls {
    //! A checked run against values of the wrong type. No Skate program
    //! can pass one -- the checker refuses it, and a compiler bug is what
    //! the mode is there to catch -- so each test builds the bytecode
    //! itself and calls it from Rust with the values it wants.

    use super::*;
    use skate_bytecode::{FieldId, Function, Layout, Signature, Tag};

    const USER: u16 = 0;
    const PET: u16 = 1;

    /// A function taking one `ty`, named `param`, and returning `ret`:
    /// its body hands back what it was passed.
    fn function(name: &str, param: &str, ty: TypeDesc, ret: TypeDesc) -> Function {
        Function {
            name: name.to_string(),
            symbol: name.to_string(),
            file: 0,
            params: 1,
            captures: 0,
            frame_size: 1,
            signature: Signature {
                params: vec![ty],
                captures: Vec::new(),
                ret,
            },
            mutable_self: false,
            ops: vec![Op::Return { r: Reg(0) }],
            source_map: Vec::new(),
            consts: 0..0,
            sites: 0..0,
            native: None,
            not_compiled: false,
            register_names: vec![param.to_string()],
        }
    }

    fn record(tag: u16) -> TypeDesc {
        TypeDesc::Record {
            tag: Tag(tag),
            args: Vec::new(),
            defaults: Vec::new(),
        }
    }

    /// Two record types with the same field, `name: string`.
    fn program(functions: Vec<Function>) -> Code {
        let layout = |name: &str, tag: u16| Layout {
            name: name.to_string(),
            fields: vec![FieldId(0)],
            ancestors: vec![Tag(tag)],
            field_types: vec![TypeDesc::String],
            named: true,
            opaque: None,
            field_setters: Vec::new(),
            defaults: Vec::new(),
        };
        Code {
            functions,
            layouts: vec![layout("User", USER), layout("Pet", PET)],
            fields: vec!["name".to_string()],
            files: vec!["src/index.sk8".to_string()],
            ..Code::default()
        }
    }

    /// Calls the program's only function with `arg`, in a checked run
    /// or not.
    fn call(code: &Code, arg: Value, checked: bool) -> Result<Value, Trap> {
        let limits = Limits {
            checked,
            ..Limits::default()
        };
        let mut vm = Vm::loading(code, &[], limits);
        vm.call(0, vec![arg])
    }

    fn named(tag: u16) -> Value {
        Value::record(tag, vec![Value::str("Rex")])
    }

    fn trap_message(result: Result<Value, Trap>) -> String {
        let trap = result.expect_err("a trap");
        assert_eq!(trap.kind, TrapKind::Unreachable);
        trap.message
    }

    #[test]
    fn a_record_of_another_type_with_the_same_fields_traps() {
        let code = program(vec![function("greet", "user", record(USER), record(USER))]);
        assert!(call(&code, named(USER), true).is_ok());
        // Unchecked, the VM can't tell: a `Pet` has every field a `User`
        // has.
        assert!(call(&code, named(PET), false).is_ok());
        assert_eq!(
            trap_message(call(&code, named(PET), true)),
            "checked call: the parameter `user` of `greet` was a `Pet`, where its signature \
             says `User` -- the checker promised one type and the VM got another (a compiler bug)"
        );
    }

    #[test]
    fn null_where_the_type_isnt_nullable_traps() {
        let code = program(vec![function(
            "greet",
            "name",
            TypeDesc::String,
            TypeDesc::String,
        )]);
        assert!(call(&code, Value::str("Ada"), true).is_ok());
        assert_eq!(
            trap_message(call(&code, Value::Null, true)),
            "checked call: the parameter `name` of `greet` was `null`, where its signature \
             says `string` -- the checker promised one type and the VM got another (a compiler bug)"
        );
        let nullable = TypeDesc::Union(vec![TypeDesc::String, TypeDesc::Null]);
        let code = program(vec![function("greet", "name", nullable.clone(), nullable)]);
        assert!(call(&code, Value::Null, true).is_ok());
    }

    #[test]
    fn a_value_outside_a_union_traps() {
        let size = TypeDesc::Union(vec![
            TypeDesc::StrLiteral("small".to_string()),
            TypeDesc::StrLiteral("large".to_string()),
        ]);
        let code = program(vec![function("order", "size", size.clone(), size)]);
        assert!(call(&code, Value::str("large"), true).is_ok());
        assert_eq!(
            trap_message(call(&code, Value::str("medium"), true)),
            "checked call: the parameter `size` of `order` was a string, where its \
             signature says `'small' | 'large'` -- the checker promised one type and the VM got another (a compiler bug)"
        );
    }

    #[test]
    fn a_result_of_the_wrong_type_traps() {
        let int = TypeDesc::Int(Width::S64);
        let code = program(vec![function(
            "label",
            "count",
            int.clone(),
            TypeDesc::String,
        )]);
        // The argument is right; what comes back isn't.
        assert_eq!(
            trap_message(call(&code, Value::Int(3), true)),
            "checked call: the result of `label` was the integer 3, where its signature \
             says `string` -- the checker promised one type and the VM got another (a compiler bug)"
        );
        let code = program(vec![function("label", "count", int.clone(), int)]);
        assert!(call(&code, Value::Int(3), true).is_ok());
    }

    /// A native's result is tested as a Skate function's is.
    #[test]
    fn a_native_returning_the_wrong_type_traps() {
        fn length(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
            Ok(Value::str("three"))
        }
        let int = TypeDesc::Int(Width::S64);
        let mut native = function("length", "text", TypeDesc::String, int);
        native.ops.clear();
        native.native = Some(0);
        let code = program(vec![native]);
        let natives: [Option<NativeFn>; 1] = [Some(length)];
        let mut vm = Vm::loading(&code, &natives, Limits::default().enable_checks());
        assert_eq!(
            trap_message(vm.call(0, vec![Value::str("abc")])),
            "checked call: the result of `length` was a string, where its signature says \
             `integer` -- the checker promised one type and the VM got another (a compiler bug)"
        );
    }

    /// A checked call looks at a bounded number of the values inside an
    /// argument, so its cost doesn't grow with them: a wrong item early
    /// in an array traps, one past the budget doesn't.
    #[test]
    fn a_checked_call_looks_at_the_first_values_inside_an_argument() {
        let strings = TypeDesc::Array(Box::new(TypeDesc::String));
        let code = program(vec![function("join", "parts", strings.clone(), strings)]);
        let with_int_at = |at: usize| {
            let mut items = vec![Value::str("a"); 1000];
            items[at] = Value::Int(1);
            Value::array(items)
        };
        assert!(call(&code, with_int_at(0), true).is_err());
        assert!(call(&code, with_int_at(10), true).is_err());
        assert!(call(&code, with_int_at(999), true).is_ok());
    }

    /// A `Result`'s success is held bare, so a bare value of the success
    /// type is one, and so is a failure holding the error type.
    #[test]
    fn a_result_is_its_success_or_a_failure() {
        let result = TypeDesc::Result(Box::new(record(USER)), Box::new(record(PET)));
        let code = program(vec![function("find", "found", result.clone(), result)]);
        assert!(call(&code, named(USER), true).is_ok());
        assert!(call(&code, Value::failure(named(PET), Vec::new()), true).is_ok());
        assert!(call(&code, Value::failure(named(USER), Vec::new()), true).is_err());
        assert!(call(&code, named(PET), true).is_err());
    }
}
