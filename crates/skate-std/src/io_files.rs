//! `@skate.io`'s files: `FileReader`, `FileWriter`, and the `File`
//! functions on a path. `File.read` and `File.write` are Skate, over
//! `FileReader` and `FileWriter`.
//!
//! Every path goes through the check in [`crate::files`], so `[files]`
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

use crate::files::{self, Failure, Opening, Replacement};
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
    ("@skate.io.File.list", list),
    ("@skate.io.File.inspect", inspect),
    ("@skate.io.File.createFolder", create_folder),
    ("@skate.io.File.move", move_path),
    ("@skate.io.File.copy", copy),
    (
        "@skate.io.File.createTemporaryFolder",
        create_temporary_folder,
    ),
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
    Writing(Writing),
    /// Closed by `close`, at this place in the program.
    Closed(String),
}

struct Writing {
    out: Out,
    /// For `'replace'`: the rename that puts what was written in place.
    replacing: Option<Replacement>,
}

enum Out {
    /// Held back and written 8 KiB at a time: `'create'` and `'replace'`.
    Held(BufWriter<File>),
    /// Each `write` handed to the operating system whole, at once:
    /// `'append'`, so a line written by one run is never split by
    /// another's.
    Whole(File),
}

impl Writing {
    fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        match &mut self.out {
            Out::Held(writer) => writer.write_all(data),
            Out::Whole(file) => file.write_all(data),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match &mut self.out {
            Out::Held(writer) => writer.flush(),
            Out::Whole(_) => Ok(()),
        }
    }

    /// Writes out what's held back and, for `'replace'`, puts the file
    /// in place. A replacement that couldn't be written whole is thrown
    /// away, leaving the old file.
    fn finish(mut self) -> std::io::Result<()> {
        let flushed = self.flush();
        let Some(replacing) = self.replacing.take() else {
            return flushed;
        };
        // On disk before it takes the old file's place, so a crash
        // can't leave the name holding a file that was never written.
        let synced = flushed.and_then(|()| match &self.out {
            Out::Held(writer) => writer.get_ref().sync_data(),
            Out::Whole(file) => file.sync_data(),
        });
        match synced {
            Ok(()) => replacing.finish(),
            Err(error) => {
                replacing.abandon();
                Err(error)
            }
        }
    }

    /// Ends a writer whose run stopped with a panic: a replacement is
    /// thrown away, so the old file stays as it was; the other modes'
    /// held-back bytes are written, as they would be at any run's end.
    fn abandon(mut self) {
        match self.replacing.take() {
            Some(replacing) => replacing.abandon(),
            None => {
                let _ = self.flush();
            }
        }
    }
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
/// what a writer held back and putting each `'replace'` in place, and
/// forgets the closed ones. Called when a run ends; `log` is told of a
/// writer whose end couldn't be written.
pub(crate) fn close_all(log: &mut dyn FnMut(&str)) {
    let entries: Vec<Entry> = OPEN.with(|open| open.borrow_mut().drain().map(|(_, e)| e).collect());
    for entry in entries {
        if let State::Writing(writing) = entry.state
            && let Err(error) = writing.finish()
        {
            log(&unfinished(&entry.path, "as the run ended", &error));
        }
    }
}

/// Where the next file opened will start counting: what [`abandon_since`]
/// is given, to end only what was opened after it.
pub(crate) fn mark() -> u64 {
    NEXT.load(Ordering::Relaxed)
}

/// Ends, as a panic does, every writer this thread opened since `mark`
/// that's still open: a `'replace'` is thrown away and its old file
/// kept. For a run that stopped with a panic, whose writers no code can
/// reach any more.
pub(crate) fn abandon_since(mark: u64) {
    let abandoned: Vec<Entry> = OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let ids: Vec<u64> = open
            .iter()
            .filter(|(id, entry)| **id >= mark && matches!(entry.state, State::Writing(_)))
            .map(|(id, _)| *id)
            .collect();
        ids.iter().filter_map(|id| open.remove(id)).collect()
    });
    for entry in abandoned {
        if let State::Writing(writing) = entry.state {
            writing.abandon();
        }
    }
}

