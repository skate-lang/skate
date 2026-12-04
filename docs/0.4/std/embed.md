# @skate.embed

```sk8
import @skate.embed [EmbeddedFile, embedFile, embedFiles];
```

Needs no [grants](../tools/grants.md).

Files made part of the program: a stylesheet, a script, an icon, a
test's sample picture, a site's pages.
`import @skate.embed [embedFile, embedFiles];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`EmbeddedFile`](#EmbeddedFile) · [`contents`](#EmbeddedFile.contents) · [`embedFile`](#embedFile) · [`embedFiles`](#embedFiles) · [`hash`](#EmbeddedFile.hash) · [`name`](#EmbeddedFile.name) · [`path`](#EmbeddedFile.path) · [`toHashedPath`](#EmbeddedFile.toHashedPath)

**An embedded file is part of the program's source, and is read when
the program is compiled.** `skate serve` on a project compiles it
each time it starts, and `skate build` compiles it once, so a built
`.sk8r` holds the file's bytes and never opens it again, even when a
copy lies beside it. That is the one rule: a missing file is a
`skate check` error whether or not anything will be built, never a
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

#### Patterns {#patterns}

**A path may be a pattern.** `embedFile` takes one that matches
exactly one file, for a frontend build (Vite, webpack, esbuild) that
puts a content hash in each name: `embedFile('assets/app.*.css')`
embeds `assets/app.3f9a1c.css`, and the code doesn't change when the
next build writes `app.8b2e07.css`. `embedFiles` takes one that
matches any number of files
([*Embedding several files*](#file-sets)).

- **`*` stands for any characters, none included, within one part of
  the path, never `/`**, in any part (`'build/*/main.js'`).
- **`**`, written as a whole part, stands for any number of folders,
  none included**: `'docs/**/*.md'` matches `docs/index.md`,
  `docs/language/records.md` and `docs/learn/first-app/hello.md`,
  and a trailing `**` (`'docs/**'`) matches every file below. `**`
  inside a part (`'docs/**.md'`) is refused (E0652), with the fix
  `'docs/**/*.md'`, since tools disagree on what it means there.
  There's no `?` or character class, which are taken as written.
- **`*` and `**` never match a name starting with `.`, and a part
  written with one is refused by its text, so `.DS_Store`, `.git/`
  and the like are never embedded, and never an error unless the
  path names one.**
- **A pattern matches files, not folders.** The folder before the
  first `*` is found by the path rules above, and each file matched
  is then read by them all, so a link that matches, or that `**`
  would go into, is refused as it would be written out (E0653).
- **No match** is an error listing what the folder before the first
  `*` holds, which names the folder below when the file is there and
  `*` would have had to cross `/` (E0766). **More than one, for
  `embedFile`,** lists them, with a help that a previous build's file
  may remain, or that `embedFiles` takes them all (E0767). Two calls
  with one pattern share the files.

#### Embedding several files {#file-sets}

**`embedFiles` embeds every file a pattern matches, and at least
one**, for files the program uses as a set: a site's pages, a
version of its documentation. With `docs/` in the project's folder
(this example needs it, so it isn't checked here):

```text
import @skate.embed [embedFiles];

