# skate-mf2

This crate reads message files, and holds the locale data (plural
categories, number formatting, locale matching) that translated messages
need when a program runs. A message file is a [W3C Message Resources] file
(`.mf2`) whose values are [Unicode MessageFormat 2] messages. The crate
reads each one with exact spans, and can write it back unchanged.

[W3C Message Resources]: https://github.com/w3c/message-resources
[Unicode MessageFormat 2]: https://github.com/unicode-org/message-format-wg

## What it's for

A program's translations live in files such as `i18n/pages.fr.mf2`:

```text
@locale fr
---

# Accueille un visiteur qui revient.
welcomeBack = Bon retour, {$name} !

[entry]
count =
  .input {$count :integer}
  .match $count
  one {{{$count} entrée}}
  *   {{{$count} entrées}}
```

This crate does three jobs:

- **Reads a file** (`parse_resource`) into a `Resource`. Every node keeps
  its range in the file and its exact text, so `Resource::write` returns
  the same file, byte for byte. It reports problems as
  `skate_diagnostics::Diagnostic`s (codes E0740 to E0744).
- **Reads a message** (`parse_message`): MF2's whole grammar, then its
  data model checks. The errors are written for a reader who has never
  seen MF2.
- **Knows locales** at check time and run time: which CLDR plural
  category a number takes (`plural`), how a language writes a number,
  whether it's right to left, and which served message file suits a visitor's
  `Accept-Language` (`locale::Served`).

It is **not** responsible for Skate's own rules about message files: which
metadata a file may have, which MF2 functions Skate supports (`:integer`,
`:number`, `:string`), how keys become names in code, what type a message
gets, or that every language holds every message. Those are in
`skate-semantics` (`src/i18n.rs`, `src/check/i18n.rs`, codes E0745 and
up). It also doesn't format a message: the checker turns each message
into a template, and the VM fills it (`skate-vm`'s `src/value.rs`).

## Place in the system

Skate processes translations when it compiles the program, not when the
program runs:

```
i18n/*.mf2 ──► skate-mf2::parse_resource ──► skate-semantics (read_message_file,
                                             type_messages: types and IR)
                                                   │
               skate-check --translations ◄────────┤
                                                   ▼
                    skate-vm (plural, format_number, is_right_to_left)
                    skate-std src/i18n.rs (Served::match_locale)
```

- **In:** a file's text and its `FileId`; or one message's text; or a
  locale tag and a number as Skate shows it (`3`, `-2.50`).
- **Out:** a `Resource` and diagnostics; a `Message` or `MessageError`s; a
  category name, formatted text, a chosen locale.

**Dependency:** `skate-diagnostics`, for `Diagnostic`, `FileId`, and
`Span`. The rest is ICU4X (`icu_plurals`, `icu_decimal`, `icu_locale`,
with their compiled CLDR data) and `unicode-normalization`.

**Callers:**

| crate | what for |
|---|---|
| `skate-semantics` | `src/i18n.rs` reads each message file with `parse_resource` and walks `message::Body`, `Pattern`, `Part`, `Declaration`, and `Markup` to build the template parts; checks plural variants with `plural::list_categories` and `find_smallest_integer`. `src/check/i18n.rs` uses `locale::Served` to work out which message file supplies each missing message, and `name_language` in messages |
| `skate-vm` | `src/value.rs`: when a translated message is filled, `plural::find_category` and `is_same_number` choose the variant, and `locale::format_number` and `is_right_to_left` write a number |
| `skate-std` | `src/i18n.rs`, the native `@skate.i18n.bindLocale`: `Served::match_locale` picks the locale for a request |
| `skate-check` | `src/translations.rs`, `skate check --translations`: `Served`, `is_same_tag`, `name_language` |
| `skate-explain` | `tests/error_index.rs` reads the `.mf2` examples on the code pages with `parse_resource` to check each gives its code |

### How `@skate.i18n` reaches it

`packages/skate/i18n.sk8` declares `Translator.create`, `addMessages`, and
`matchLocale` as `=> native`, but their bodies never run. When the
program is compiled, the checker reads a translator's chain and lowers
each call to one of the private natives `make`, `addMessageFiles`, and
`bindLocale` in `skate-std`'s `src/i18n.rs`. (If a public one ever runs,
it traps as a compiler bug.) Only `bindLocale` calls into this crate at
run time, for `Served::match_locale`; the message files themselves are already
templates in the compiled program.

