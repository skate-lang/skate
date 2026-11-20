//! `@skate.io`'s files: `FileReader`, `FileWriter` and `File.remove`.
//!
//! Every path goes through the gate in [`crate::files`], so `[files]`
//! decides what may be opened, and a relative path starts at the
//! profile's working directory (a test's own folder under `skate test`).
//!
//! An open file belongs to the run that opened it. Its state lives here,
//! by id, rather than in the value, so the end of the run can close
//! every file the program left open and write out what a writer held
//! back ([`close_all`]). A closed file's entry remembers where it was
//! closed until the run ends, for the panic of a read after it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};

use skate_vm::{Args, Trap, Value, Vm};

use crate::files::{self, Opening};
use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.io.FileReader.open", open_reader),
    ("@skate.io.FileReader.read", read),
    ("@skate.io.FileReader.readLine", read_line),
    ("@skate.io.FileReader.close", close),
    ("@skate.io.FileWriter.open", open_writer),
    ("@skate.io.FileWriter.write", write),
    ("@skate.io.FileWriter.flush", flush),
    ("@skate.io.FileWriter.close", close),
    ("@skate.io.File.remove", remove),
];

/// How much a writer holds back, and a reader reads ahead for lines.
const BUFFER: usize = 8 * 1024;

/// The longest line `readLine` gives: past it, the line is read through
/// and reported, so a file with no newline can't fill the memory.
const LINE: usize = 1024 * 1024;

static NEXT: AtomicU64 = AtomicU64::new(1);

/// What a `FileReader` or `FileWriter` value holds: its entry's id.
struct FileId(u64);

struct Entry {
    /// The path as the program wrote it.
    path: String,
    state: State,
}

enum State {
    Reading(Reading),
    Writing(BufWriter<File>),
    /// Closed by `close`, at this place in the program.
    Closed(String),
}

struct Reading {
    file: File,
    /// Read from the file and not yet given to the program, from `at`.
    ahead: Vec<u8>,
    at: usize,
    /// How many bytes the program has been given: where the next starts.
    offset: u64,
    ended: bool,
}

thread_local! {
    /// The files the thread's current run opened, by id.
    static OPEN: RefCell<HashMap<u64, Entry>> = RefCell::new(HashMap::new());
}

/// Closes every file the thread's current run left open, writing out
/// what a writer held back, and forgets the closed ones. Called when a
/// run ends; `log` is told of a writer whose end couldn't be written.
pub(crate) fn close_all(log: &mut dyn FnMut(&str)) {
    let entries: Vec<Entry> = OPEN.with(|open| open.borrow_mut().drain().map(|(_, e)| e).collect());
    for entry in entries {
        if let State::Writing(mut writer) = entry.state
            && let Err(error) = writer.flush()
        {
            log(&format!(
                "the end of `{}` couldn't be written as the run ended: {error}",
                entry.path
            ));
        }
    }
}

/// The entry a `FileReader` or `FileWriter` argument holds.
fn id_of(vm: &Vm<'_>, args: Args) -> Result<u64, Trap> {
    match vm.field(vm.arg(args, 0), "handle") {
        Value::Handle(handle) => handle
            .state
            .borrow()
            .downcast_ref::<FileId>()
            .map(|id| id.0)
            .ok_or_else(|| wrong("a file function given another handle")),
        _ => Err(wrong("a file function given something that isn't a file")),
    }
}

/// Runs `f` on the open file `id`; a panic naming where it was closed
/// if it isn't open, `doing` saying what the program tried
/// (`'read'`, `'written'`).
fn with_open<T>(
    vm: &Vm<'_>,
    args: Args,
    doing: &str,
    f: impl FnOnce(&str, &mut State) -> T,
) -> Result<T, Trap> {
    let id = id_of(vm, args)?;
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let Some(entry) = open.get_mut(&id) else {
            let path = vm.field(vm.arg(args, 0), "opened");
            return Err(panic(format!(
                "`{}` was {doing} after the run that opened it ended, which closed it: open it again in the run that uses it",
                path.as_str()
            )));
        };
        if let State::Closed(at) = &entry.state {
            return Err(panic(format!(
                "`{}` was {doing} after it was closed, at {at}: use it before closing it, or open it again",
                entry.path
            )));
        }
        Ok(f(&entry.path, &mut entry.state))
    })
}