constant pages = embedFiles('docs/**/*.md');
```

- **The pattern is written out in quotes** (E0650), from the folder
  that holds `skate.toml`, by the rules of [*Patterns*](#patterns).
  A path with no `*` embeds that one file; a folder's path is
  refused (E0653), with the fix `embedFiles('docs/**')`, every file
  under it.
- **Each file is an `EmbeddedFile`**, whose `path` starts from the
  folder that holds `skate.toml` (`'docs/guide/start.md'`) and whose
  `name` is its last part (`'start.md'`). **They're ordered by
  `path`, compared byte by byte**, so `docs/a-b.md` comes before
  `docs/a/z.md`, since `-` comes before `/`.
- **Each file is read by the rules for a file's path**
  ([*Which paths are read*](#paths)): names keep their capitals as
  they are on disk, and each file may be 64 MB at most (E0654), with
  a warning over 4 MB (L0013).
- **Under the development profile the server watches the pattern**,
  so a file it matches that is added, edited or removed, in a new
  folder too, is picked up with no restart.
- **To serve each file at its own path**, a frontend build's output
  say, give the set to
  [`routes.addFiles`](http.md#Routes.addFiles), which adds a route
  per file.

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

#### toHashedPath {#EmbeddedFile.toHashedPath}

```sk8
constant toHashedPath = (self: EmbeddedFile, prefix: string = '/'): ResourceUrl
```

The path to serve the file at so a browser may keep it for good: its
`name` with the first 12 hex digits of its `hash` before the
extension, after `prefix`. For `site.css`, `css.toHashedPath()` is
`/site.3d024a6cf3d4.css`, and `font.toHashedPath('/fonts/')` is
`/fonts/Myna-Regular.fcaed87c5f56.woff2`. The path changes whenever
the bytes do, so a browser told to keep the file for good
(`immutable = true`) still asks for a new version, and one call names
the file both in the routes and in the page:

```text
constant css = embedFile('assets/site.css');

constant pages = Routes.create()
    .addFile(`{css.toHashedPath()}`, css, immutable = true)
    .finish();
constant page = Page.create().addStylesheet(`{css.toHashedPath()}`);
constant head = html`<link rel="stylesheet" href="{css.toHashedPath()}" />`;
```

- **It's a [`ResourceUrl`](html.md#ResourceUrl)**, so a template's
  `<link href>` or `<script src>` takes it as it is. Where text is
  wanted, [`addFile`](http.md#Routes.addFile)'s `path` or
  [`Page`](html.md#Page)'s helpers, write it in a text template,
  `` `{css.toHashedPath()}` ``: `skate check` reads that as the
  path, as it reads `` `/{css.name}` ``.
- **The hash goes before the last `.`**: `app.min.js` becomes
  `app.min.3d024a6cf3d4.js`, and `archive.tar.gz`
  `archive.tar.3d024a6cf3d4.gz`. A name with no `.` gets it at the
  end: `LICENSE` becomes `LICENSE.3d024a6cf3d4`. A name ending with
  `.` (`notes.`) is refused, since its extension would be empty.
- **It's made from `name`, not `path`**: the folders come from
  `prefix`, which is `/` or folders that start and end with `/`
  (`'/fonts/'`), with no empty part, `.`, or `..`. Two files with
  one name in different folders differ by their hash.
- **The prefix and the name hold only ASCII letters and digits, `-`,
  `.`, `_`, `~`, and `/`**, which a path never escapes and a route
  pattern gives no meaning, so the path is a route's as it's written.
- **Anything else is refused**: by `skate check` for a prefix written
  in quotes (E0784) or a file it can trace to its `embedFile`
  (E0785), and with a panic otherwise, as the program loads for a
  top-level constant.

A file named inside another, such as a font in a stylesheet's
`url(…)`, keeps the path written there: serve it at that path,
without `immutable`.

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
stands for any characters within one part of the path, never `/`,
and `**`, a whole part, for any number of folders. No match, or more
than one, is an error from `skate check`; [`embedFiles`](#embedFiles) takes every
file a pattern matches. The file's own documentation has every rule.

### embedFiles {#embedFiles}

```sk8
constant embedFiles = (pattern: string): EmbeddedFile[]
```

Every file `pattern` matches, made part of the program when it's
compiled, at least one, ordered by their `path` compared byte by
byte. `pattern` is written out in quotes, from the folder that holds
`skate.toml`, by the rules of [`embedFile`](#embedFile)'s path:
`embedFiles('docs/**/*.md')`, where `**` stands for any number of
folders, none included, and `*` for any characters within one part
of the path. Neither matches a name starting with `.`, so a
`.DS_Store` or a `.git` folder is never embedded. Each file's `path`
starts from the folder that holds `skate.toml` too, as
`'docs/guide/start.md'`.

A pattern that matches no file is an error from `skate check`, as is
a folder's path: `embedFiles('docs/**')` embeds every file under it.
The file's own documentation has every rule.

Source: `packages/skate/embed.sk8`
