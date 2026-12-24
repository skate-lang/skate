# skate-route

Route patterns in URL Pattern syntax, for the path part only. The checker
and the runtime share this crate for parsing, matching, specificity, and
filling.

## What it's for

There is one parser for `/entries/:id`, `:id(\d+)`, `*`, `{/:slug}?`,
`:tag+`, and `:tag*`. So a pattern means the same when `skate check` reads
it as a literal and when the server matches a request with it. From a
parsed `Pattern` it gives:

- the named parameters and whether each is optional or repeated (which
  decides the field type a route's parameters type needs: `T | null`,
  `T[]`);
- an anchored regular expression over the request's **raw** path, so
  `%2F` stays inside its segment (the runtime decodes each value after);
- the path for a set of values, each percent-encoded (`fill`);
- how two patterns relate (`relation`): disjoint, more or less specific,
  or a conflict. Specificity follows Go 1.22's rule strictly, segment by
  segment. A literal is more specific than a parameter, and a parameter
  is more specific than a wildcard. If two patterns can match the same
  path and neither is more specific, they conflict. Two parameters of
  different kinds at one position conflict too;
- the shapes that a pattern's paths can have, segment by segment, which
  the runtime's route tree indexes (`shapes`).

It also holds two small tables that the checker and the runtime must
share: static files' content types (`content_type`) and what `addFiles`
accepts as a prefix and folder (`files`).

It is **not** responsible for:

- the router itself, the route tree, reading values into a type, and the
  natives: `skate-std`'s `src/route.rs` and `src/route/tree.rs`;
- the `Routes`, `Route`, and `Router` API, written in Skate:
  `packages/skate/http.sk8`;
- the compile-time diagnostics (E0690, E0691, E0694, E0765, E0781, and the
  rest): `skate-semantics`' `src/check/routes.rs` and, for E0693,
  `src/check/embed.rs`. This crate returns `PatternError` and problem
  enums, and the callers write the text of the diagnostics and panics.
- compiling the regular expression: it returns the regex as a `String`;
  `skate-std` compiles it with the `regex` crate.

## Place in the system

- **In:** a pattern's source text (or a prefix, folder, or file path).
- **Out:** a `Pattern`, or a `PatternError { at, message }` with a byte
  offset into the pattern; regex text; filled paths; `Relation`s.
- **Depends on:** `skate-syntax`, for the name rule: a parameter's name is
  checked and normalised with `skate_syntax::names` (`problem`,
  `normalized`, `emoji_at`, ...), so `:🆔` is a valid name here if it's a
  valid Skate name. External: `regex-syntax` (escaping) and
  `unicode-normalization` (a literal beyond ASCII is matched in NFC, as
  browsers send it).
- **Called by:**
  - `skate-semantics` (`src/check/routes.rs`: `parse`, `check_prefix`,
    `files::check_files_prefix`, `files::describe_prefix_problem`,
    `files::check_folder`; `src/check/embed.rs`: `content_type`), which
    reaches `skate check`, `skate-lsp`, and every program that compiles;
  - `skate-std` (`src/route.rs`, `src/route/tree.rs`), at run time in
    `skate run`, `skate serve`, and `skate test`;
  - `skate-explain`'s `tests/error_index.rs`, which checks that E0693's
    table lists exactly `content_type::CONTENT_TYPES`.

## Important pieces

Read `src/lib.rs` first:

1. The crate doc comment: the syntax, the raw-path rule, and the
   specificity rule in two paragraphs.
2. `Modifier`, `Part` (`Text`, `Capture`, `Group`), and `Pattern`
   (`source`, `parts`): the parsed form. A `Capture` takes the `/` before
   it into its `prefix`, so `?` makes the slash optional too:
   `/posts/:slug?` matches `/posts`.
3. `parse` and the private `Parser` (`parts`, `capture`, `regex`): the
   grammar. `Parser::capture` is where names meet `skate_syntax::names`.
   The parser translates a constraint into the engine's syntax as it
   reads it (`\d` is `[0-9]`).
4. `Pattern`'s methods: `is_fixed`, `first_varying` (the byte range a
   diagnostic points at), `params`, `regex` (via `write_parts`),
   `fill`, `shapes`, `relation`.
5. `group_name`: a parameter's regex group name; an emoji name is written
   as its code points (`emoji.1F194`), which can't be the same as any
   Skate name.
6. `encode_segment` and the private `encode_literal`: how values and
   literals are percent-encoded.
7. `Segment` (`Literal`, `Param`, `Rest`), `find_overlapping`, and
   `shapes_overlap`: the functions on shapes that let `skate-std` find
   conflicts between many routes without comparing every pair.
8. `check_prefix`, `PrefixProblem`, and `join_prefix`: a group's prefix
   for `addRoutes(group, prefix = '/admin')`.

