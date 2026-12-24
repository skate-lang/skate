# Plurals and variants

You can't translate a count by putting a number in a sentence, because each language has its own plural forms. English says "1 note" and "2 notes". French uses the singular for both "0 note" and "1 note". Polish has one form for 2 to 4 and another for 5 and up.

A message chooses between **variants** with `.match`, and each language's message file writes the variants that its grammar needs ([*Choosing between variants*](../std/i18n.md#variants)).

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

- **`.input {$count :integer}`** says that the placeholder is an `integer`. So `t.entries.count` is a `Text<{ count: integer }>`, and Skate checks `fill({ count: query.count })` like any call ([*Placeholders and numbers*](../std/i18n.md#placeholders)).
- **`.match $count`** chooses by the language's plural rules, from the Unicode CLDR. English has `one` and `other`. French puts 0 and 1 in `one`. Polish has `one`, `few`, `many`, and `other`. `*` matches anything, and every message with a `.match` needs a `*` variant.
- **A key that's a number, `0`, matches that number exactly**, before any category, so the page says "No notes yet." and not "0 notes." The French message file does the same. Without that key, French would say "0 note.", which is correct grammar but isn't what the page wants to say.
- **A language's message file writes its own categories.** A Polish message file without `few` gets a warning (L0017). A category that no count below a million reaches, such as French `many`, isn't required.

## Numbers in the text {#numbers}

Skate writes a number the way the message's language writes it: `1,234` in English, `1 234` in French (with a narrow no-break space), and `1.234` in German. The code passes an `integer`, or a `decimal` for `:number`, and never formats the number itself ([*Placeholders and numbers*](../std/i18n.md#placeholders)).

When a placeholder is filled with text, Skate puts two invisible characters around the text, U+2068 and U+2069. They stop a name written right to left from reordering the sentence around it. When a test compares a page's text with a string, write these characters as escapes, `'Hello, \u{2068}Ada\u{2069}!'`, as [the example's tests](check-translations.md#tests) do.

## Choosing on a word {#words}

`.match` can also choose on a string. Use this when a sentence's grammar depends on something other than a count: the kind of item, for example, or the form of address.

```text
saved =
  .input {$kind :string}
  .match $kind
  note   {{Your note is saved.}}
  list   {{Your list is saved.}}
  *      {{It's saved.}}
```

A `:string` key matches exactly, and `*` matches every other value, so a new kind has a sensible sentence before you write its own. You may first `fill` only some placeholders of a message that selects. Skate chooses the variant once every selector (a value that the message chooses by) has a value ([*Choosing between variants*](../std/i18n.md#variants)).
