# @skate.io

## Standard output and error {#print}

**`@skate.io`** has the process's standard output and standard error, as **`stdout`** and **`stderr`**, and **`print`**: `import @skate.io [print, stdout, stderr];`.

- **`print(text)` writes `text` and a newline to standard output**, with nothing to check: it returns `void`, and takes a `string` only, so `print(count)` is an error whose fix is `` print(`{count}`) ``.
- **`stdout` and `stderr` are `Writer`s:** `write(data: bytes)`, `writeLine(text)` and `flush()`, each returning a `Result<void, WriteError>` that says how the write went. **`Writer` is a requirement** ([Requirements and abstract types](../language/records.md#requirements)) a program's own type can meet by providing `write` and `flush`; `writeLine` comes with it. A function that takes a `Writer` writes to standard output, standard error or a type of the program's own alike.
- **Standard output is line-buffered and standard error isn't buffered**, everywhere, with no look at whether either is a terminal: a write appears once its line is whole (or on `flush`, or as the run ends), in the order it was written. A line written to either is never split by a log entry, which is written a whole entry at a time under the same lock.
- **A reader that has gone** (`skate run export | head`) **stops the run quietly**, with no report, and the process ends as by SIGPIPE, as command-line tools do: through `print` or `stdout.write`, it's never a failure the script has to handle. Any other failed write (a full disk behind a redirect) is a `WriteError`, and from `print`, a panic.
- **In the server** they work too, beside the log rather than in it: `print` is for debugging, and `log` is what an operator reads.
- `stdin`, an in-memory buffer and the adapters over a reader or writer are **(later)**; files are below.

## Files {#files}

**`@skate.io`** opens, reads, writes and removes files: `import @skate.io [FileReader, FileWriter, File];`. Saving an upload under a name the app makes, and reading it back:

<!-- fragment: `picture` comes from the surrounding handler, and the function returns a `Result` -->
```sk8
// Never the name the visitor's browser sent: a random one, which
// `'create'` refuses to write over.
constant id = bytes.generateRandom(16).toHex();
constant file = try FileWriter.open(`uploads/{id}`, 'create');
defer file.close();
try file.write(picture);
try file.flush();

constant stored = try (try FileReader.open(`uploads/{id}`)).readAll();
```

- **`FileWriter.open(path, mode)` says what happens to a file that's already there**, and has no default. Each mode is safe when runs (two requests, a request and a script) race for one file:
  - **`'create'`** refuses it: the `OpenError` says it already exists. The check and the making are one step for the operating system (`O_EXCL`), so of two runs making one name exactly one wins, and the other can choose another name.
  - **`'replace'`** writes a hidden file beside it and **renames that over it when the writer is closed**, or when the run ends. The rename is atomic, so a reader sees the old file or the whole new one, never part; of two runs replacing one file, the file ends as exactly one's; and **a run that panics leaves the old file, and no hidden file**. Until the writer is closed, reading the path gives the old file, in the same run too. (`'truncate'` was its old name, and the fix says so.)
  - **`'append'`** writes after what it holds, **handing each `write` to the operating system whole**, at once and held back across none, so a `writeLine` stays a whole line when runs append to one log; the order between runs is the scheduler's.

  Each makes the file when there's none, readable and writable by its owner only; the folder it goes in must exist.
- **Files are bytes**, as a body is: `write(data: bytes)`, and a `FileWriter` is a **`Writer`**, so `writeLine(text)` works too. A writer holds back up to 8 KiB, except under `'append'`; **`flush()`** writes it out and says whether that worked, as a `WriteError`.
- **A `FileReader` is a `LineReader`**, a requirement that extends **`Reader`**. `read(limit)` gives up to `limit` bytes, or `null` at the end (a `limit` below 1 panics); **`readAll()`**, which every `Reader` has, gives everything left as `bytes`; **`readLine()`** gives the next line as text without its `\n` or `\r\n`, or `null` at the end, and the last line needs no ending. A line that isn't UTF-8 is a `ReadError` naming the byte it's at (`it isn't UTF-8 at byte 1024`), and the next call goes on after it; a line over 1 MiB is a `ReadError` too.
- **`close()` releases a file and can't fail**, so it's deferred: `defer file.close();`, and `try file.flush();` reports the last write's failure (one met by `close` anyway is logged, and a `'replace'` it couldn't finish leaves the old file). Closing again does nothing; reading or writing after `close` panics, naming where it was closed. A file left open is closed when the run (the request, the test, the script) ends, and what its writer held back is written and a `'replace'` put in place, unless the run panicked.
- **A file belongs to the run that opened it**, so a top-level constant can't hold one; `file.path` is the path as the program wrote it.
- **`File.remove(path)`** removes a file, and is a `RemoveError` for one that isn't there or for a folder. A symbolic link is removed itself, never what it points at.
- **Opening a file, or removing one, needs the `files` capability** in a package ([Packages](../tools/packages.md)); reading or writing one the app opened needs nothing.
- Making folders, listing them, renaming, permissions other than the owner's, and reading a whole file in one call are **(later)**.
