# @skate.embed

```sk8
import @skate.embed [EmbeddedFile, embedFile, embedFiles];
```

Needs no [permissions](../tools/permissions.md).

Files that are made part of the program: a stylesheet, a script, an
icon, a test's sample picture, or a site's pages.
`import @skate.embed [embedFile, embedFiles];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`EmbeddedFile`](#EmbeddedFile) · [`contents`](#EmbeddedFile.contents) · [`embedFile`](#embedFile) · [`embedFiles`](#embedFiles) · [`hash`](#EmbeddedFile.hash) · [`name`](#EmbeddedFile.name) · [`path`](#EmbeddedFile.path) · [`toHashedPath`](#EmbeddedFile.toHashedPath)

**An embedded file is part of the program's source. Skate reads it
when it compiles the program.** `skate serve` on a project compiles
the program each time it starts. `skate build` compiles it once, so a
built `.sk8r` holds the file's bytes and never opens the file again,
even when a copy is beside it. A missing file is always a
`skate check` error, whether or not you build anything. It's never a
404 or a failure when the program runs. From a `.sk8r`, a top-level
`embedFile` or `embedFiles` does no I/O when the program loads.

## Recipes {#recipes}

#### Embedded files {#embedded-files}

With `assets/site.css` in the project's folder (this example needs
it, so it isn't checked here):

```text
import @skate.embed [embedFile];

constant stylesheet = embedFile('assets/site.css');
```

- **Write the path in quotes in the call** (E0650), because the
  compiler has to see which file it is. A name that holds the path, a
  concatenation, or a parameter is refused, and so is `embedFile` used
  as a value. The compiler recognises `embedFile` by its definition,
  as it does `sql`, so you can rename it on import. The call can be
  anywhere an expression can. Two calls that name one file share it.
- **Whatever you embed ships with the program, unencrypted**, so embed
  only what you would publish. Embedding needs no permission, because
  a package can only embed files from its own folder, and the
  package's hash fixes their contents.
- **A changed file takes effect when the program is next compiled.**
  Under the development profile, the server watches embedded files
  with the code, and rebuilds when one changes. It **watches a
  pattern, not the file that the pattern last matched**, so it uses a
  new build's file with no restart
  ([*Development mode*](../tools/serve.md#development)). In
  production, reload or restart the server after you edit an embedded
  file, as after you edit code.
- **(later):** a `.sk8r` that leaves out an embedded file that no code
  can reach.

#### Which paths are read {#paths}

**The path starts from the folder that holds `skate.toml`** (or a
package's own folder, for a package's files). It has `/` between its
parts on every computer.

- **Refused because of the path's text** (E0652): an absolute path,
  `..`, `.` and empty parts, `\` (the fix replaces it with `/`), a
  leading `./` (the fix removes it), and any part that starts with `.`
  (`.env`, `.git`).
- **Refused because of what is on disk:** a file that isn't there
  (E0651, which says where the file is when it's under `src/` instead,
  or what the folder holds), a folder or a symbolic link anywhere on
  the way (E0653), and a file over 64 MB (E0654). A file over 4 MB is
  embedded with a warning (L0013).
- **Also refused: a name whose capitals differ from the file's, on
  every computer** (E0651, with an automatic fix). Otherwise a laptop
  that finds `Logo.png` for `logo.png` would accept a path that a
  Linux build refuses.

#### Patterns {#patterns}

**A path can be a pattern.** `embedFile` takes a pattern that matches
exactly one file. Use it for a frontend build (Vite, webpack, or
esbuild) that puts a content hash in each name.
`embedFile('assets/app.*.css')` embeds `assets/app.3f9a1c.css`, and
the code doesn't change when the next build writes `app.8b2e07.css`.
`embedFiles` takes a pattern that matches any number of files
([*Embedding several files*](#file-sets)).

- **`*` matches any characters within one part of the path, or none,
  but never `/`.** You can use it in any part (`'build/*/main.js'`).
- **`**`, written as a whole part, matches any number of folders, or
  none.** `'docs/**/*.md'` matches `docs/index.md`,
  `docs/language/records.md`, and `docs/learn/first-app/hello.md`. A
  trailing `**` (`'docs/**'`) matches every file below the folder.
  `**` inside a part (`'docs/**.md'`) is refused (E0652), with the fix
  `'docs/**/*.md'`, because tools disagree on what it means there. `?`
  and character classes aren't special, and match only themselves.
- **`*` and `**` never match a name that starts with `.`**, and a part
  written with one is refused by its text. So `.DS_Store`, `.git/`,
  and similar names are never embedded, and give an error only if the
  path names one.
- **A pattern matches files, not folders.** The path rules above apply
  to the folder before the first `*`, and then to each file that the
  pattern matches. So if the pattern matches a link, or `**` would go
  into one, the link is refused as it would be if you wrote it out
  (E0653).
- **If a pattern matches no file**, the error lists what the folder
  before the first `*` holds. When the file is there but `*` would
  have to match a `/`, the error names the folder below (E0766).
- **If a pattern for `embedFile` matches more than one file**, the
  error lists them. Its help says that a previous build's file may
  remain, or that `embedFiles` takes them all (E0767). Two calls with
  one pattern share the files.

#### Embedding several files {#file-sets}

**`embedFiles` embeds every file that a pattern matches, and the
pattern must match at least one.** Use it for files that the program
uses as a set, such as a site's pages or a version of its
documentation. With `docs/` in the project's folder (this example
needs it, so it isn't checked here):

```text
import @skate.embed [embedFiles];

