# skate-html

This crate implements markup templates, such as ``
html`<li>{user.name}</li>` `` and `` xml`<loc>{url}</loc>` ``. It holds
the strict parser for both grammars, the interpolation contexts, the
escaping tables, the URL check, and the XML document check.

One engine reads two grammars ([`Grammar`](src/lib.rs)). Both share a
core: elements that close in order, quoted attributes set once, XML's
five named references, and interpolations in element content and
attribute values. HTML adds void elements, attributes without a value,
raw-text elements, names in one case, and the places where a browser
reads a URL or runs a script. XML adds processing instructions, CDATA
sections, and its own refusals. In `src/parse.rs` the HTML-only paths
say `Grammar::Html` and the XML-only ones `Grammar::Xml`; everything
else runs for both. `tests/parse.rs`'s
`the_core_is_the_same_in_both_grammars` checks that the core is the same
in both, and `skate-program`'s `tests/markup_core.rs` checks it end to
end.

## What it's for

When the checker meets an `html` or `xml` template, it hands the template's
text to this crate as a list of literal pieces and interpolations, with the
grammar. [`parse`](src/parse.rs) reads the markup with a strict parser. The
parser follows HTML's rules for authors, and never repairs markup as a
browser does. It also decides each interpolation's *context*: element text,
the content of `<textarea>`/`<title>`, a quoted attribute value, a part of a
URL, or the whole body of a JSON `<script>`. In some places no interpolation
is safe: an `on…` handler, `style=`, an unquoted attribute, a tag name, or
an Alpine or htmx attribute that runs as code. There, `parse` returns an
error, with the help and the fix, and the checker turns it into a
diagnostic.

When the program runs, each interpolation's value is escaped for its context
with [`escape`](src/escape.rs). These tables are the only HTML and XML
escaping in Skate: everything that writes HTML (templates, translated
messages, Markdown, the server's error page) uses them. An XML document has
rules of its own: one root element, and every namespace prefix declared
around its use. [`check_document`](src/document.rs) checks them when
`@skate.xml`'s `toBytes` makes the document.

The crate knows nothing else about Skate, and depends on no other Skate
crate. A template is a slice of `Segment`s, and errors point into it by
`Loc`.

It is **not** responsible for:

- checking an interpolation's *value* against its context (`Html` in element text,
  `ResourceUrl` in `<script src>`, `boolean` for a whole attribute), or
  mapping `HtmlError`s to diagnostics in the file: that's
  `skate-semantics` (`src/check/html.rs`);
- the `Html` type, `ResourceUrl`, and `Page`: those are
  `packages/skate/html.sk8`, with `ResourceUrl.fromString`'s check in
  `skate-std` (`src/html.rs`);
- rendering a finished template: the VM (`skate-vm`) calls
  `Slot::write` for each interpolation;
- Markdown: `skate-std`'s `src/markdown.rs` uses this crate's URL check
  and escaping, but has its own renderer.

## Place in the system

```
skate-syntax ──► skate-semantics ──► skate-compile ──► skate-vm
                 check/html.rs:       code.slots        write_slot:
                 parse(segments)      (Vec<Slot>)       Slot::write(Fill)
                       │                                     │
                       └──────────── skate-html ─────────────┘
```

