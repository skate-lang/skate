# Message files

A site's text in each language is in **message files**, which are `.mf2` files beside the code. There's one file for each language and group of messages (`i18n/pages.en.mf2`, `i18n/pages.fr.mf2`). Each file is a **W3C Message Resources** file, and Skate pins the version of the grammar (`resource.abnf` of `github.com/w3c/message-resources`, commit `8ad2f591`, 2026-10-20). Each message is written in **Unicode MessageFormat 2** (MF2):

```text
# The guestbook's pages, in English.
@locale en
---

# Greets a visitor who has signed before.
welcomeBack = Welcome back, {$name}!

[entry]
count =
  .input {$count :integer}
  .match $count
  one {{{$count} entry so far.}}
  *   {{{$count} entries so far.}}
```

- **The head** holds comments about the whole file, then its metadata, then a `---` line. **`@locale` is required**, and names the file's language as a BCP 47 tag. E0741 reports a head with no `@locale`, metadata that doesn't lead straight to `---`, a message above the `---`, or a second `---`.
- **Below the head, each line is a message, a section header, a comment, metadata, or empty** (E0740 otherwise).
  - **A message** is `key = text`, with no quotes, so you don't escape an apostrophe. The same key twice in a file is refused (E0744).
  - **A message continues on indented lines**, so a `.match` has one variant per line. Skate trims each line, and leaves out empty lines at the message's start and end.
  - **Escapes:** `\ ` keeps a space at a line's start or end, `\n`, `\t`, and `\u00e9` name characters, and a `\` before a line break joins the lines. MF2's own escapes (`\{`, `\}`, `\|`, `\\`) pass through as written.
  - **A `[section]` header** puts its path before each key below it, up to the next header (`[entry]` then `count` is `entry.count`). Sections don't nest, so each header writes its full path. A key may have dots of its own (`entry.count = …`).
- **A `#` comment directly above a message is a note** for the person who translates that message. An empty line between them separates the comment from the message. Metadata (`@name value`) attaches to the message or section right below it.
- **Each message must be valid MF2.** E0742 reports a mistake in its syntax, and E0743 a mistake in its declarations or variants. The error points at the place in the `.mf2` file. `@skate.i18n` checks which MF2 functions a message file may use, and what each message takes in code.
- **The parser keeps every comment and blank line**, so when a tool reads a message file and writes it back, the file is the same, byte for byte.