constant pages = embedFiles('docs/**/*.md');
```

- **Write the pattern in quotes** (E0650), from the folder that holds
  `skate.toml`, by the rules of [*Patterns*](#patterns). A path with
  no `*` embeds that one file. A folder's path is refused (E0653),
  with the fix `embedFiles('docs/**')`, which embeds every file under
  it.
- **Each file is an `EmbeddedFile`.** Its `path` starts from the
  folder that holds `skate.toml` (`'docs/guide/start.md'`), and its
  `name` is the last part (`'start.md'`). **The files are in order of
  `path`, compared byte by byte**, so `docs/a-b.md` comes before
  `docs/a/z.md`, because `-` comes before `/`.
- **The rules for a file's path apply to each file**
  ([*Which paths are read*](#paths)). Names keep the capitals that
  they have on disk. Each file can be 64 MB at most (E0654), with a
  warning over 4 MB (L0013).
- **Under the development profile, the server watches the pattern.**
  If you add, edit, or remove a file that it matches, in a new folder
  too, the server uses the change with no restart.
- **To serve each file at its own path**, such as a frontend build's
  output, give the set to
  [`routes.addFiles`](http.md#Routes.addFiles), which adds a route for
  each file.

## Types {#types}

### EmbeddedFile {#EmbeddedFile}

```sk8
type EmbeddedFile = opaque(EmbeddedFileData)
```

A file that is part of the program. Only [`embedFile`](#embedFile) and
[`embedFiles`](#embedFiles) make one.

#### path {#EmbeddedFile.path}

```sk8
property path = (self: EmbeddedFile): string
```

The path of the file that was read, from the folder that holds
`skate.toml`: `'assets/site.css'` as written, or
`'assets/app.3f9a1c.css'` for the pattern `'assets/app.*.css'`.

#### name {#EmbeddedFile.name}

```sk8
property name = (self: EmbeddedFile): string
```

The last part of `path`, which is the file's own name:
`'app.3f9a1c.css'`. It's known when the program is compiled, so
`` `/{css.name}` `` is a fixed route path for `addFile`.

#### contents {#EmbeddedFile.contents}

```sk8
property contents = (self: EmbeddedFile): bytes
```

The file's bytes, exactly as they were on disk, with no line-ending
conversion and no trimming. For text, use `string(file.contents)`.

#### hash {#EmbeddedFile.hash}

```sk8
property hash = (self: EmbeddedFile): bytes
```

The SHA-256 of `contents`, 32 bytes, worked out when the program was
compiled: `stylesheet.hash.toHex()`.

#### toHashedPath {#EmbeddedFile.toHashedPath}

```sk8
constant toHashedPath = (self: EmbeddedFile, prefix: string = '/'): ResourceUrl
```

A path to serve the file at that contains its hash, so that a browser
can keep the file permanently. The path is `prefix`, then the file's
`name` with the first 12 hex digits of its `hash` before the
extension. For `site.css`, `css.toHashedPath()` is
`/site.3d024a6cf3d4.css`, and `font.toHashedPath('/fonts/')` is
`/fonts/Myna-Regular.fcaed87c5f56.woff2`. The path changes whenever
the bytes do. So a browser that was told to keep the file
(`immutable = true`) still asks for a new version. The same call names
the file in the routes and in the page:

```text
constant css = embedFile('assets/site.css');