Then the two small modules:

- `src/content_type.rs`: `CONTENT_TYPES`, `extension`, `content_type`. It
  has only the types that a site's own pages link to. If a file's
  extension isn't here, its route must give the type.
- `src/files.rs`: `check_files_prefix`, `check_folder` / `FolderProblem`
  (with `describe`), `describe_prefix_problem`, and
  `find_unusable_character` (a file path character that can't appear in
  a route as written).

## Change recipes

**Extend the pattern syntax:**

1. Change `Parser` and, if needed, `Part`. Make `write_parts` (regex),
   `fill_parts` (`fill`), `collect_params` (`params`), and `expand` /
   `segments` (shapes and `relation`) handle it.
2. Add unit tests in `src/lib.rs`'s `tests` module: the regex, the
   params, `fill`, and `relation` against neighbours. The test
   `pairs_found_by_segment_find_the_conflicts_every_pair_does` checks the
   fast conflict search against a comparison of every pair. Keep it
   passing.
3. In `skate-semantics`' `src/check/routes.rs`, check the new form's names
   and field shapes against the parameters' type, and in `skate-std`'s
   `src/route.rs` read its values. The route tree (`src/route/tree.rs`)
   indexes by `shapes`. If a form can't be listed, `shapes` must return
   `None`, so that the tree uses ranking instead.
4. Update the E0690 entry (`crates/skate-diagnostics/codes/E0690.md`,
   which lists the syntax) and the note in `routes.rs` that repeats it.
5. Add `corpus/features` cases (`routes`, `route_fill_segments`,
   `route_literals_encoded`, and the other `route_*` cases are the
   models) with hand-written `expect:` values, plus a reject for the
   misuse.
6. Update `packages/skate/http.sk8`'s doc comments (regenerate
   `docs/<minor>/std/http.md` with `make docs`) and add a `CHANGELOG.md`
   line.

**Add a static file content type:** add the pair to `CONTENT_TYPES` in
`src/content_type.rs` and the same row to the table in
`crates/skate-diagnostics/codes/E0693.md`; `skate-explain`'s
`e0693_lists_the_content_types_add_file_knows` fails until both agree.
Add a `CHANGELOG.md` line.

**Change a prefix or folder rule:** change `check_prefix` or `files.rs`,
then both wordings: `describe_prefix_problem` / `FolderProblem::describe`
(used by the checker and the runtime alike), and `skate-std`'s
`prefix_refusal` in `src/route.rs` and `skate-semantics`'
`routes.rs`, which word `addRoutes`' prefix themselves.

## Testing it

- Unit tests in `src/lib.rs`, `src/content_type.rs`, and `src/files.rs`:
  `cargo nextest run -p skate-route`. `regex` is a dev-dependency, so
  that the tests match paths with the same engine as the runtime.
- End to end: the `corpus/features` cases `routes`, `route_fill_segments`,
  `route_setters`, `route_index`, `route_listing`, `route_literals_encoded`,
  `routes_default_context`, `embedded_file_routes`, and `static_files`,
  run at every stage by `skate-conformance`.
- Bench: `crates/skate-program/benches/programs/routing`, run by
  `make bench-vm`.
- No fuzz target reads patterns directly.

## Invariants and gotchas

- **Raw paths.** The regex and `Segment::Literal` work on the path as
  sent, percent-encoding included; decoding happens after matching, per
  value, in `skate-std`. Literals beyond ASCII are NFC-normalised and
  percent-encoded before matching, so `café` matches `caf%C3%A9`.
- **A path from `fill` must match its pattern.** `fill` refuses a value
  if the pattern wouldn't read the same value back from the path
  (`fill_refuses_a_segment_that_would_not_lead_back`).
- **The checker and runtime must agree.** The checker can check only
  literals. For values built while the program runs, the runtime makes
  the same checks with the same functions. Don't add a rule to one side
  only.
- **Shapes are capped at about 256 per pattern** (`expand`). `shapes`
  returns `None` past the cap or for a repeated group, and callers must
  handle it. `relation` still works on the capped list, so the conflict
  check can miss conflicts for such a pattern (as `expand`'s comment
  says).
- **Conflicts are errors, not ordering.** Precedence comes from
  `relation`, never from the order routes were added; `skate-std` refuses
  a table with a conflict when it's finished.

## See also

- [`../skate-std/README.md`](../skate-std/README.md): the router and route
  tree built on this.
- [`../skate-semantics/README.md`](../skate-semantics/README.md): the
  compile-time route checks.
- [`../skate-syntax/README.md`](../skate-syntax/README.md): the name rule.
- [`../README.md`](../README.md): the crates overview.
- `docs/<minor>/std/http.md`: `Route`,
  `Routes`, and `Router` as users see them.
