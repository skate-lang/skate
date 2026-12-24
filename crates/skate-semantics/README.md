# skate-semantics

Name resolution, type checking, and lowering to the typed IR.

## What it's for

`skate-semantics` takes a whole program (a project's files, its
dependencies' files, and the standard library) and decides whether it is
a valid Skate program. It also resolves every name, gives every
expression a type, and lowers every function body to the typed IR
(`src/ir.rs`) that the backends compile. Most of the language's
diagnostics come from this crate: the checker's errors (E02xx–E08xx),
notices (N-codes), and the lints (L-codes) only the checker can find.

Only the checker sees the whole program with types, so this crate also
does other jobs that need a typed program. It holds the documentation
model behind `skate doc`, finds the capabilities that a package needs,
and finds what a program can reach, for `skate build`. It also checks
literal settings (destinations, file grants, commands, profile
parameters) against `skate.toml`.

It is not responsible for:

- parsing or the name rule: `skate-syntax`;
- emitting bytecode: `skate-compile` reads the IR and never sees a
  syntax tree;
- reporting syntax errors: `analyze` parses every file but leaves syntax
  errors to `skate-syntax`'s own diagnostics, which callers collect;
- running anything: `skate-program` and `skate-vm`;
- the lints that don't need types: `skate-lint`.

## Place in the system

```
skate-syntax ──► skate-semantics ──► skate-compile ──► skate-bytecode ──► skate-vm
 (trees)         (Analysis: diagnostics, lints, defs,      (via skate-program)
                  resolutions, types, ir::Module)
```

- **In:** a `Program` (`src/program.rs`): a `Files` table plus a
  `FileInfo` per file (import path, std or not, test file or not, which
  package). `Program::new()` holds only the standard library;
  `Program::load(&Project)` adds a project and its dependencies; tests
  add files directly with `Program::add_file`.
- **Out:** an `Analysis` (`src/lib.rs`): `diagnostics`, `lints`, every
  `Def`, every name's `Resolution`, the `types::Types` table, the IR
  `ir::Module`, and query methods the language server uses
  (`definition_at`, `references`, `type_at`, `symbols`).
- **Workspace dependencies:**
  - `skate-syntax` — parses every file and walks the typed AST;
  - `skate-diagnostics` — the `Diagnostic` every error and lint is;
  - `skate-config` — `skate.toml`, for `Project` and for checking
    literal settings against it (`destinations.rs`, `file_grants.rs`,
    `commands.rs`, `parameters.rs`, `scripts.rs`, `capabilities.rs`);
  - `skate-lock` — `skate.lock`, to find a project's dependencies;
  - `skate-html` — parses `html` and `xml` templates so each interpolation
    is checked against its context (`check/html.rs`, one checker for both);
  - `skate-mf2` — reads message files (`i18n.rs`, `check/i18n.rs`);
  - `skate-route` — checks route patterns written as literals
    (`check/routes.rs`);
  - `skate-duration` — reads durations in profile parameters.
- **Called by:** `skate-compile` and `skate-program` (the pipeline);
  the programs `skate-check`, `skate-build`, `skate-run`, `skate-serve`,
  `skate-test`, `skate-doc`, `skate-package`, and `skate-lsp`;
  `skate-lint`; `skate-conformance`; the `check`, `html_render`, and
  `xml_render` fuzz targets; `skate-explain`'s tests.

## Important pieces

Read them in this order.

1. **`src/lib.rs`** — `analyze`, `Analysis`, `Def`/`DefKind`/`DefId`,
   `Resolution`. `analyze` runs the passes in order; `analyze_std` and
   `analyze_rest` show the order explicitly: collect → look-alike names
   → forms → resolve → cycles → unreachable files → signatures → hooks →
   check bodies → package API (E0221) → symbols → docs → returns →
   entrypoint → scripts → `report_unlowered` (E0800). Read this list
   first, because it shows the structure of the crate.
2. **`src/program.rs`** — `Program`, `FileInfo`, `PackageInfo`,
   `Project` (`Project::discover`, `from_config`, and `load_case`,
   which the corpus harnesses use for a case folder that may have no
   `skate.toml`). `STD_FILES` comes from `build.rs`, which embeds every
   `packages/skate/**/*.sk8` as `@skate.<path>`.
3. **`src/collect.rs`** — every file's top-level definitions and
   imports: the scope each file's code starts from.
4. **`src/resolve.rs`** — walks every body with a stack of scopes and
   applies the no-shadowing rule; records each name's `Resolution`.
   `src/cycles.rs` finds cycles between top-level constants.
5. **`src/types.rs`** — the type interner (`TypeId`, `TypeKind`),
   named type declarations (`TypeDecl`), subtyping (`fits`), and
   display. Types are normalised when interned, so equal types have
   equal ids.
6. **`src/signatures.rs`** — turns type expressions into types: record
   and alias declarations and every top-level function's signature,
   which is always fully annotated. Bodies are checked against these.
7. **`src/hooks.rs`** — the registry of `@name` hooks (`@add`,
   `@compare`, `@get`, `@iterate`, …) the checker looks up for
   operators, indexing, and `for`.
8. **`src/check.rs`** — the body checker. Bidirectional and local: an
   expression is checked against an expected type when its context gives
   one, inferred otherwise; a generic callee's type variables are
   inferred for each call, with lambdas last. The checker lowers to the
   IR while it checks. Each large feature has its own file in
   `src/check/`: `members.rs` (`x.f()`, `Type.f()`, requirements, and
   dispatch), `patterns.rs` (`is`, `match`, exhaustiveness),
   `results.rs` (`Result`, `try`, `??`), `narrowing.rs`, `operators.rs`,
   `indexing.rs`, `conversions.rs`, `type_args.rs` (`$Row: type`),
   `defaults.rs`, `setters.rs`, the template languages (`templates.rs`,
   `html.rs`, `sql.rs`, `regex.rs`, `redis.rs`), and checks of
   standard-library calls with literal arguments (`routes.rs`,
   `pipeline.rs`, `embed.rs`, `i18n.rs`, `websocket.rs`, `refusals.rs`,
   `context_order.rs`).
9. **`src/check_errors.rs`** — one builder function per error code;
   **`src/check_lints.rs`** — one per lint code, which go to
   `Analysis::lints`.
10. **`src/ir.rs`** — the typed IR: `Module`, `Function`, `Stmt`,
    `Expr`/`ExprKind`, `Place`, `PrimOp`. It has ids instead of names,
    implicit subtyping is an explicit `Coerce`, and syntactic sugar is
    written in full. `pretty`, `pretty_files`, and `pretty_where` render
    it for snapshots and `skate build`.
11. **`src/symbols.rs`** — the stable name each function is rendered and
    looked up by (`@skate.array.$Item[].length`, `index.Circle.label`). At
    run time, it is also the key that finds a `native` body.
12. **The supporting analyses**, each a file with a clear header:
    `forms.rs` (rules checked on the tree before types),
    `returns.rs` (every path returns), `entrypoint.rs` (the exported
    `app`), `scripts.rs` (what `skate run` needs of `main`),
    `lookalikes.rs` (confusable names), `reach.rs` (what a program can
    reach, for `skate build`), `capabilities.rs` (what each package's
    code can do), `embed.rs` (`embedFile`), `i18n.rs` (message
    message files), `sql.rs` (the SQL template tokenizer), `docs.rs`, and
    `docs_json.rs` (the documentation model and its versioned JSON),
    `examples.rs` (doc-comment examples, checked), and the literal
    settings checks named above.

## Change recipes

### Add a checker diagnostic

1. Add a builder to `src/check_errors.rs` (or `src/check_lints.rs` for an
   L-code warning) and call it from the check that finds the mistake. Write
   the headline with the reader's own names and types, and give a suggested
   fix with edits when there is one.
2. Write `crates/skate-diagnostics/codes/E0xxx.md` (or `L00xx.md`) with **Wrong** and
   **Right** examples; `skate-explain`'s error index test checks the Wrong
   one reports the code and the Right one reports nothing.
3. Add a `rejects/<name>/` case beside the feature in
   `corpus/features/` with `// expect: error E0xxx` (its
   `diagnostics.snap` is written by `make bless`), or a project in
   `corpus/semantic/err/` whose first line is `// expect: E0xxx`.
4. `skate-conformance`'s `suggestions` test applies the fix and checks
   that the diagnostic is gone. Make sure that it passes.
5. Add a line to `CHANGELOG.md`.

### Add a language feature that needs new IR

1. Add the node to `ir::ExprKind` (or `Stmt`/`PrimOp`) and to the
   pretty printer in `src/ir.rs`.
2. Lower to it from the checker in `src/check.rs` or `src/check/*`.
3. Handle it in `skate-compile` (`src/emit.rs`, and `src/liveness.rs`
   if it reads or writes locals). `skate-conformance`'s
   `tests/coverage.rs` fails until a case reaches the new node.
4. Cover it in `corpus/semantic/ok/` (IR and bytecode snapshots) and
   with a feature case in `corpus/features/` that runs it.
5. Document it under `docs/<minor>/language/`, with a case whose
   `// describes:` names that page or section.

### Add a standard-library function

1. Declare it in the right `packages/skate/<file>.sk8`, with a `///`
   doc comment. Its name must start with a verb: `skate-conformance`'s
   `std_names` test checks every exported function.
2. If its body is `native`, implement it in `skate-std` and add it to
   that file's `NATIVES` table under its symbol (see `src/symbols.rs`).
   `skate-program`'s `tests/natives.rs` fails if a native has no Rust
   body, or isn't classified in `capabilities.rs` (`classify` or
   `NEEDS_NONE`).
