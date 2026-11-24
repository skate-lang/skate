# Plurals and variants

A count can't be translated by putting a number in a sentence: English says "1 note" and "2 notes", French says "0 note" and "1 note" in the singular, Polish has a form for 2 to 4 and another for 5 and up. A message chooses between **variants** with `.match`, and each language's catalog writes the variants its grammar needs ([*Choosing between variants*](../std/i18n.md#variants)).

## A count {#counts}

The example's count, in English:

```text
[entries]
# How many notes there are.
count =
  .input {$count :integer}
  .match $count
  0   {{No notes yet.}}
  one {{{$count} note.}}
  *   {{{$count} notes.}}
```

- **`.input {$count :integer}`** says the placeholder is an `integer`, so `t.entries.count` is a `Text<{ count: integer }>`, and `fill({ count: query.count })` is checked like any call ([*Placeholders and numbers*](../std/i18n.md#placeholders)).
- **`.match $count`** chooses by the language's plural rules, from the Unicode CLDR: English has `one` and `other`; French puts 0 and 1 in `one`; Polish has `one`, `few`, `many` and `other`. `*` matches anything, and every message that matches needs one.
- **A key that's a number, `0`, matches that number exactly**, before any category, so "No notes yet." replaces "0 notes." The French catalog does the same: without it, French would say "0 note.", correctly singular but not what the page wants to say.
- **A language's catalog writes its own categories.** A Polish catalog without `few` is a warning (L0017); a category no count below a million reaches, such as French `many`, isn't required.

## Numbers in the text {#numbers}

A number is written as the message's language writes it: `1,234` in English, `1 234` in French (with a narrow no-break space), `1.234` in German. The code passes an `integer`, or a `decimal` for `:number`, and never formats it itself ([*Placeholders and numbers*](../std/i18n.md#placeholders)).

A filled text placeholder sits between two invisible characters, U+2068 and U+2069, so a name written right to left can't reorder the sentence around it. A test that compares a page's text with a string writes them as escapes, `'Hello, \u{2068}Ada\u{2069}!'`, as [the example's tests](check-translations.md#tests) do.

## Choosing on a word {#words}

`.match` also chooses on a string, for a sentence whose grammar depends on something other than a count: a message for each kind of item, or each form of address a language has.

```text
saved =
  .input {$kind :string}
  .match $kind
  note   {{Your note is saved.}}
  list   {{Your list is saved.}}
  *      {{It's saved.}}
```

A `:string` key matches exactly, and `*` catches the rest, so a new kind reads sensibly before its sentence is written. `fill` may give a selecting message some of its placeholders first; the variant is chosen once every selector has a value ([*Choosing between variants*](../std/i18n.md#variants)). Next: [*Check translations*](check-translations.md).