## Important pieces

1. **`src/lib.rs`**: the crate comment, with an example file, and the
   re-exports: `parse_resource`, `Resource`, `Entry`, `Item`,
   `parse_message`, `Message`, `MessageError`, `write_value`.
2. **`src/resource.rs`**: the file format. The grammar is `resource.abnf`
   from `w3c/message-resources` at a pinned commit (the comment at the top
   names it). `Resource` holds a `Head` (`@locale` metadata and the `---`
   line) and `Item`s: `Entry`, `Section`, `Comment`, `Blank`, `Invalid`.
   The head, a section, and an entry each carry their own `Metadata` and
   comment. An `Entry` has its `key` (the section's path, then its own
   `Id`; `show_key` writes it as `button.save`), its `message` when the
   value is valid MF2, and a `Value`, whose `locate` maps a range in the
   message's text back to the file. So a diagnostic can point to a
   placeholder even in a multi-line, escaped value. `find_locale`,
   `list_entries`, and `find_entry` are the lookups. Errors come from
   `Reader`: `unreadable` (E0740), the head checks (E0741), a message that
   isn't MF2 (E0742) or breaks its data model (E0743), and a key twice
   (E0744).
3. **`src/message.rs`**: one MF2 message. `Message` has `declarations`
   and a `Body` (a `Pattern`, or a `Matcher` with `Variant`s and `Key`s);
   a `Pattern` is `Part`s (text, `Expression`, `Markup`). Any function
   name parses, because the caller decides what Skate supports.
   `parse_message` returns the first syntax error or every data model
   error from `check_data_model`; `ErrorKind::name` gives MF2's own name
   for each, as its conformance tests spell them.
4. **`src/plural.rs`**: `find_category`, `list_categories`,
   `find_smallest_integer` (which tells the checker whether a sentence
   needs a category, or whether no count reaches it in practice, such as
   French `many`), and `is_same_number` (a numeric key matches both `1`
   and `1.0`).
5. **`src/locale.rs`**: `Served` and its `match_locale` (RFC 4647 lookup
   with likely subtags: `zh-TW` finds `zh-Hant`, `sr-Latn` never gets
   Cyrillic `sr`), `list_chain`, and `list_chosen_chain` (which other
   message files supply a message that one lacks), `read_accept_language`,
   `format_number`, `is_right_to_left`, and `name_language` (English
   language names for messages to developers).
6. **`src/write.rs`**: `write_value` writes a message so that reading it
   back gives the same message. `Resource::replace_message` rewrites one
   entry and leaves every other line unchanged. They're for tools that
   edit message files, but at present only this crate's tests call them.

## Change recipes

### Add or change a diagnostic about a message file

1. Report it in `src/resource.rs` (through `Reader`) under the matching
   code, or take the next free one in the series if it's a new kind of
   mistake (check `crates/skate-diagnostics/codes/` and
   `codes/retired.toml`), and write its page there.
2. If it's about Skate's use of the message file rather than the format
   (an unsupported function, a key that can't be a name, a missing
   variant), it belongs in `skate-semantics`' `src/i18n.rs` instead.
3. Add a hand-written case to `tests/resource.rs`; the rendered
   diagnostic is a snapshot in `tests/snapshots/resource__*.snap`. Run
   `make bless` and read the new file.
4. If the docs show the rule, update
   `docs/<minor>/tools/message-files.md`, and add a line to `CHANGELOG.md`.

### Support another MF2 function or option

The parser already accepts any function.

1. Add its meaning to `skate-semantics`' `src/i18n.rs` (its placeholder
   `Kind`).
