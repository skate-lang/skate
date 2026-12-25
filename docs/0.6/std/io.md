# @skate.io

```sk8
import @skate.io [
    WriteError,
    Writer,
    Stdout,
    Stderr,
    stdout,
    stderr,
    print,
    ReadError,
    Reader,
    LineReader,
    FileError,
    WriteMode,
    FileReader,
    FileWriter,
    File,
    FileDetails,
];
```

Needs a file in [`[files] read` or `write`](../tools/permissions.md#files)
for [`FileReader.open`](#FileReader.open) and [`File.read`](#File.read), a folder there for
[`File.list`](#File.list), either for [`File.inspect`](#File.inspect), and a file in `write` for
[`FileWriter.open`](#FileWriter.open), [`File.write`](#File.write) and [`File.remove`](#File.remove), or a folder there
for [`File.createFolder`](#File.createFolder) and [`File.createTemporaryFolder`](#File.createTemporaryFolder).
[`File.move`](#File.move) needs both its paths in `write`, and [`File.copy`](#File.copy) its
`from` in either and its `to` in `write`.

Standard output and standard error, files, and `Writer` and
`Reader`, the abstract types that anything you write to or read from
meets.
`import @skate.io [print, stdout, stderr];`
`import @skate.io [FileReader, FileWriter, File];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`File`](#File) · [`File.copy`](#File.copy) · [`File.createFolder`](#File.createFolder) · [`File.createTemporaryFolder`](#File.createTemporaryFolder) · [`File.inspect`](#File.inspect) · [`File.list`](#File.list) · [`File.move`](#File.move) · [`File.read`](#File.read) · [`File.remove`](#File.remove) · [`File.write`](#File.write) · [`FileDetails`](#FileDetails) · [`FileError`](#FileError) · [`FileReader`](#FileReader) · [`FileReader.open`](#FileReader.open) · [`FileWriter`](#FileWriter) · [`FileWriter.open`](#FileWriter.open) · [`LineReader`](#LineReader) · [`ReadError`](#ReadError) · [`Reader`](#Reader) · [`Stderr`](#Stderr) · [`Stdout`](#Stdout) · [`WriteError`](#WriteError) · [`WriteMode`](#WriteMode) · [`Writer`](#Writer) · [`close` (FileReader)](#FileReader.close) · [`close` (FileWriter)](#FileWriter.close) · [`flush` (FileWriter)](#FileWriter.flush) · [`flush` (Stderr)](#Stderr.flush) · [`flush` (Stdout)](#Stdout.flush) · [`print`](#print) · [`read`](#FileReader.read) · [`readAll`](#Reader.readAll) · [`readLine`](#FileReader.readLine) · [`stderr`](#stderr) · [`stdout`](#stdout) · [`write` (FileWriter)](#FileWriter.write) · [`write` (Stderr)](#Stderr.write) · [`write` (Stdout)](#Stdout.write) · [`writeLine`](#Writer.writeLine)

## Recipes {#recipes}

#### Standard output and error {#standard-output}

[`print`](#print) says something: it writes a line on standard output, with
nothing to check. [`stdout`](#stdout) and [`stderr`](#stderr) are [`Writer`](#Writer)s:
`stdout.writeLine(text)` writes to a stream and says how it went.
Code that takes any `Writer` calls it the same way.

- **`Writer` is an abstract type**
  ([Abstract types and functions](../language/records.md#abstract-types)).
  A program's own type can meet it by providing `write` and `flush`,
  and [`Writer.writeLine`](#Writer.writeLine) comes with it. A function that takes a
  `Writer` writes to standard output, standard error, or a type of
  the program's own alike.
- **Standard output is line-buffered and standard error isn't
  buffered**, everywhere. Skate doesn't check whether either is a
  terminal. A write to standard output appears once its line is
  whole (or on `flush`, or when the request, script, or test is
  done). Writes appear in the order they were written, in a
  terminal, a pipe, or a file alike. A log entry never splits a line
  written to either, because the log writes each whole entry to
  standard error under the same lock.
- **A reader that has gone** (`skate run export | head`) **stops the
  script quietly**, with no report. The process ends as by SIGPIPE,
  as command-line tools do. Through `print` or `stdout.write`, this
  is never a failure that the script has to handle. Any other failed
  write (a full disk behind a redirect) is a [`WriteError`](#WriteError), and from
  `print`, a panic.
- **In the server**, they work too, beside the log rather than in
  it: `print` is for debugging, and `log` is what an operator reads.
- `stdin`, an in-memory buffer, and the adapters over a reader or
  writer are **(later)**.

#### Files {#files}

This saves an upload under a name that the app makes, and reads it
back:

```sk8
constant save = (picture: bytes): Result<bytes, Error> => {
    // Never the name the visitor's browser sent: a random one, which
    // `'create'` refuses to write over.
    constant id = bytes.generateRandom(16).toHex();
    try File.write(`uploads/{id}`, picture, 'create');
    return File.read(`uploads/{id}`);
};
```

- **[`File.write`](#File.write) and [`FileWriter.open`](#FileWriter.open) say what happens to a file
  that's already there**, with a [`WriteMode`](#WriteMode) that has no default.
  Each mode is safe when two requests, or a request and a script,
  write to one file at the same time. [`File.write`](#File.write) writes a whole
  file in one step, and a [`FileWriter`](#FileWriter) writes one a piece at a time.
- **Files are bytes**, as a body is: `write(data: bytes)`. A
  [`FileWriter`](#FileWriter) is a [`Writer`](#Writer), so `writeLine(text)` works too. A
  [`FileReader`](#FileReader) is a [`LineReader`](#LineReader), an abstract type that extends
  [`Reader`](#Reader), so it has `read`, [`Reader.readAll`](#Reader.readAll), and `readLine`.
- **`close()` releases a file and can't fail**, so you can defer it:
  `defer file.close();`. `try file.flush();` reports the last
  write's failure. A file left open is closed when the request, the
  test, or the script is done. What its writer has buffered is then
  written, and a `'replace'` put in place, unless the request, test,
  or script panicked.
- **A file belongs to the request, test, or script that opened it**,
  so a top-level constant can't hold one.
- **[`File.read`](#File.read) reads a whole file in one step**, as bytes, with
  nothing to close. For its text, write
  `string(try File.read('notes.txt'))`.
- **[`File.list`](#File.list) lists a folder**, in an order that's the same on
  every computer. With `recursive = true`, it lists everything under
  the folder.
- **[`File.createFolder`](#File.createFolder) makes a folder**, with any missing above it.
  A folder that's already there isn't a failure.
- **[`File.remove`](#File.remove)** removes a file or an empty folder. With
  `recursive = true`, it removes a folder and everything in it. It
  never follows a symbolic link.
- **[`File.move`](#File.move)** moves or renames a file or folder in a single
  step, and **[`File.copy`](#File.copy)** copies a file. Neither replaces what's
  at the new path without `replace = true`.
- **[`File.createTemporaryFolder`](#File.createTemporaryFolder)** makes a folder that's removed
  when the request, script, or test is done.
- **[`File.inspect`](#File.inspect) says what's at a path**: a file or a folder, its
  size, and when it last changed, or `null` when nothing is there.
  It says what was there when it looked, so never use it to decide a
  write: `'create'` looks and makes the file in one step, and
  refuses one that's there.
- **A failure says which kind it is.** A [`FileError`](#FileError)'s `problem` is
  `'missing'` for a file that isn't there, so a program can skip it
  and still stop for anything else. There's no moment between
  looking and reading in which the file could go:

```sk8
// The file's text, or `null` when there's no such file.
constant readIfThere = (path: string): Result<string | null, Error> => {
    constant read = File.read(path);
    if (read is FileError && read.problem == 'missing') {
        return ok(null);
    }
    return string(try read);
};
```

- **Every `File` function, and opening a file by its path, needs the
  `files` permission** in a package
  ([Packages](../tools/packages.md)), and the path in `skate.toml`'s
  `[files]`. Reading or writing a file that the app opened needs
  nothing.
- Permissions other than the owner's, and copying a folder, are
  **(later)**.

## Types {#types}

### Writer {#Writer}

```sk8
type Writer = {
    write: (self: Self, data: bytes) => Result<void, WriteError>,
    flush: (self: Self) => Result<void, WriteError>,
}
```

Somewhere bytes can be written. `write` takes all of `data` or
fails, and `flush` sends on anything buffered.

#### writeLine {#Writer.writeLine}

```sk8
constant writeLine = (self: Writer, text: string): Result<void, WriteError>
```

Writes `text` and a newline to any `Writer`.

### Stdout {#Stdout}

```sk8
type Stdout extends Writer = { … }
```

The process's standard output, [`stdout`](#stdout). It's line-buffered: a write
shows once it ends a line, when `flush` is called, or when the
request, script, or test is done.

#### write {#Stdout.write}

```sk8
constant write = (self: Stdout, data: bytes): Result<void, WriteError>
```

Writes all of `data` to standard output, shown once its line is
whole.

#### flush {#Stdout.flush}

```sk8
constant flush = (self: Stdout): Result<void, WriteError>
```

Shows what's buffered of a line that hasn't ended yet.

### Stderr {#Stderr}

```sk8
type Stderr extends Writer = { … }
```

The process's standard error, [`stderr`](#stderr), where the log goes too. Not
buffered: each write is written at once.

#### write {#Stderr.write}

```sk8
constant write = (self: Stderr, data: bytes): Result<void, WriteError>
```

Writes all of `data` to standard error, at once.

#### flush {#Stderr.flush}

```sk8
constant flush = (self: Stderr): Result<void, WriteError>
```

Does nothing, because standard error buffers nothing. `flush` is
there so that a `Stderr` is a [`Writer`](#Writer).

### Reader {#Reader}

```sk8
type Reader = {
    read: (self: Self, limit: integer) => Result<bytes | null, ReadError>,
}
```

Somewhere bytes are read from, in order, once.

- `read: (self: Self, limit: integer) => Result<bytes | null, ReadError>`: Up to `limit` bytes, or `null` once there are none left. A
  `limit` below 1 panics.

#### readAll {#Reader.readAll}

```sk8
constant readAll = (self: Reader): Result<bytes, ReadError>
```

Reads everything that's left, as bytes: `try file.readAll()`. Every
[`Reader`](#Reader) has it. It can't end early, so there's no `null`. Only the
memory of the request or script that reads limits it.

### LineReader {#LineReader}

```sk8
type LineReader extends Reader = {
    readLine: (self: Self) => Result<string | null, ReadError>,
}
```

A `Reader` that also gives lines.

- `readLine: (self: Self) => Result<string | null, ReadError>`: The next line as text, without its ending (`'\n'` or `'\r\n'`),
  or `null` once there are none left. The last line needs no
  ending. A line that isn't UTF-8 is a `ReadError` that names the
  byte. That line is read past, so the next call gives the line
  after it.

### WriteMode {#WriteMode}

```sk8
type WriteMode = 'create' | 'replace' | 'append'
```

What [`FileWriter.open`](#FileWriter.open) does with a file that's already there. It has
no default. Each mode is safe when two requests, or a request and a
script, write to one file at the same time:

- **`'create'`** refuses it: the [`FileError`](#FileError) says it already exists.
  The operating system checks for the file and makes it in one step
  (`O_EXCL`). So if two make one name, exactly one succeeds, and the
  other can choose another name.
- **`'replace'`** writes a hidden file beside it, and **renames that
  over it when the writer is closed**, or when the request, script,
  or test is done. The rename is atomic, so a reader sees the old
  file or the whole new one, never part. If two replace one file,
  the file ends as exactly one's. **One that panics leaves the old
  file, and no hidden file.** Until the writer is closed, reading
  the path gives the old file, in the same request too.
  (`'truncate'` was its old name, and the fix says so.)
- **`'append'`** writes after what the file holds. It **hands each
  `write` to the operating system whole**, at once, and holds
  nothing back. So a `writeLine` stays a whole line when several
  append to one log. The order between them is the scheduler's.

Each mode makes the file when there's none, and only its owner can
read and write it. The folder it goes in must exist.

### FileReader {#FileReader}

```sk8
type FileReader extends LineReader = {
    getter path: string,
    …
}
```

A file open for reading, from [`FileReader.open`](#FileReader.open).
`defer file.close();` releases it. It's closed anyway when the
request, script, or test is done.

- `getter path: string`: The path as the program wrote it.

#### FileReader.open {#FileReader.open}

```sk8
constant FileReader.open = (path: string): Result<FileReader, FileError>
```

Opens the file at `path` for reading. A relative path starts at the
profile's `workingDirectory` (under `skate test`, the test's own
folder). The path must be in `skate.toml`'s `[files] read` or
`write`.

#### read {#FileReader.read}

```sk8
constant read = (self: FileReader, limit: integer): Result<bytes | null, ReadError>
```

Up to `limit` bytes, or `null` at the end. A `limit` below 1 panics.

#### readLine {#FileReader.readLine}

```sk8
constant readLine = (self: FileReader): Result<string | null, ReadError>
```

The next line as text, without its `\n` or `\r\n`, or `null` at the
end. The last line needs no ending. A line that isn't UTF-8 is a
[`ReadError`](#ReadError) that names the byte it's at, and the next call goes on
after that line. A line over 1 MiB is a `ReadError` too.

#### close {#FileReader.close}

```sk8
constant close = (self: FileReader): void
```

Releases the file now, rather than when the request, script, or test
is done. Reading afterwards panics, and names where the file was
closed. Closing it again does nothing. It can't fail, so it can be
deferred.

### FileWriter {#FileWriter}

```sk8
type FileWriter extends Writer = {
    getter path: string,
    …
}
```

A file open for writing, from [`FileWriter.open`](#FileWriter.open). Writes are held
back and written 8 KiB at a time, except under `'append'`, which
writes each at once. `try file.flush();` writes what's held and says
whether that worked. `defer file.close();` releases the file.

- `getter path: string`: The path as the program wrote it.

#### FileWriter.open {#FileWriter.open}

```sk8
constant FileWriter.open = (path: string, mode: WriteMode): Result<FileWriter, FileError>
```

Opens the file at `path` for writing. `mode` says what happens to
what the file already holds. A relative path starts at the profile's
`workingDirectory` (under `skate test`, the test's own folder). The
path must be in `skate.toml`'s `[files] write`, and the folder it's
in must already exist.

#### write {#FileWriter.write}

```sk8
constant write = (self: FileWriter, data: bytes): Result<void, WriteError>
```

Writes all of `data`. It's buffered with what's waiting, unless the
mode is `'append'`.

#### flush {#FileWriter.flush}

```sk8
constant flush = (self: FileWriter): Result<void, WriteError>
```

Writes out what's buffered, and says whether that worked.

#### close {#FileWriter.close}

```sk8
constant close = (self: FileWriter): void
```

Writes what's buffered, puts a `'replace'` in place, and releases
the file. Writing afterwards panics, and names where the file was
closed. Closing it again does nothing. `flush` is what reports a
failure to write what was buffered, so this can be deferred:
`defer file.close();`, then `try file.flush();`. If such a failure
happens here anyway, it's logged, and a `'replace'` that couldn't be
finished leaves the old file.

### File {#File}

```sk8
type File = native
```

What you do to a file by its path, rather than through an open one.

#### File.remove {#File.remove}

```sk8
constant File.remove = (path: string, recursive: boolean = false): Result<void, FileError>
```

Removes the file at `path`, or the folder when it's empty. With
`recursive`, it removes a folder and everything in it. `path` must
be in `skate.toml`'s `[files] write`: a file there, or anything in a
folder there. The folder that an entry names is never removed,
because the deployment put it there. To empty it, [`File.list`](#File.list) it and
remove each name.

If nothing is there, that's a [`FileError`](#FileError) whose `problem` is
`'missing'`. A folder with something in it, without `recursive`, is
one whose `problem` is `'other'`, so removing more than one thing is
always written in the call. **A symbolic link is removed itself,
never what it points at, and never looked into**, at any depth.

#### File.createFolder {#File.createFolder}

```sk8
constant File.createFolder = (path: string): Result<void, FileError>
```

Makes the folder at `path`, and any folder above it that's missing.
A folder that's already there isn't a failure, so you never need to
look first. Only its owner can use a new folder.

`path` must be a folder that `skate.toml`'s `[files] write` lists,
or be in one. The folder that the entry names may be made, but
nothing above it. With `write = ['target/book/']`, this makes
`target/book` and what's in it, and `target` must be there already.
A file where a folder should be is a [`FileError`](#FileError) whose `problem` is
`'exists'`. A missing folder above the entry's is one whose
`problem` is `'missing'`.

#### File.createTemporaryFolder {#File.createTemporaryFolder}

```sk8
constant File.createTemporaryFolder = (inside: string): Result<string, FileError>
```

Makes a folder inside `inside` with a name that nothing else has,
and returns its path (`uploads/skate-3f9c…`). Use it to keep files
for a while, such as the ones that a program run through
`@skate.command` works on. **It's removed, with everything in it,
when the request, script, or test that made it is done** (in a
server, when the response is made). Removing it never follows a
symbolic link. Only its owner can use it, and its name is random,
from the operating system's generator.

`inside` must be a folder that `skate.toml`'s `[files] write` lists,
or be in one, and must be there. Skate has no temporary folder of
its own, so the deployment chooses where temporary files go. A
process that stops without finishing (a crash, or `kill -9`) leaves
its folder behind.

#### File.move {#File.move}

```sk8
constant File.move = (from: string, to: string, replace: boolean = false): Result<void, FileError>
```

Moves the file or folder at `from` to `to`, in one step: a reader
sees it at one path or the other, never neither. A rename is a move
within a folder. Both paths must be in `skate.toml`'s
`[files] write`, as for [`File.remove`](#File.remove), and a folder needs a folder
entry at both ends. The folder that `to` goes in must exist. A
symbolic link at `from` is moved itself, never what it points at.

Without `replace`, something already at `to` is a [`FileError`](#FileError) whose
`problem` is `'exists'`. The operating system says so in the same
step as the move, so if two move to one name, exactly one succeeds.
With `replace`, a file at `to` is replaced, atomically. A move is
one step only on one filesystem. Across two, it's refused, and the
error says so: it's never done as a copy and a removal instead.

#### File.copy {#File.copy}

```sk8
constant File.copy = (from: string, to: string, replace: boolean = false): Result<void, FileError>
```

Copies the file at `from` to `to`, a piece at a time, so a big file
isn't held whole. `from` must be in `skate.toml`'s `[files] read` or
`write`, and `to` in `write`. The folder that `to` goes in must
exist. A symbolic link at `from` is followed inside the folder entry, as
opening follows it. Only its owner can read and write the copy. This
copies only a file: a folder is a [`FileError`](#FileError) whose `problem` is
`'other'`.

Without `replace`, a file already at `to` is a `FileError` whose
`problem` is `'exists'`, refused in the same step as making the
copy. A copy that fails part way removes what it made. With
`replace`, the copy is written beside `to` and put in its place
whole, as `'replace'` does, so a reader never sees part of it.

#### File.inspect {#File.inspect}

```sk8
constant File.inspect = (path: string): Result<FileDetails | null, FileError>
```

What's at `path`, or `null` when nothing is (opening it would say
`'missing'`). `path` must be in `skate.toml`'s `[files] read` or
`write`, as a file, a folder listed there, or anything in one. A
path that isn't is refused before the disk is looked at, so the
program learns nothing about the rest of the disk.

A symbolic link is followed as opening follows it, so this says what
opening the path would find. A link inside the folder entry is what it
leads to, one whose target is gone is `null`, and one that leads out
of the folder entry is a [`FileError`](#FileError) whose `problem` is `'notAllowed'`.

It says what was there when it looked. **Don't use it to decide a
write**, because something can come or go before the next call. Make
a file with `'create'`, which refuses one that's there. Remove one
with [`File.remove`](#File.remove), whose `problem` says `'missing'` when it's gone.

#### File.read {#File.read}

```sk8
constant File.read = (path: string): Result<bytes, FileError | ReadError>
```

The whole of the file at `path`, as bytes, in one step. It opens the
file, reads to the end, and closes it, so there's nothing to close.
For its text, write `string(try File.read(path))`. It needs what
[`FileReader.open`](#FileReader.open) needs. Only the memory of the request or script
that reads limits it. If a file is too big to hold, read it a line
at a time, through a [`FileReader`](#FileReader).

#### File.write {#File.write}

```sk8
constant File.write = (path: string, data: bytes, mode: WriteMode): Result<void, FileError | WriteError>
```

Writes `data` as the file at `path`, in one step. It opens the file
as [`FileWriter.open`](#FileWriter.open) does with `mode`, writes it, and closes it, so
a `'replace'` is in place when this returns. For text, pass
`bytes(text)`. It needs what [`FileWriter.open`](#FileWriter.open) needs, and the folder
must exist.

`mode` has no default, as for [`FileWriter.open`](#FileWriter.open), so a call that
writes over a file always says so. A `'create'` write that fails
part way removes the file it made, so no part of one is left behind.

#### File.list {#File.list}

```sk8
constant File.list = (path: string, recursive: boolean = false): Result<string[], FileError | ReadError>
```

What's in the folder at `path`, which must be, or be in, a folder
that `skate.toml`'s `[files] read` or `write` lists. Each name is
its path from the folder, and a folder's ends in `/`, as in
`[files]`: listing `docs/` gives `['index.md', 'std/']`. With
`recursive`, what's in each folder comes straight after it:
`['index.md', 'std/', 'std/http/', 'std/http/status.md',
'std/http.md']`.

**The order is the same on every computer.** Each folder's names are
in the order of their characters' code points (so `Z` before `a`,
and a folder `http` before `http.md`), never the disk's order or the
locale's. A name that starts with `.` (`.env`, `.git/`) is left out,
because a folder entry doesn't reach it, unless an entry names it,
such as `'public/.well-known/'`
([`[files]`](../tools/skate-toml/files.md)).

**A symbolic link is never followed.** It's listed by its own name,
without a `/` whatever it leads to, and never looked into, so a
listing can't leave the folder. Opening one follows it only inside a
folder entry, as for any path. A folder that can't be read, or a name that
isn't UTF-8, is a [`ReadError`](#ReadError) for the whole listing. A `path` that
isn't a folder is a [`FileError`](#FileError) whose `problem` is `'other'`.

### FileDetails {#FileDetails}

```sk8
type FileDetails = {
    kind: 'file' | 'folder' | 'other',
    size: integer,
    modified: Timestamp,
}
```

What's at a path, from [`File.inspect`](#File.inspect).

- `kind: 'file' | 'folder' | 'other'`: `'file'`, `'folder'`, or `'other'` for anything else, such as a
  socket or a device.
- `size: integer`: How many bytes a file holds; 0 for anything else.
- `modified: Timestamp`: When what it holds last changed.

## Functions and constants {#functions-and-constants}

### stdout {#stdout}

```sk8
constant stdout
```

The process's standard output: `stdout.writeLine(text)`.

### stderr {#stderr}

```sk8
constant stderr
```

The process's standard error: `stderr.writeLine(text)`.

### print {#print}

```sk8
constant print = (text: string): void
```

Writes `text` and a newline to standard output, with nothing to
check. It returns `void`, and takes a `string` only, so
`print(count)` is an error whose fix is `` print(`{count}`) ``.

If whoever reads the output has gone (`skate run export | head`),
the script stops quietly, as command-line tools do. Any other
failure (a full disk behind a redirect) stops it as a panic does. In
a server, `print` writes to the process's standard output, beside
the log rather than in it. Use `print` for debugging, and `log` for
what the operator reads.

## Errors {#errors}

### WriteError {#WriteError}

```sk8
type WriteError extends Error = {
    target: string,
    reason: string,
    getter message: string,
}
```

Writing failed: `target` is where the bytes were going
(`'standard output'`), and `reason` is what the operating system
said.

### ReadError {#ReadError}

```sk8
type ReadError extends Error = {
    target: string,
    reason: string,
    getter message: string,
}
```

Reading failed: `target` is what was being read (a file's path), and
`reason` is what went wrong. For text that isn't UTF-8, `reason`
names the byte where that starts (`it isn't UTF-8 at byte 1024`).

### FileError {#FileError}

```sk8
type FileError extends Error = {
    path: string,
    problem: 'missing' | 'exists' | 'notAllowed' | 'other',
    reason: string,
    getter message: string,
    …
}
```

Something about a path went wrong, such as opening, listing, or
removing it. `path` is the path as the program wrote it. `problem`
is which kind of problem it is, for code that handles each one
differently. `reason` says why, for a person. For a path that
`skate.toml` doesn't list, `reason` is the line to add. The
`message` says what was being done:
``couldn't remove `notes.txt`: there's no such file``.

- **`'missing'`**: there's no such file, or no such folder for
  [`File.list`](#File.list). For [`FileWriter.open`](#FileWriter.open), there's no folder to put the
  file in.
- **`'exists'`**: `'create'` found a file already there.
- **`'notAllowed'`**: `skate.toml`'s `[files]` doesn't allow it, or
  the path can't be used through it at all. Such a path has a `..`
  part, a symbolic link that leads out of its folder entry, or capitals
  other than the disk's.
- **`'other'`**: anything else, such as a folder where a file was
  meant, or the operating system refusing.

A `FileError` is about the path, and a [`ReadError`](#ReadError) or a [`WriteError`](#WriteError)
is about the bytes. Only `@skate.io` makes one. (`OpenError` and
`RemoveError` were its old names, and the fix says so.)

Source: `packages/skate/io.sk8`
