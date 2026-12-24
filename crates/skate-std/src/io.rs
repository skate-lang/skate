//! `@skate.io`: standard output and standard error.
//!
//! Standard output is line-buffered and standard error unbuffered,
//! everywhere, with no look at whether either is a terminal: what a
//! program writes appears the same in a terminal, a pipe and a test. The
//! buffer is the process's, shared by every run, since the stream is.
//! Each write goes out under [`skate_log::lines`], the lock the log
//! writes its entries under, so a line of output and a log entry never
//! split each other.
//!
//! A reader that has gone (`EPIPE`, `skate run export | head`) stops the
//! run with an [`TrapKind::OutputClosed`] trap, which `skate run` ends
//! quietly, as command-line tools do; it is never a failure the program
//! is handed. Any other failure is a `WriteError` from `write` and
//! `flush`, and a panic from `print`.

use std::cell::RefCell;
use std::io::Write;
use std::sync::Mutex;

use skate_vm::{Args, Trap, TrapKind, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[
    ("@skate.io.Stdout.write", stdout_write),
    ("@skate.io.Stdout.flush", stdout_flush),
    ("@skate.io.Stderr.write", stderr_write),
    ("@skate.io.Stderr.flush", stderr_flush),
    ("@skate.io.print", print),
];

/// What standard output has buffered: the end of a line not yet whole.
static STDOUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Past this many bytes, what's buffered is written even if its line
/// isn't whole, so one long line with no newline can't grow the buffer
/// without end.
const BUFFER: usize = 8 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stream {
    Out,
    Err,
}

impl Stream {
    fn name(self) -> &'static str {
        match self {
            Stream::Out => "standard output",
            Stream::Err => "standard error",
        }
    }
}

/// What a thread's runs wrote, kept instead of written: a test harness
/// running programs in its own process compares it with what it expects.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Captured {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

thread_local! {
    static CAPTURE: RefCell<Option<Captured>> = const { RefCell::new(None) };
}

/// Keeps what this thread's runs write to standard output and error,
/// from now until [`captured`], instead of writing it.
pub fn capture() {
    CAPTURE.with(|capture| *capture.borrow_mut() = Some(Captured::default()));
}

/// What was kept since [`capture`], which stops keeping it.
pub fn captured() -> Captured {
    CAPTURE.with(|capture| capture.borrow_mut().take().unwrap_or_default())
}

/// Writes what standard output has buffered: as a run ends, and before a
/// report of why it stopped, so what it printed comes first.
pub fn flush_stdout() -> std::io::Result<()> {
    let _line = skate_log::lines();
    let mut held = STDOUT.lock().unwrap_or_else(|p| p.into_inner());
    let out = std::mem::take(&mut *held);
    send(Stream::Out, &out)
}

fn send(stream: Stream, data: &[u8]) -> std::io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    match stream {
        Stream::Out => {
            let mut out = std::io::stdout().lock();
            out.write_all(data)?;
            out.flush()
        }
        Stream::Err => {
            let mut out = std::io::stderr().lock();
            out.write_all(data)?;
            out.flush()
        }
    }
}

fn write(stream: Stream, data: &[u8]) -> std::io::Result<()> {
    let kept = CAPTURE.with(|capture| match capture.borrow_mut().as_mut() {
        Some(captured) => {
            match stream {
                Stream::Out => captured.stdout.extend_from_slice(data),
                Stream::Err => captured.stderr.extend_from_slice(data),
            }
            true
        }
        None => false,
    });
    if kept {
        return Ok(());
    }
    let _line = skate_log::lines();
    match stream {
        Stream::Err => send(stream, data),
        Stream::Out => {
            let mut held = STDOUT.lock().unwrap_or_else(|p| p.into_inner());
            held.extend_from_slice(data);
            let whole = match held.iter().rposition(|&b| b == b'\n') {
                Some(end) => end + 1,
                None if held.len() >= BUFFER => held.len(),
                None => return Ok(()),
            };
            let rest = held.split_off(whole);
            let out = std::mem::replace(&mut *held, rest);
            send(stream, &out)
        }
    }
}

fn flush(stream: Stream) -> std::io::Result<()> {
    if CAPTURE.with(|capture| capture.borrow().is_some()) {
        return Ok(());
    }
    match stream {
        Stream::Out => flush_stdout(),
        Stream::Err => Ok(()),
    }
}

/// The run's result for a write: success, a `WriteError`, or the quiet
/// stop for a reader that has gone.
fn outcome(vm: &Vm<'_>, stream: Stream, written: std::io::Result<()>) -> Result<Value, Trap> {
    match written {
        Ok(()) => Ok(Value::Null),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Err(closed(stream)),
        Err(error) => {
            let error = vm.std_record(
                "WriteError",
                &[
                    ("target", Value::str(stream.name())),
                    ("reason", Value::str(error.to_string())),
                ],
            );
            Ok(Value::failure(error, Vec::new()))
        }
    }
}

fn closed(stream: Stream) -> Trap {
    Trap::new(
        TrapKind::OutputClosed,
        format!("the program that was reading {} closed it", stream.name()),
    )
}

fn data(vm: &Vm<'_>, args: Args) -> Vec<u8> {
    match vm.arg(args, 1) {
        Value::Bytes(data) => data.to_vec(),
        _ => Vec::new(),
    }
}

fn stdout_write(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data(vm, args);
    outcome(vm, Stream::Out, write(Stream::Out, &data))
}

fn stdout_flush(vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    outcome(vm, Stream::Out, flush(Stream::Out))
}

fn stderr_write(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data(vm, args);
    outcome(vm, Stream::Err, write(Stream::Err, &data))
}

fn stderr_flush(vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    outcome(vm, Stream::Err, flush(Stream::Err))
}

fn print(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let mut line = vm.arg(args, 0).as_str().as_bytes().to_vec();
    line.push(b'\n');
    match write(Stream::Out, &line) {
        Ok(()) => Ok(Value::Null),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Err(closed(Stream::Out)),
        Err(error) => Err(panic(format!(
            "`print` couldn't write to standard output: {error}"
        ))),
    }
}