3. Add a feature case that calls it, with `// describes:` naming the
   file's id (`"@skate.<file>.sk8"`) or a section of its page.
4. Regenerate the std pages with `make docs` if the file has a `//!`
   comment (`skate-conformance`'s `std_pages` test checks them).
5. A new function must not change anything else.
   `a_standard_library_addition_leaves_the_ir_alone` in
   `tests/semantic.rs` checks this.

### Check a new literal setting against `skate.toml`

Follow `destinations.rs` or `file_grants.rs`: find the calls whose
argument is a literal, compare them with the `skate-config` setting, and
report what the profile doesn't allow. Then `skate check` finds the
mistake before production starts.

## Testing it

```sh
cargo nextest run -p skate-semantics
cargo nextest run -p skate-semantics --test semantic
```

- **`tests/semantic.rs`** reads `corpus/semantic/`:
  - `ok/<project>/` — must have no errors, must lower every function
    (none poisoned, which means that it has no IR to run), and its IR is snapshotted
    (`semantic__ok_projects_lower_to_ir@…`). `skate-compile`'s harness
    compiles the same projects.
  - `err/<project>/` — the first line of `src/index.sk8` is
    `// expect: E0304, E0402`, the codes written by hand; the reported
    set must equal it exactly, and the rendered diagnostics are
    snapshotted.
  - `a_project_without_errors_lowers_every_function` checks every
    project under `corpus/` and `examples/`: if one has no errors, no
    function in it may be poisoned. It uses every core, so
    `.config/nextest.toml` lists it to run alone.
  - Other tests check that the standard library has no errors, that its
    doc examples check, that it has one name for each member, and that
    some suggested fixes compile.
- **Other test targets** hold cases that can't be corpus cases. The
  header of each one says why: `names.rs` (decomposed spellings),
  `packages.rs` (dependencies), `pipeline.rs` (E0728's fixes compile),
  `peeked_spans.rs`, `file_segment.rs`, `translations.rs`.
- **Unit tests** in `lib.rs`, `program.rs`, `types.rs`, `docs.rs`,
  `embed.rs`, `capabilities.rs`, `lookalikes.rs`, and others.
- **The feature corpus** tests this crate the most: `skate-conformance`
  checks every case in `corpus/features/`, and writes a snapshot of its
  IR beside it as `ir.snap`. See its README.
- **The standard-library cache** is tested by `skate-conformance`'s
  `std_cache` test, which analyses every program both ways.
- **Fuzzing:** `fuzz/fuzz_targets/check.rs` (`make fuzz FUZZ=check`):
  the checker never panics, and a program it accepts compiles to
  bytecode the verifier accepts.
- `make bless` rewrites snapshots; read the diff.

## Invariants and gotchas

- **A program with no errors must run.** A function that the checker
  couldn't lower is `poisoned`. `report_unlowered` (`src/lib.rs`) turns
  any poisoned function without a diagnostic into E0800, function by
  function. Never let code type-check that the backend can't compile.
- **The standard library is analysed once per process and kept**
  (`cached_base` in `src/lib.rs`, a `OnceLock`). The analysis of each
  program continues from that saved state. `analyze` uses it only when
  the program's first files are exactly the built-in `STD_FILES` and
  `std_docs` is off, so a test that adds a std file doesn't use the
  cache. Anything that you add to `StdAnalysis`/`check::Saved` must be
  restored exactly. `analyze_uncached` exists so that
  `skate-conformance`'s `std_cache` test can compare the two results in
  full.
- **Standard-library functions come first in the function table.** So
  when the library gets a new function, `FunctionId`s change. Printed
  output and native lookups use symbols (`src/symbols.rs`), never ids.
- **Outputs hold ids and ranges, never syntax nodes,** so an analysis
  can be cached and shared.
- **`= native` is legal only in a standard-library file,** and
  `build.rs` compiles the standard library into the binary, so a change
  to `packages/skate/` rebuilds this crate.
- **Diagnostics are sorted by position** at the end of `analyze_rest`;
  don't depend on the order checks push them.
- **`diagnostics` holds notices too** (N-codes, such as N0200 for a file
  nothing imports from the entrypoint, made with `Diagnostic::notice`).
  Callers that count problems leave out `Level::Notice`; see
  `skate_conformance::gather_problems` and `tests/semantic.rs`. Lints
  (L-codes) are in `lints`, not `diagnostics`.
- **Names are compared in NFC** (`skate_syntax::names::normalized`). The
  tree keeps names as written, so any new code that reads a name must
  normalise it.

## See also

- [`../README.md`](../README.md) — the crates overview.
- [`../skate-syntax/README.md`](../skate-syntax/README.md),
  [`../skate-compile/README.md`](../skate-compile/README.md),
  [`../skate-program/README.md`](../skate-program/README.md),
  [`../skate-conformance/README.md`](../skate-conformance/README.md).
- [`../../corpus/features/README.md`](../../corpus/features/README.md).
- User-facing docs: the language chapters under `docs/<minor>/language/`
  (start with values (`docs/<minor>/language/values.md`), generics
  (`docs/<minor>/language/generics.md`), and errors
  (`docs/<minor>/language/errors.md`), and `skate check`
  (`docs/<minor>/tools/check.md`).
