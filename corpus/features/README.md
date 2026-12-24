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

The last row is the most important. A snapshot shows that behaviour
hasn't changed, not that it was ever right: a blessed snapshot of a bug
looks exactly like a correct one. So you write the result that a feature
should produce by hand in the case. The harness compares it, and never
blesses it.

## A case

```
corpus/features/loop_control/
  src/index.sk8
  tree.snap  ir.snap  bytecode.snap
```

A case has a `skate.toml` only when it needs a setting (`[files]`,
`[network]`, a profile's parameters) or is about the file itself. Without
one, the harnesses read the case as if its `skate.toml` named only the
running Skate version, so `make release` has nothing to update in it. If
a command such as `skate check` or `skate test` runs on a case, the case
keeps its file, because a command needs one. A case that depends on a
library by path keeps the library in its own `packages/` folder, and its
`skate.lock` names the library. The harnesses don't read a folder there
as a case (`library_refusals/rejects/package_code`).

`src/index.sk8` opens with a header:

```sk8
// feature: `break` and `continue`, in `for` and `while`
// describes: "language/control-flow"
// expect: { firstEven: 4, skipped: 3, tries: 3 }
```

- **`feature`** says in words what the case proves. A failure quotes it,
  so write it for a person who reads the failure.
- **`describes`** names the parts of the documentation in
  `docs/<minor>/` the case proves, in double quotes, as many as apply: a
  page by its path without `.md` (`"language/generics"`), a section by
  its page and heading id (`"language/records#field-defaults"`), or a
  standard-library file by its import path (`"@skate.redis"`). The tests
  check them. If someone renames or moves a section, or describes a
  feature that no case covers, a test fails here.
- **`expect`** is the text `main`'s result renders as, followed by what it
  wrote to standard output and standard error, if anything, each as a quoted
  string: `null stdout: "one\ntwo\n" stderr: "three\n"`. For code that the
  language refuses, it's `error E0123` instead, and the snapshot of the
  case's diagnostics is `diagnostics.snap`. Some programs check and
  compile, but a check that can run only at load time refuses them
  (`finish`'s E0692 for a route table). For these, it's
  `refused E0123`. The harness checks, lowers, and compiles such a case like
  one that runs. The load must stop with that code and no other, and the
  snapshot of its message is `refusal.snap`.

## Code the language turns down

Rejections are in `rejects/<name>/`, beside the feature that they belong
to, so one directory still holds everything about one feature:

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

Read the snapshots before you commit them. They record what the compiler
does with your feature, and nobody else will check them for you.

Two things can waste your time if you don't know them. First, the fields
in `// expect:` are compared as **text, sorted by name**, so write a
record's fields in alphabetical order, whatever order `main` returns
them in. Second, each stage stops at its first failing case, so one run
shows only one case for each stage. `make bless` writes them all at
once.

### The value a case uses has to be able to fail

A case proves nothing unless its value differs between the right answer
and the nearest wrong one. This is the most common mistake in the cases
here, and each time the feature looked fully covered:

- `7.5 < 2.0` cannot tell `<` from `<=`. Use equal operands.
- `tags == Set(['a', 'b'])` where `tags` has three members cannot tell
  set equality from comparing sizes. Use the same size and different
  members.
- A string with no backslash, quote, newline, or tab cannot tell a
  correct JSON encoder from one that doesn't escape. Encode all of them.
- An instant of `.5` seconds cannot tell six fractional digits from
  three, because rounding to milliseconds doesn't change half a second.
  Use digits that rounding changes.

Each of those cases passed every test in the workspace while the
compiler had the matching defect.

## Coverage

The tests measure how much of the language the corpus reaches. They use
tables that can't leave anything out: the node kinds and keywords of the
grammar (`SyntaxKind::NODES` and `KEYWORDS`), the forms of IR node
(named by exhaustive matches over the IR's enums in `skate-conformance`,
so a new variant doesn't compile until it's named), and the instructions
of the bytecode (`Op::NAMES`). If the compiler emits a form in two ways,
it counts as two forms: the IR's `If` as a statement and as a value, and
`return` with and without a value. There are three gates, all on this
corpus, because a case here runs through all four stages:

- **every node kind and keyword needs a case here** -- if a case
  reaches one, it's parsed, checked, compiled, and executed;
- **every form of IR node needs a case here**, so it's emitted and run,
  not only lowered;
- **every instruction needs a case here** that compiles to it.

Only a case whose `main` runs counts, so a rejection or a refused case
doesn't. Every feature case that compiles also runs. So to know which
instructions a test executes, the interpreter needs no counter: they are
the instructions that the feature corpus emits. The matrix reports them
beside what the other corpora reach.

Gaps are listed in `not-covered.txt`, one line each with a reason. A
waiver that is no longer needed **fails** the suite, so no line stays
after its gap is closed. Every line in the list is a case that someone
still has to write.

## What belongs here

A case for every feature `docs/<minor>/` describes without a **(later)**
marker. The other corpora stay as they are: `corpus/ok` and `corpus/err`
for the parser's own output, `corpus/semantic` for the checker's
diagnostics, and `corpus/vm` for the runtime's behaviour under limits
and failure. This corpus proves that a feature works end to end.

Three parts of `docs/<minor>/` have no case here, deliberately:

- **`skate test`** and **`skate check`** (`tools/test`, `tools/check`)
  describe the tools, which their own crates test (`corpus/test`,
  `corpus/lint`). The one part a case can show is `// allow L0002: …`,
  which one case uses.
- **Concurrency** (`language/concurrency`) describes features that don't
  exist yet: there is no `parallel` or `race`. We can write a case only
  when they run. (*Schemas and validation* was in this list until the
  section was removed: `@validate`, `@decode`, and `@encode` were never
  checked, and a declared `@validate` hook was accepted but never
  called. Instead, an associated function that returns a `Result` builds
  a validated type.)