constant pages = Routes.create()
    .addFile(`{css.toHashedPath()}`, css, immutable = true)
    .finish();
constant page = Page.create().addStylesheet(`{css.toHashedPath()}`);
constant head = html`<link rel="stylesheet" href="{css.toHashedPath()}" />`;
```

- **The path is a [`ResourceUrl`](html.md#ResourceUrl)**, so you can
  use it directly in a template's `<link href>` or `<script src>`.
  [`addFile`](http.md#Routes.addFile)'s `path` and
  [`Page`](html.md#Page)'s helpers need text, so write it in a text
  template there, `` `{css.toHashedPath()}` ``. `skate check` reads
  that as the path, as it reads `` `/{css.name}` ``.
- **The hash goes before the last `.`**: `app.min.js` becomes
  `app.min.3d024a6cf3d4.js`, and `archive.tar.gz` becomes
  `archive.tar.3d024a6cf3d4.gz`. If a name has no `.`, the hash goes
  at the end: `LICENSE` becomes `LICENSE.3d024a6cf3d4`. A name that
  ends with `.` (`notes.`) is refused, because its extension would be
  empty.
- **The path is made from `name`, not `path`.** The folders come from
  `prefix`, which is `/`, or folders that start and end with `/`
  (`'/fonts/'`), with no empty part, `.`, or `..`. Two files with one
  name in different folders differ by their hash.
- **The prefix and the name can hold only ASCII letters and digits,
  `-`, `.`, `_`, `~`, and `/`.** A path never escapes these, and they
  have no meaning in a route pattern, so the path works as a route as
  it's written.
- **Anything else is refused.** `skate check` refuses a prefix written
  in quotes (E0784), or a file that it can trace to its `embedFile`
  (E0785). Otherwise it's a panic, which happens as the program loads
  for a top-level constant.

If another file names this one, as a stylesheet's `url(…)` names a
font, the path written there doesn't change. Serve the file at that
path, without `immutable`.

## Functions and constants {#functions-and-constants}

### embedFile {#embedFile}

```sk8
constant embedFile = (path: string): EmbeddedFile
```

The file at `path`, made part of the program when it's compiled. Write
`path` in quotes, from the folder that holds `skate.toml` (a package's
own folder, in a package), with `/` between its parts:
`embedFile('assets/site.css')`. A file that isn't there is an error
from `skate check`. The name must match the file's exactly, capitals
included. The file can't be outside the project, start with `.`, or be
a link.

If a build changes the file's name, `path` can be a pattern that
matches exactly one file: `embedFile('assets/app.*.css')`. `*` matches
any characters within one part of the path, never `/`, and `**`, as a
whole part, matches any number of folders. If the pattern matches no
file, or more than one, it's an error from `skate check`. [`embedFiles`](#embedFiles)
takes every file that a pattern matches. The documentation at the top
of this file has every rule.

### embedFiles {#embedFiles}

```sk8
constant embedFiles = (pattern: string): EmbeddedFile[]
```

Every file that `pattern` matches, made part of the program when it's
compiled. There must be at least one. The files are in order of their
`path`, compared byte by byte. Write `pattern` in quotes, from the
folder that holds `skate.toml`, by the rules of [`embedFile`](#embedFile)'s path:
`embedFiles('docs/**/*.md')`. `**` matches any number of folders, or
none, and `*` matches any characters within one part of the path.
Neither matches a name that starts with `.`, so a `.DS_Store` or a
`.git` folder is never embedded. Each file's `path` also starts from
the folder that holds `skate.toml`, as in `'docs/guide/start.md'`.

A pattern that matches no file is an error from `skate check`, and so
is a folder's path. `embedFiles('docs/**')` embeds every file under
the folder. The documentation at the top of this file has every rule.

Source: `packages/skate/embed.sk8`
