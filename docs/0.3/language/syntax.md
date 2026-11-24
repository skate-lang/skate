# Syntax basics

- **Every statement ends with `;`.** Block statements (`if`, `else if`, `for`, `while`, `match`) end with `}` and take no `;`. A declaration whose value ends in `}` still needs one: `constant f = (x) => { … };`.
- **Braces are required** on every block, except an expression-lambda body and `else if` (a fixed two-word form, **provisional**). Blocks only follow a keyword or `=>`: there are no free-standing blocks, and a statement that starts with `{` is an object literal.
- **Conditions are in parentheses:** `if (x > 0) { … }`.
- **Comments:** `//` only. There are no block comments, so every line can be read on its own. Doc comments are `///` and `//!` ([Doc comments](doc-comments.md)).
- **Strings:** `'…'` and `"…"` mean the same thing (no interpolation); the formatter writes `'`. Backtick literals are templates (§11).
- **No hidden characters.** A file reads the way Skate reads it. A direction control (U+202A to U+202E, U+2066 to U+2069), which reorders the text after it on screen, and a control character other than tab and line breaks are refused anywhere, strings, templates and comments included (E0017): write one in a string as an escape, `'\u{202E}'`, and in a template as a hole holding one, `` `x{'\u{202E}'}y` ``. Any other invisible character (`Default_Ignorable_Code_Point` or a format character, such as a zero-width space) is refused in code (E0018), and is text in a string or a comment, where right-to-left text needs the direction marks U+200E, U+200F and U+061C. A byte order mark as a file's first character is skipped, and the formatter removes it. A message names such a character by code point and name, and never prints it.
- **Commas** separate list items, including `match` arms. Trailing commas are allowed everywhere; the formatter adds them to multi-line lists and removes them from single-line ones.
- **Numbers:** `_` may separate digits (`10_000_000`); base prefixes are `0x`, `0o` and `0b`. A literal's type comes from context (§5).
- **Naming:** camelCase for values and functions, PascalCase for types, and acronyms written as words (`HttpError`). This is the standard library's convention; it isn't enforced.