/// What the log says of a writer whose end couldn't be written `when`.
fn unfinished(path: &str, when: &str, error: &std::io::Error) -> String {
    format!("the end of `{path}` couldn't be written {when}: {error}")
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

/// A `FileError` for `path`, met while doing `verb` to it (`open`,
/// `remove`): its message says ``couldn't remove `notes.txt`: …``.
fn file_error(vm: &Vm<'_>, verb: &str, path: &str, failure: Failure) -> Value {
    failed_doing(vm, &format!("{verb} `{path}`"), path, failure)
}

/// A `FileError` met while doing `verb` from `from` to `to` (``move
/// `a.txt` to `b.txt` ``), whose `path` is the one it's about.
fn two_path_error(
    vm: &Vm<'_>,
    verb: &str,
    from: &str,
    to: &str,
    (failure, side): (Failure, files::Side),
) -> Value {
    let path = match side {
        files::Side::From => from,
        files::Side::To => to,
    };
    failed_doing(vm, &format!("{verb} `{from}` to `{to}`"), path, failure)
}

fn failed_doing(vm: &Vm<'_>, doing: &str, path: &str, failure: Failure) -> Value {
    let error = vm.std_record(
        "FileError",
        &[
            ("path", Value::str(path)),
            ("problem", Value::str(failure.problem.key())),
            ("reason", Value::str(failure.reason)),
            ("doing", Value::str(doing)),
        ],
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
        Ok(files::Opened { file, .. }) => opened(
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
        Err(failure) => file_error(vm, "open", &path, failure),
    })
}

/// `FileWriter.open(path, mode)`.
fn open_writer(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    let opening = match vm.arg(args, 1).as_str() {
        "create" => Opening::Create,
        "replace" => Opening::Replace,
        "append" => Opening::Append,
        _ => return Err(wrong("a `WriteMode` that isn't one")),
    };
    Ok(match files::open(&path, opening) {
        Ok(files::Opened { file, replacing }) => {
            let out = if opening == Opening::Append {
                Out::Whole(file)
            } else {
                Out::Held(BufWriter::with_capacity(BUFFER, file))
            };
            opened(
                vm,
                "FileWriter",
                path,
                State::Writing(Writing { out, replacing }),
            )
        }
        Err(failure) => file_error(vm, "open", &path, failure),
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
        State::Writing(writing) => writing.write(&data).map_err(|e| (path.to_string(), e)),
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
        State::Writing(writing) => writing.flush().map_err(|e| (path.to_string(), e)),
        _ => Ok(()),
    })?;
    Ok(match flushed {
        Ok(()) => Value::Null,
        Err((path, error)) => write_error(vm, &path, &error),
    })
}

/// `file.close()`, for either kind: writes out what a writer held back
/// and puts a `'replace'` in place, and releases the file. Closing a
/// closed file does nothing. It can't fail, so a failure (which `flush`
/// would have reported) is logged; a replacement that failed leaves the
/// old file.
fn close(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let id = id_of(vm, args)?;
    let at = vm.caller();
    let at = format!("{}:{}:{}", at.file, at.line, at.column);
    let ended = OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let entry = open.get_mut(&id)?;
        if matches!(entry.state, State::Closed(_)) {
            return None;
        }
        match std::mem::replace(&mut entry.state, State::Closed(at)) {
            State::Writing(writing) => Some((entry.path.clone(), writing)),
            _ => None,
        }
    });
    if let Some((path, writing)) = ended
        && let Err(error) = writing.finish()
    {
        vm.log(
            skate_log::Level::Warning,
            &unfinished(&path, "as it was closed", &error),
        );
    }
    Ok(Value::Null)
}

/// `File.remove(path, recursive)`.
fn remove(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    let recursive = vm.arg(args, 1).as_bool();
    Ok(match files::remove(&path, recursive) {
        Ok(()) => Value::ok(Value::Null),
        Err(failure) => file_error(vm, "remove", &path, failure),
    })
}

/// `File.createFolder(path)`.
fn create_folder(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    Ok(match files::create_folder(&path) {
        Ok(()) => Value::ok(Value::Null),
        Err(failure) => file_error(vm, "create the folder", &path, failure),
    })
}

/// `File.list(folder, recursive)`.
fn list(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let folder = vm.arg(args, 0).as_str().to_string();
    let recursive = vm.arg(args, 1).as_bool();
    Ok(match files::list(&folder, recursive) {
        Ok(names) => Value::ok(Value::array(names.into_iter().map(Value::str).collect())),
        Err(files::ListFailure::Open(failure)) => file_error(vm, "list", &folder, failure),
        Err(files::ListFailure::Read(reason)) => read_error(vm, &folder, reason),
    })
}

/// `File.inspect(path)`: a `FileDetails`, or `null` when nothing is there.
fn inspect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    Ok(match files::inspect(&path) {
        Ok(None) => Value::ok(Value::Null),
        Ok(Some(details)) => Value::ok(vm.std_record(
            "FileDetails",
            &[
                ("kind", Value::str(details.kind.key())),
                (
                    "size",
                    Value::Int(i64::try_from(details.size).unwrap_or(i64::MAX)),
                ),
                ("modified", Value::Int(details.modified)),
            ],
        )),
        Err(failure) => file_error(vm, "inspect", &path, failure),
    })
}

/// `File.createTemporaryFolder(inside)`: the new folder's path.
fn create_temporary_folder(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let inside = vm.arg(args, 0).as_str().to_string();
    Ok(match files::create_temporary_folder(&inside) {
        Ok(made) => Value::ok(Value::str(made)),
        Err(failure) => file_error(vm, "make a temporary folder in", &inside, failure),
    })
}

/// `File.move(from, to, replace)`.
fn move_path(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let from = vm.arg(args, 0).as_str().to_string();
    let to = vm.arg(args, 1).as_str().to_string();
    let replace = vm.arg(args, 2).as_bool();
    Ok(match files::move_path(&from, &to, replace) {
        Ok(()) => Value::ok(Value::Null),
        Err(failed) => two_path_error(vm, "move", &from, &to, failed),
    })
}

/// `File.copy(from, to, replace)`.
fn copy(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let from = vm.arg(args, 0).as_str().to_string();
    let to = vm.arg(args, 1).as_str().to_string();
    let replace = vm.arg(args, 2).as_bool();
    Ok(match files::copy_file(&from, &to, replace) {
        Ok(()) => Value::ok(Value::Null),
        Err(failed) => two_path_error(vm, "copy", &from, &to, failed),
    })
}
