# The conformance corpus

One directory per language feature. Each case is an ordinary Skate
project, and `skate-conformance` runs it through every stage of the
pipeline:

| stage | what it checks | written beside the case |
|---|---|---|
| parse | the tree the code parses to | `tree.snap` |
| check | nothing is reported, and how it lowers | `ir.snap` |
| compile | the bytecode verifies | `bytecode.snap` |
| run | `main`'s result is the one the case declares | — |

The last row is the one that matters. A snapshot shows that behaviour
hasn't changed, not that it was ever right: a blessed snapshot of a bug
looks exactly like a correct one. So the result a feature should produce
is written by hand in the case and compared, never blessed.

## A case

```
corpus/features/loop_control/
  src/index.sk8
  tree.snap  ir.snap  bytecode.snap
```

A case has a `skate.toml` only when it needs a setting (`[files]`,
`[network]`, a profile's parameters) or is about the file itself. Without
one, the harnesses read the case as if its `skate.toml` named only the
running Skate version, so `make release` has nothing to move in it. A
case that a command runs on, such as `skate check` or `skate test`, keeps
its file, since a command needs one. A case that depends on a library by
path keeps the library in its own `packages/` folder, with the
`skate.lock` naming it; the harnesses don't read a folder there as a
case (`library_refusals/rejects/package_code`).

`src/index.sk8` opens with a header:

```sk8
// feature: `break` and `continue`, in `for` and `while`
// describes: "language/control-flow"
// expect: { firstEven: 4, skipped: 3, tries: 3 }
```

- **`feature`** says in words what the case proves. A failure quotes it,
  so write it for someone reading the failure.
- **`describes`** names the parts of the documentation in
  `docs/<minor>/` the case proves, in double quotes, as many as apply: a
  page by its path without `.md` (`"language/generics"`), a section by
  its page and heading id (`"language/records#field-defaults"`), or a
  standard-library file by its import path (`"@skate.redis"`). They're
  checked: renaming or moving a section, or describing a feature nothing
  covers, fails here instead of going unnoticed.
- **`expect`** is the text `main`'s result renders as, followed by what
  it wrote to standard output and standard error, if anything, each as
  a quoted string: `null stdout: "one\ntwo\n" stderr: "three\n"`. For code the
  language turns down, it's `error E0123` instead, and the case's
  diagnostics are snapshotted as `diagnostics.snap`. For a program that
  checks and compiles but is refused as it loads, by a check that can
  only run then (`finish`'s E0692 for a route table), it's `refused
  E0123`: the case is checked, lowered and compiled like one that runs,
  the load must stop with that code and no other, and what it says is
  snapshotted as `refusal.snap`.

## Code the language turns down

Rejections live in `rejects/<name>/` beside the feature they belong to,
so one directory still holds everything about one feature:

```
corpus/features/is_bindings/
  src/index.sk8                              -- it works
  rejects/binding_in_a_ternary/src/index.sk8 -- and where it doesn't
```

A rejection may come from either stage. `E00xx` and `E01xx` are the
parser's, and such a case isn't expected to parse cleanly; anything else
is the checker's.

## Adding a case

Write the project, run `skate check --write` on it (it formats as it checks), and add the header. Then:

```sh
cargo test -p skate-conformance                      # see it fail
make bless                                           # write the snapshots
```

Read the snapshots before committing them. They are the record of what
the compiler does with your feature, and nobody else will check them for
you.

Two things that cost time if you don't know them. The fields in
`// expect:` are compared as **text, sorted by name**, so a record's
fields go in alphabetical order whatever order `main` returns them in.
And each stage stops at its first failing case, so one run shows one
case's worth per stage; `make bless` writes them all at once.

### The value a case uses has to be able to fail

A case proves nothing unless its value can tell the right answer from
the nearest wrong one. This is the most common way a case here has been
wrong, and every instance looked fully covered:

- `7.5 < 2.0` cannot tell `<` from `<=`. Use equal operands.
- `tags == Set(['a', 'b'])` where `tags` has three members cannot tell
  set equality from comparing sizes. Use the same size and different
  members.
- A string with no backslash, quote, newline or tab cannot tell a JSON
  encoder from one that stopped escaping. Encode all of them.
- An instant of `.5` seconds cannot tell six fractional digits from
  three: half a second survives rounding to milliseconds exactly. Use
  digits that don't.

Each of those was measured passing every test in the workspace with the
matching defect in the compiler.

## Coverage

How much of the language the corpus reaches is measured, not asserted,
against tables that can't leave anything out: the node kinds and
keywords of the grammar (`SyntaxKind::NODES` and `KEYWORDS`), the forms
of IR node (named by exhaustive matches over the IR's enums in
`skate-conformance`, so a new variant doesn't compile until it's
named), and the instructions of the bytecode
(`Op::NAMES`). A form the compiler emits two ways is two forms: the IR's
`If` as a statement and as a value, `return` with and without one. Three
gates, all on this corpus, because a case here is run through all four
stages:

- **every node kind and keyword needs a case here** -- if a case
  reaches one, it's parsed, checked, compiled, and executed;
- **every form of IR node needs a case here**, so it's emitted and run,
  not only lowered;
- **every instruction needs a case here** that compiles to it.

Only a case whose `main` runs counts: a rejection and a refused case
never run, so they don't. What a feature case compiles to, a feature
case runs, so "instructions a test actually executes" needs no counter
in the interpreter: it's the instructions the feature corpus emits, and
the matrix reports it beside what the other corpora reach.

Gaps live in `not-covered.txt`, one line each with a reason. A waiver
that is no longer needed **fails** the suite, so the list can only
shrink — every line in it is a case somebody still has to write.

## What belongs here

A case for every feature `docs/<minor>/` describes without a
**(later)** marker. The other corpora stay as they are: `corpus/ok` and
`corpus/err` for the parser's own output, `corpus/semantic` for the
checker's diagnostics, `corpus/vm` for the runtime's behaviour under
limits and failure. This corpus is for proving a feature works end to
end.

Three parts of `docs/<minor>/` have no case here, for reasons
rather than oversight:

- **`skate test`** and **`skate check`** (`tools/test`, `tools/check`)
  describe the tools, which their own crates test (`corpus/test`,
  `corpus/lint`). The one part a case can show is `// allow L0002: …`,
  which one case uses.
- **Concurrency** (`language/concurrency`) describes features that don't
  exist yet: there is no `parallel` or `race`. A case can only be
  written once they run.
  (*Schemas and validation* was in this list until the section was
  removed: `@validate`, `@decode` and `@encode` were never checked, a
  declared `@validate` hook was accepted and silently skipped, and a
  validated type is built by an associated function returning a
  `Result` instead.)
