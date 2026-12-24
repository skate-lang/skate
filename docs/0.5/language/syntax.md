# Syntax basics

- **Every statement ends with `;`.** Block statements (`if`, `else if`, `for`, `while`, and `match`) end with `}` and take no `;`. A declaration whose value ends in `}` still needs one: `constant f = (x) => { … };`.
- **Braces are required** on every block. The two exceptions are the body of an expression lambda (`(x) => x + 1`) and `else if` (a fixed two-word form, **provisional**). A block only follows a keyword or `=>`. There are no free-standing blocks: a statement that starts with `{` is an object literal.
- **Conditions are in parentheses:** `if (x > 0) { … }`.
- **Comments:** `//` only. There are no block comments, so every line can be read on its own. Doc comments are `///` and `//!` ([Doc comments](doc-comments.md)).
- **Strings:** `'…'` and `"…"` mean the same thing (no interpolation); the formatter writes `'`. Backtick literals are templates ([Templates](templates.md)).
- **No hidden characters.** A file reads the way Skate reads it. Skate treats characters you can't see in one of three ways:
  - **Refused anywhere, in strings, templates, and comments too** (E0017): a direction control (U+202A to U+202E, U+2066 to U+2069), which reorders the text after it on screen, and a control character other than tab and line breaks. In a string, write one as an escape, `'\u{202E}'`. In a template, write an interpolation that holds one, `` `x{'\u{202E}'}y` ``.
  - **Refused in code only** (E0018): any other invisible character (`Default_Ignorable_Code_Point` or a format character, such as a zero-width space). In a string or a comment it is text, because right-to-left text needs the direction marks U+200E, U+200F, and U+061C.
  - **Skipped:** a byte order mark as a file's first character. The formatter removes it.

  A message names such a character by code point and name, and never prints it.
- **Commas** separate list items, including `match` arms. Trailing commas are allowed everywhere; the formatter adds them to multi-line lists and removes them from single-line ones.
- **Numbers:** `_` may separate digits (`10_000_000`). The base prefixes are `0x`, `0o`, and `0b`. A literal's type comes from context ([Primitive types and numbers](primitive-types.md)).
- **Naming:** camelCase for values and functions, PascalCase for types, and acronyms written as words (`HttpError`). This is the standard library's convention; it isn't enforced.
