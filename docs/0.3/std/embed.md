# @skate.embed

```sk8
import @skate.embed [EmbeddedFile, embedFile, embedFolder];
```

Files made part of the program: a stylesheet, a script, an icon, a
test's sample picture, a folder of pages.
`import @skate.embed [embedFile, embedFolder];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`EmbeddedFile`](#EmbeddedFile) · [`contents`](#EmbeddedFile.contents) · [`embedFile`](#embedFile) · [`embedFolder`](#embedFolder) · [`hash`](#EmbeddedFile.hash) · [`name`](#EmbeddedFile.name) · [`path`](#EmbeddedFile.path)

**An embedded file is part of the program's source, and is read when
the program is compiled.** `skate serve` on a project compiles it
each time it starts, and `skate build` compiles it once, so a built
`.sk8r` holds the file's bytes and never opens it again, even when a
copy lies beside it. That is the one rule: a missing file is a
`skate check` error whether or not anything will be built, never a
404 or a failure when the program runs. From a `.sk8r`, a top-level
`embedFile` or `embedFolder` does no I/O when the program loads.

## Recipes {#recipes}

#### Embedded files {#embedded-files}

With `assets/site.css` in the project's folder (this example needs
it, so it isn't checked here):

```text
import @skate.embed [embedFile];

constant stylesheet = embedFile('assets/site.css');
```

- **The path is written out in quotes in the call** (E0650): the
  compiler has to see which file, so a name holding the path, a
  concatenation or a parameter is refused, as is `embedFile` used as
  a value. `embedFile` is recognised by which definition it is, as
  `sql` is, so renaming it on import keeps working. The call may
  appear anywhere an expression can, and two calls naming one file
  share it.
- **Whatever is embedded ships with the program**, in the clear:
  embed only what you'd publish. Embedding needs no capability, since
  a package can only embed files from its own folder, which its hash
  pins.
- **A changed file is picked up when the program is next compiled**:
  under the development profile the server watches embedded files
  with the code and rebuilds when one changes, and **watches a
  pattern, not the file it last matched**, so a new build's file is
  picked up with no restart
  ([*Development mode*](../tools/serve.md#development)); in
  production, reload or restart the server after editing one, as
  after editing code.
- **(later):** a `.sk8r` that leaves out an embedded file no code can
  reach.

#### Which paths are read {#paths}

**The path starts from the folder that holds `skate.toml`** (a
package's own folder, for a package's files), with `/` between its
parts on every computer.

- **Refused by their text** (E0652): an absolute path, `..`, `.` and
  empty parts, `\` (the fix swaps it for `/`), a leading `./` (the
  fix removes it), and any part starting with `.` (`.env`, `.git`).
- **Refused on disk:** a file that isn't there (E0651, which says
  where it is when it's under `src/` instead, or what the folder
  holds), **a name whose capitals differ from the file's, on every
  computer**, so a laptop that finds `Logo.png` for `logo.png` can't
  pass what a Linux build fails (E0651, fixed mechanically), a folder
  or a symbolic link anywhere on the way (E0653), and a file over
  64 MB (E0654). A file over 4 MB is embedded with a warning (L0013).

**A path may be a pattern that matches exactly one file**, for a
frontend build (Vite, webpack, esbuild) that puts a content hash in
each name: `embedFile('assets/app.*.css')` embeds
`assets/app.3f9a1c.css`, and the code doesn't change when the next
build writes `app.8b2e07.css`. **`*` stands for any characters, none
included, within one part of the path, never `/`**, in any part
(`'build/*/main.js'`); there's no `**` (E0652, whose fix uses one
`*`), `?` or character class, which are taken as written. The folder
before the first `*` is found by the path rules above, and the file
matched is then read by them all, so a `.`-name, a folder or a link
that matches is refused as it would be written out. **No match** is
an error listing what the folder holds, which names the folder when
the file is one below and `*` would have had to cross `/` (E0766);
**more than one** lists them, with a help that a previous build's
file may remain (E0767). Two calls with one pattern share the file.

#### Embedding a folder {#folders}

**`embedFolder` embeds every file under a folder**, in the folders
below it too, for files the program uses as a set: a site's pages,
a version of its documentation. With `docs/` in the project's folder
(this example needs it, so it isn't checked here):

```text
import @skate.embed [embedFolder];