/// A file value of `type_name` for a newly opened file.
fn opened(vm: &Vm<'_>, type_name: &str, path: String, state: State) -> Value {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    OPEN.with(|open| {
        open.borrow_mut().insert(
            id,
            Entry {
                path: path.clone(),
                state,
            },
        );
    });
    Value::ok(vm.std_record(
        type_name,
        &[
            ("handle", Value::handle(FileId(id))),
            ("opened", Value::str(path)),
        ],
    ))
}

fn open_error(vm: &Vm<'_>, path: &str, reason: String) -> Value {
    let error = vm.std_record(
        "OpenError",
        &[("path", Value::str(path)), ("reason", Value::str(reason))],
    );
    Value::failure(error, Vec::new())
}

fn read_error(vm: &Vm<'_>, path: &str, reason: String) -> Value {
    let error = vm.std_record(
        "ReadError",
        &[("target", Value::str(path)), ("reason", Value::str(reason))],
    );
    Value::failure(error, Vec::new())
}

fn write_error(vm: &Vm<'_>, path: &str, error: &std::io::Error) -> Value {
    let error = vm.std_record(
        "WriteError",
        &[
            ("target", Value::str(path)),
            ("reason", Value::str(error.to_string())),
        ],
    );
    Value::failure(error, Vec::new())
}

/// `FileReader.open(path)`.
fn open_reader(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    Ok(match files::open(&path, Opening::Read) {
        Ok(file) => opened(
            vm,
            "FileReader",
            path,
            State::Reading(Reading {
                file,
                ahead: Vec::new(),
                at: 0,
                offset: 0,
                ended: false,
            }),
        ),
        Err(reason) => open_error(vm, &path, reason),
    })
}

/// `FileWriter.open(path, mode)`.
fn open_writer(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    let opening = match vm.arg(args, 1).as_str() {
        "truncate" => Opening::Truncate,
        "append" => Opening::Append,
        _ => return Err(wrong("a `WriteMode` that isn't one")),
    };
    Ok(match files::open(&path, opening) {
        Ok(file) => opened(
            vm,
            "FileWriter",
            path,
            State::Writing(BufWriter::with_capacity(BUFFER, file)),
        ),
        Err(reason) => open_error(vm, &path, reason),
    })
}

/// `reader.read(limit)`: up to `limit` bytes, as many as there are up to
/// it, or `null` at the end.
fn read(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let limit = vm.arg(args, 1).as_int();
    if limit < 1 {
        return Err(panic(format!(
            "`read` was asked for {limit} bytes, and it reads 1 or more: to read everything left, call `readAll()`"
        )));
    }
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let read = with_open(vm, args, "read", |path, state| {
        let State::Reading(reading) = state else {
            return Ok(None);
        };
        // What `readLine` read ahead comes first.
        let held = (reading.ahead.len() - reading.at).min(limit);
        let mut out = reading.ahead[reading.at..reading.at + held].to_vec();
        reading.at += held;
        if reading.at == reading.ahead.len() {
            reading.ahead.clear();
            reading.at = 0;
        }
        if out.len() < limit && !reading.ended {
            let wanted = u64::try_from(limit - out.len()).unwrap_or(u64::MAX);
            match (&mut reading.file).take(wanted).read_to_end(&mut out) {
                Ok(_) => {}
                Err(error) => return Err((path.to_string(), error.to_string())),
            }
            if (out.len() as u64) < wanted {
                reading.ended = true;
            }
        }
        reading.offset += out.len() as u64;
        Ok((!out.is_empty()).then_some(out))
    })?;
    Ok(match read {
        Ok(Some(data)) => Value::ok(Value::bytes(data)),
        Ok(None) => Value::ok(Value::Null),
        Err((path, reason)) => read_error(vm, &path, reason),
    })
}

/// What one `readLine` found.
enum Line {
    Text(String),
    End,
    /// Why it failed, the line having been read past.
    Failed(String),
}

