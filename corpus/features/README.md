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
  skate.toml
  src/index.sk8
  tree.snap  ir.snap  bytecode.snap
```

`src/index.sk8` opens with a header:

```sk8
// feature: `break` and `continue`, in `for` and `while`
// describes: "Control flow"
// expect: { firstEven: 4, skipped: 3, tries: 3 }
```

- **`feature`** says in words what the case proves. A failure quotes it,
  so write it for someone reading the failure.
- **`describes`** names the headings of `docs/language.md` the case
  proves, in double quotes, as many as apply. They're checked: renaming a
  section, or describing a feature nothing covers, fails here instead of
  going unnoticed.
- **`expect`** is the text `main`'s result renders as. For code the
  language turns down, it's `error E0123` instead, and the case's
  diagnostics are snapshotted as `diagnostics.snap`.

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

Write the project, run `skate-fmt` on it, and add the header. Then:

```sh
cargo test -p skate-conformance                      # see it fail
INSTA_UPDATE=always cargo test -p skate-conformance  # write the snapshots
```

Read the snapshots before committing them. They are the record of what
the compiler does with your feature, and nobody else will check them for
you.

## What belongs here

A case for every feature `docs/language.md` describes without a
**(later)** marker. The other corpora stay as they are: `corpus/ok` and
`corpus/err` for the parser's own output, `corpus/semantic` for the
checker's diagnostics, `corpus/vm` for the runtime's behaviour under
limits and failure. This corpus is for proving a feature works end to
end.