constant pages = embedFolder('docs');
```

- **The folder's path is written out in quotes** (E0650), from the
  folder that holds `skate.toml`, and is refused by its text as a
  file's path is (E0652). It can't be a pattern (E0652): a pattern
  is for one file whose name a build changes, which `embedFile`
  takes.
- **Each file is an `EmbeddedFile`**, whose `path` starts from the
  folder that holds `skate.toml` (`'docs/guide/start.md'`) and whose
  `name` is its last part (`'start.md'`). **They're ordered by
  `path`, compared byte by byte**, so `docs/a-b.md` comes before
  `docs/a/z.md`, since `-` comes before `/`.
- **Each file is read by the rules for a file's path**
  ([*Which paths are read*](#paths)): a symbolic link anywhere under
  the folder is refused (E0653), names keep their capitals as they
  are on disk, and each file may be 64 MB at most (E0654), with a
  warning over 4 MB (L0013).
- **A name starting with `.` anywhere under the folder is an error**
  that names it (E0652), so a secret or a tool's data can't ship by
  accident; remove it, or move it out of the folder. macOS's Finder
  writes a `.DS_Store` into folders it opens.
- **A folder that isn't there** is an error (E0651), as is **a path
  that names a file** (E0657, whose help uses `embedFile`) and **a
  folder with no files** in it or below it (E0658).
- **Two calls naming one folder share its files.** Under the
  development profile the server watches the whole folder, so a
  file added, removed or edited under it is picked up with no
  restart.

## Types {#types}

### EmbeddedFile {#EmbeddedFile}

```sk8
type EmbeddedFile = opaque(EmbeddedFileData)
```

A file that is part of the program. Only [`embedFile`](#embedFile) and
[`embedFolder`](#embedFolder) make one.

#### path {#EmbeddedFile.path}

```sk8
property path = (self: EmbeddedFile): string
```

The path of the file read, from the folder that holds `skate.toml`:
`'assets/site.css'` as written, or `'assets/app.3f9a1c.css'` for the
pattern `'assets/app.*.css'`.

#### name {#EmbeddedFile.name}

```sk8
property name = (self: EmbeddedFile): string
```

The last part of `path`, the file's own name: `'app.3f9a1c.css'`.
Known when the program is compiled, so `` `/{css.name}` `` is a fixed
route path for `addFile`.

#### contents {#EmbeddedFile.contents}

```sk8
property contents = (self: EmbeddedFile): bytes
```

The file's bytes, exactly as they were on disk: no line-ending
conversion, no trimming. Text is `string(file.contents)`.

#### hash {#EmbeddedFile.hash}

```sk8
property hash = (self: EmbeddedFile): bytes
```

The SHA-256 of `contents`, 32 bytes, worked out when the program was
compiled: `stylesheet.hash.toHex()`.

## Functions and constants {#functions-and-constants}

### embedFile {#embedFile}

```sk8
constant embedFile = (path: string): EmbeddedFile
```

The file at `path`, made part of the program when it's compiled.
`path` is written out in quotes, from the folder that holds
`skate.toml` (a package's own folder, in a package), with `/` between
its parts: `embedFile('assets/site.css')`. A file that isn't there is
an error from `skate check`. Its name must match the file's exactly,
capitals included, and it can't be outside the project, start with
`.`, or be a link.

For a file whose name a build changes, `path` may be a pattern that
matches exactly one file: `embedFile('assets/app.*.css')`, where `*`
stands for any characters within one part of the path, never `/`.
No match, or more than one, is an error from `skate check`. The
file's own documentation has every rule.

### embedFolder {#embedFolder}

```sk8
constant embedFolder = (path: string): EmbeddedFile[]
```

Every file under the folder at `path`, in the folders below it too,
made part of the program when it's compiled, ordered by their `path`
compared byte by byte. `path` is written out in quotes, from the
folder that holds `skate.toml`, by the rules of [`embedFile`](#embedFile)'s path:
`embedFolder('docs')`. Each file's `path` starts from that folder
too, as `'docs/guide/start.md'`.

A folder that isn't there, holds no files, or holds a name starting
with `.` anywhere under it is an error from `skate check`, as is a
pattern: use [`embedFile`](#embedFile) for one file. The file's own documentation
has every rule.

Source: `packages/skate/embed.sk8`