/// `reader.readLine()`.
fn read_line(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let line = with_open(vm, args, "read", |path, state| {
        let State::Reading(reading) = state else {
            return (path.to_string(), Line::End);
        };
        (path.to_string(), next_line(reading))
    })?;
    Ok(match line {
        (_, Line::Text(text)) => Value::ok(Value::str(text)),
        (_, Line::End) => Value::ok(Value::Null),
        (path, Line::Failed(reason)) => read_error(vm, &path, reason),
    })
}

fn next_line(reading: &mut Reading) -> Line {
    let start = reading.offset;
    // Past the longest line: read through to its end, keeping nothing.
    let mut too_long = false;
    loop {
        let rest = &reading.ahead[reading.at..];
        let newline = rest.iter().position(|&b| b == b'\n');
        let taken = match newline {
            Some(end) => Some((end, end + 1)),
            None if reading.ended && !rest.is_empty() => Some((rest.len(), rest.len())),
            None if reading.ended && !too_long => return Line::End,
            None if reading.ended => Some((0, 0)),
            None => None,
        };
        if let Some((end, used)) = taken {
            let line = &reading.ahead[reading.at..reading.at + end];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let text = if too_long {
                Err(format!(
                    "a line longer than {} MiB starts at byte {start}",
                    LINE / (1024 * 1024)
                ))
            } else {
                std::str::from_utf8(line).map(str::to_string).map_err(|e| {
                    format!("it isn't UTF-8 at byte {}", start + e.valid_up_to() as u64)
                })
            };
            reading.at += used;
            reading.offset += used as u64;
            return match text {
                Ok(text) => Line::Text(text),
                Err(reason) => Line::Failed(reason),
            };
        }
        if rest.len() > LINE {
            too_long = true;
            reading.offset += (reading.ahead.len() - reading.at) as u64;
            reading.ahead.clear();
            reading.at = 0;
        } else {
            reading.ahead.drain(..reading.at);
            reading.at = 0;
        }
        let mut chunk = [0u8; BUFFER];
        match reading.file.read(&mut chunk) {
            Ok(0) => reading.ended = true,
            Ok(n) => reading.ahead.extend_from_slice(&chunk[..n]),
            Err(error) => return Line::Failed(error.to_string()),
        }
    }
}

/// `writer.write(data)`.
fn write(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = match vm.arg(args, 1) {
        Value::Bytes(data) => data.to_vec(),
        _ => Vec::new(),
    };
    let written = with_open(vm, args, "written", |path, state| match state {
        State::Writing(writer) => writer.write_all(&data).map_err(|e| (path.to_string(), e)),
        _ => Ok(()),
    })?;
    Ok(match written {
        Ok(()) => Value::Null,
        Err((path, error)) => write_error(vm, &path, &error),
    })
}

/// `writer.flush()`.
fn flush(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let flushed = with_open(vm, args, "flushed", |path, state| match state {
        State::Writing(writer) => writer.flush().map_err(|e| (path.to_string(), e)),
        _ => Ok(()),
    })?;
    Ok(match flushed {
        Ok(()) => Value::Null,
        Err((path, error)) => write_error(vm, &path, &error),
    })
}

/// `file.close()`, for either kind: writes out what a writer held back,
/// ignoring a failure (`flush` is what reports one), and releases the
/// file. Closing a closed file does nothing.
fn close(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let id = id_of(vm, args)?;
    let at = vm.caller();
    let at = format!("{}:{}:{}", at.file, at.line, at.column);
    OPEN.with(|open| {
        if let Some(entry) = open.borrow_mut().get_mut(&id)
            && !matches!(entry.state, State::Closed(_))
        {
            if let State::Writing(writer) = &mut entry.state {
                let _ = writer.flush();
            }
            entry.state = State::Closed(at);
        }
    });
    Ok(Value::Null)
}

/// `File.remove(path)`.
fn remove(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    Ok(match files::remove(&path) {
        Ok(()) => Value::ok(Value::Null),
        Err(reason) => {
            let error = vm.std_record(
                "RemoveError",
                &[("path", Value::str(path)), ("reason", Value::str(reason))],
            );
            Value::failure(error, Vec::new())
        }
    })
}