2. Make the VM write it (`skate-vm`'s `src/value.rs`).
3. If it needs locale data, add the data here, as `format_number` does.
4. Cover it in a corpus feature with a `.mf2` file
   (`corpus/features/translated_messages`, `message_selection`).
5. Document it in `packages/skate/i18n.sk8`, the source of
   `docs/<minor>/std/i18n.md`.

### Update the pinned specifications

Follow `tests/data/README.md`: fetch the files at the new commit, update
the commit there and at the top of `src/resource.rs`, and run the tests.

## Testing it

- **`tests/resource.rs`**: the resource format rule by rule (head,
  entries, multi-line values, escapes, sections, comments, metadata),
  each clean file also checked to write back unchanged. The expectations
  are written by hand. The rendered diagnostics are `insta` snapshots in
  `tests/snapshots/`, which `make bless` rewrites.
- **`tests/conformance.rs`**: the MessageFormat working group's
  conformance tests, vendored unchanged in
  `tests/data/message-format-wg/` (Unicode License, commit named in
  `tests/data/README.md`). Each test's message must parse, or fail with
  the syntax or data model error it expects. The tests don't cover errors
  that only formatting finds. The date and time function tests are left
  out.
- **`tests/data/message-resources/resource.abnf`**: the pinned grammar,
  kept beside `tests/resource.rs`, which follows it.
- **Unit tests** in `src/plural.rs` and `src/locale.rs` (plural rules for
  English, French, Polish; locale matching; number formatting).
- **Corpus:** `corpus/features/translated_messages`, `message_selection`,
  and `unicode_message_keys` (with their `i18n/*.mf2` files) run
  translations through all four stages via `skate-conformance`.
- Run just this crate with `cargo nextest run -p skate-mf2`, or one target
  with `--test resource` or `--test conformance`. Nothing here is in
  `.config/nextest.toml`'s run-alone list; there are no fuzz targets or
  benches.

## Invariants and gotchas

- **The file comes back byte for byte.** Every node keeps its source
  text, and text that couldn't be read is kept as `Item::Invalid`
  (`parse_resource`'s comment). So a tool can rewrite one entry and
  leave comments, blank lines, and line endings unchanged. A change to
  the reader must keep `resource.write() == text`; `read_clean` in
  `tests/resource.rs` asserts it for every clean case.
- **Ranges are bytes.** `MessageError` ranges are byte offsets into the
  message's own text; `Value::locate` maps them into the file through a
  per-byte table (`origins`). Always convert a message error's range
  with it before you report a file position.
- **One matcher for check and run.** The checker (`skate-semantics`),
  `skate check --translations`, and the running server (`skate-std`'s
  `bindLocale`) all choose message files with `locale::Served`. So when the
  checker says which message file supplies a missing message, a visitor gets
  that one. Change matching only there, never in a caller.
- **Numbers arrive as the exact text that Skate shows**, so a
  `decimal`'s trailing zeros count, as CLDR says: English `1` is `one`,
  `1.0` is `other` (`src/plural.rs`).
- **Per-thread caches.** `plural::find_rules` and `format_number` keep
  ICU4X objects per locale in `thread_local!` maps that are never
  cleared. Their keys are the served locales that a program names, so
  the maps stay small. Don't call these functions with tags read from a
  request.
- **`find_smallest_integer` scans up to a million** numbers; it's for the
  checker, not for a request.
- **The specifications are pinned.** The resource grammar and the MF2
  tests are fixed commits (`tests/data/README.md`). To move to a later
  draft is a deliberate change to Skate, not a routine dependency
  update.

## See also

- [`../skate-semantics/README.md`](../skate-semantics/README.md): Skate's
  rules for message files and how messages become templates.
- [`../skate-vm/README.md`](../skate-vm/README.md): filling a translated
  message.
- [`../skate-std/README.md`](../skate-std/README.md): `@skate.i18n`'s
  natives.
- [`../skate-check/README.md`](../skate-check/README.md):
  `--translations`.
- [`../README.md`](../README.md): what every crate is for.
- User docs: `@skate.i18n` (`docs/<minor>/std/i18n.md`),
  Message files (`docs/<minor>/tools/message-files.md`), and the guides
  Translate a page (`docs/<minor>/guides/translate-a-page.md`),
  Plurals and variants (`docs/<minor>/guides/plurals-and-variants.md`),
  Choose a locale (`docs/<minor>/guides/choose-a-locale.md`), and
  Check translations (`docs/<minor>/guides/check-translations.md`).