- **In:** a template as `&[Segment]`, literal text (with Skate's own
  `` \` ``, `\{`, `\\` already unescaped) and interpolations, always alternating,
  with an empty text segment where needed.
- **Out:** `Parsed`: the output as `Item::Markup` (literal markup, written
  as is) and `Item::Interpolation` (an `Interpolation` with its `Context`, element, and
  attribute), plus any `HtmlError`s.
- At run time: a `Slot` and a `Fill` value in, escaped text out, and
  `false` when a URL was blocked.

**Dependencies:** none in the workspace; `serde` only, because `Slot`,
`Context`, and `WholeAttribute` are stored in compiled bytecode.

**Callers** (all through the library; no binary uses it directly):

| crate | what for |
|---|---|
| `skate-semantics` | `src/check/html.rs` calls `parse`, checks each interpolation's value and maps `HtmlError` into diagnostics; `src/ir.rs` re-exports `Slot` for the IR and prints each `Context` in IR snapshots; `src/i18n.rs` escapes a translated message's text with `escape_text` when it's used as `Html` |
| `skate-bytecode` | `Code::slots` (`src/code.rs`) holds every template's `Slot`s, by `SlotId` |
| `skate-compile` | deduplicates `Slot`s into `code.slots` (`src/lib.rs`) |
| `skate-vm` | `write_slot` in `src/vm.rs` turns a `Value` into a `Fill` and calls `Slot::write`; a blocked URL is recorded for the host to log |
| `skate-std` | `src/html.rs` (`ResourceUrl.fromString`) and `src/http.rs` use `url_scheme` and `names_other_site`; `src/markdown.rs` escapes link and image URLs and text with `escape` and `escape_text`; `src/xml.rs` (`toBytes`) calls `check_document` |
| `skate-serve` | `src/problem.rs` escapes the text of the error page it writes with `escape_text` |

So every binary that checks or runs a program links this crate through
those crates (`skate-check`, `skate-run`, `skate-serve`, `skate-test`,
`skate-lsp`, and others).

## Important pieces

Read in this order:

1. **`src/lib.rs`**: the public types. `Segment` and `Loc` (the input and
   where errors point), `Context` (the seven places where an interpolation
   can be), `Interpolation`, `Slot`, and `Fill`, `Slot::write` (what the VM
   calls; it writes a whole attribute with its name, only the name for
   `true`, and nothing for `false` and `null`), `WholeAttribute`, `Item`,
   `Parsed`, and `HtmlError` with its `Fix`, `DataHelp`, and `TriggerHelp`.
   The two helps are data, not text, because only the caller knows each
   interpolation's expression and the tag's source text. `VOID_ELEMENTS` is
   here too.
2. **`src/escape.rs`**: the tables. `escape` dispatches on `Context`;
   `escape_xml` is XML's content and attribute tables (HTML's five, a
   carriage return as `&#13;`, in an attribute a tab and a line feed as
   `&#9;` and `&#10;`, and a character XML can't hold as U+FFFD);
   `escape_text` is the one table for element text and attribute values
   (`& < > " '`, and NUL to U+FFFD); a whole URL is scheme-checked by
   `is_safe_url` and written as `BLOCKED_URL` (`about:invalid#blocked`)
   when refused; URL path and query parts are percent-encoded with `/`
   included, so a value is one path segment; JSON script bodies get `<`,
   `>`, `&`, U+2028 and U+2029 as `\uXXXX`.
3. **`src/url.rs`**: `is_safe_url` (allowed schemes `http`, `https`,
   `mailto`, `tel`, and relative URLs), `names_other_site` (`//host`,
   including the `\` and tab/newline spellings a browser accepts), and
   `scheme` (exported as `url_scheme`). The module comment explains why
   nothing is decoded. The check runs on the raw value, and because the
   attribute is escaped, the browser decodes exactly that value.
4. **`src/attrs.rs`**: what an interpolation in an attribute may be.
   `classify` returns an `AttrKind`: `Plain`, `Url`, `MetaContent`,
   `Refused(Refusal)`, or `Library(LibraryAttr)`. The tables of URL
   attributes, resource attributes (`is_resource_attribute`: `<script src>`,
   `<link href>`, …), SVG animation elements, and Alpine/htmx attributes
   (`is_library_attribute`, `Library`, `Reading`) are here.
5. **`src/parse.rs`** (about 1,900 lines): the parser, one pass over the
   template as a stream of `Unit`s (a character with its segment and
   offset, or an interpolation). `Parser::run` dispatches to `start_tag`, `end_tag`,
   `attribute`, `quoted_value`, `raw_text`, `comment`, `cdata`, and
   `doctype`; an open-element stack (`Open`) checks nesting and closing
   tags, with SVG and MathML tracked for `<script>` and animations.
   Errors are built with `error`, then `note`, `help`, `fix`, and
   `secondary`. Read `quoted_value`, `url_contexts`, and `library_contexts`
   to see how an attribute's interpolations get their contexts.

## Change recipes

### Refuse an interpolation somewhere new, or add an HTML error

1. Decide where the refusal belongs: an attribute rule goes in
   `src/attrs.rs` (a `Refusal` variant and `classify`, or the library
   tables), anything structural in `src/parse.rs`.
2. Report it in `src/parse.rs` with `self.error("E0…", …)`, then `note`,
   `help` and, where the fix is mechanical, `fix`. HTML errors are in the
   `E06xx` series; take the next number that neither a page in
   `crates/skate-diagnostics/codes/` nor `codes/retired.toml` holds.
3. Write the code's page, `crates/skate-diagnostics/codes/E0….md` (title,
   meaning, why, wrong and right example, fix). `skate-explain`'s
   error index tests check it.
4. Add the template to the `rejected` list in `tests/parse.rs` under a
   `// E0…` comment, run `make bless` and read the new
   `tests/snapshots/parse__rejected.snap` hunk.
5. If the checker needs to say more than the crate can (it rewrites
   `data_help` and `trigger_help` with the interpolation's expressions), change
   `crates/skate-semantics/src/check/html.rs`.
6. Add a rejection case beside the feature in `corpus/features/`
   (`html_templates/rejects/<name>/src/index.sk8` with
   `// expect: error E0…`) and bless its `diagnostics.snap`.
7. Update the rule in `docs/<minor>/language/templates.md`, and add a line to
   `CHANGELOG.md`.

### Change how a context is escaped

1. Change the table in `src/escape.rs` and its unit tests there
   (`text_table` is a snapshot in `src/snapshots/`; `json_script_table`
   and `url_parts` are hand-written).
2. `tests/oracle.rs` must still pass. It renders injection payloads into
   every context, and reads the result back with html5ever and the
   WHATWG URL parser. Add a payload that shows the new behaviour.
3. Update the corpus case whose `expect:` shows the old output (for
   example `corpus/features/html_templates`, `html_url_path_segment`,
   `html_json_script`), by hand.
4. Update `docs/<minor>/language/templates.md` and `CHANGELOG.md`.

### Add an interpolation context

1. Add the `Context` variant in `src/lib.rs` and its table in
   `src/escape.rs`; have `src/parse.rs` produce it.
2. Name it in `crates/skate-semantics/src/ir.rs` (the `slot` printer
   maps every `Context` to a word), and decide in
   `crates/skate-semantics/src/check/html.rs` what values it accepts.
3. Cover it in `tests/oracle.rs` and in `fuzz/fuzz_targets/html_render.rs`
   (whose template, in `fuzz/html/src/index.sk8`, fills every context),
   or for XML in `tests/xml_oracle.rs` and `fuzz/fuzz_targets/xml_render.rs`
   (`fuzz/xml/src/index.sk8`), and add a corpus feature that runs it.
4. Editing `src/lib.rs` changes the bytecode format's fingerprint (see
   below): Skate refuses `.sk8r` files compiled before the change, as
   intended.

## Testing it

- **`tests/xml_oracle.rs`**: XML's oracle. Payloads go into content and
  attribute values, and `roxmltree` (a dev-dependency) reads the result
  back: the same elements, each value as written (U+FFFD for what XML
  can't hold). The test also compares `check_document` with the same
  parser, on documents that both accept and that both refuse.
- **Unit tests** in `src/document.rs`, `src/escape.rs` (with the snapshot
  `src/snapshots/skate_html__escape__tests__text_table.snap`),
  `src/url.rs` (`agrees_with_the_url_parser` holds `scheme` to the `url`
  crate), and `src/attrs.rs`.
- **`tests/parse.rs`**: two lists of templates written with `{}` for each
  interpolation, `accepted` and `rejected`, each printed (items, contexts, errors
  with their notes, helps, and fixes) into one snapshot,
  `tests/snapshots/parse__accepted.snap` and `parse__rejected.snap`;
  `xml_accepted` and `xml_rejected` are XML's, and
  `the_core_is_the_same_in_both_grammars` runs one list in both grammars,
  with each case's codes written by hand. `make bless` rewrites the
  snapshots; read the diff.
- **`tests/oracle.rs`**: the security oracle. Each payload in `PAYLOADS`
  goes into an interpolation of each context, and html5ever (`markup5ever_rcdom`)
  checks that the page has exactly the template's elements and
  attributes, that the interpolation reads back as the value, and that no URL
  attribute gets a disallowed scheme. No snapshots: every expectation is
  in the code.
- **Corpus:** the `corpus/features/html_*` cases (`html_templates`,
  `html_url_attributes`, `html_url_path_segment`, `html_json_script`,
  `html_client_libraries`, `html_svg_animation`, `html_meta`,
  `html_resource_urls`, `html_void_elements`, `html_leading_newline`)
  run templates through all four stages via `skate-conformance`; this
  crate's own tests don't read them.
- **Fuzzing:** `fuzz/fuzz_targets/html_render.rs` fills every context
  with fuzzer text through the real compiler and VM and reads the page
  back with html5ever. Seeds are in `fuzz/seeds/html_render`, written by
  `fuzz/seeds/html_render.py`. Run it with
  `make fuzz FUZZ=html_render` (nightly and cargo-fuzz; see the `fuzz`
  target in the `Makefile`). `xml_render` is XML's: it fills every
  place an `xml` template takes an interpolation, makes the bytes with
  `toBytes`, and reads them back with `roxmltree`; its seeds are in
  `fuzz/seeds/xml_render`, written by `fuzz/seeds/xml_render.py`.
- Run just this crate with `cargo nextest run -p skate-html`, or one
  target with `--test parse` or `--test oracle`. Nothing here is in
  `.config/nextest.toml`'s run-alone list, and there are no benches.

## Invariants and gotchas

- **Editing `src/lib.rs` changes the bytecode format.**
  `crates/skate-bytecode/build.rs` hashes `../skate-html/src/lib.rs`
  (with `op.rs`, `code.rs`, and `skate-program`'s `compiled.rs`) into
  `skate_bytecode::FORMAT`, because `Slot`s are stored in compiled
  programs. After any change, even to a comment, Skate refuses to load
  every existing `.sk8r` until it's rebuilt. Avoid unnecessary changes to
  that file.
- **One escaping table for text and attributes.** `escape_text` escapes
  both quote characters everywhere, so a value escaped for text is safe
  in an attribute too (comment on `escape_text`). Don't split it.
- **A URL is checked raw, not decoded** (`src/url.rs`). `javascript&#58;`
  has no `:`, so it's a relative URL. When its `&` is escaped, the
  browser reads it as a relative URL too. If the check decoded the value
  first, the check and the browser would disagree.
- **Open redirects are allowed** by `is_safe_url`: `//evil.example` isn't
  script. Callers that care use `names_other_site` (resource URLs in
  `skate-std`'s `src/html.rs`, Markdown images, `src/http.rs`).
- **`escape` returns `None` for a blocked URL** and has already written
  `BLOCKED_URL`. The caller decides whether to log it (the VM records it for
  the host to log).
- **Segments alternate.** An interpolation always has a text segment on each side
  (empty if need be); `parse` and the `Loc`s it returns rely on it. A
  `Loc` with an empty range in an interpolation segment means the whole interpolation.
- **The parser never repairs.** A missing closing tag, a bare `<br>`, or
  a misnested tag is an error, and the parser doesn't guess what was
  meant. A bare void tag gets a mechanical `Fix` (`skate check --write`
  applies it). Don't add browser-style recovery, because the parser
  decides the contexts from the markup exactly as written.
- **Client libraries are part of the security model.** Alpine's `x-*`,
  `@*`, `:*`, and htmx's `hx-on*`, `hx-vars`, `hx-vals`, `hx-headers`,
  `hx-trigger` (and `data-hx-…`) are refused because the library reads
  them as code after the browser decodes them (`src/attrs.rs`). If
  another library does the same, add it there.

## See also

- [`../skate-semantics/README.md`](../skate-semantics/README.md): the
  checker that calls `parse` and turns errors into diagnostics.
- [`../skate-vm/README.md`](../skate-vm/README.md): where `Slot::write`
  runs.
- [`../skate-bytecode/README.md`](../skate-bytecode/README.md): `Code::slots`
  and the format fingerprint.
- [`../skate-std/README.md`](../skate-std/README.md): `ResourceUrl` and
  Markdown.
- [`../README.md`](../README.md): what every crate is for.
- User docs: Templates (`docs/<minor>/language/templates.md`) (every rule
  this crate enforces), `@skate.html` (`docs/<minor>/std/html.md`),
  `@skate.markdown` (`docs/<minor>/std/markdown.md`).
