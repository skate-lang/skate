# Message files

A site's text in each language lives in **message catalogs**, `.mf2` files beside the code: one per language and group of messages (`i18n/pages.en.mf2`, `i18n/pages.fr.mf2`). Each is a **W3C Message Resources** file, whose grammar Skate pins (`resource.abnf` of `github.com/w3c/message-resources`, commit `8ad2f591`, 2026-10-20), and each message is written in **Unicode MessageFormat 2** (MF2):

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

- **The head** holds comments about the whole file, then its metadata, then a `---` line. **`@locale` is required** and names the file's language as a BCP 47 tag (E0741 when it's missing, when the metadata doesn't lead straight to `---`, when a message stands above it, or for a second `---`).
- **Below it, each line is a message, a section header, a comment, metadata or empty** (E0740 otherwise). A message is `key = text`, with no quotes: apostrophes need nothing. **A message continues on indented lines**, each trimmed, with empty lines at its start and end left out, so a `.match` reads one variant per line; `\ ` keeps a space at a line's start or end, `\n`, `\t` and `é` name characters, and a `\` before a line break joins the lines. MF2's own escapes (`\{`, `\}`, `\|`, `\\`) pass through as written. **`[section]` headers** put their path before each key below them, up to the next header (`[entry]` then `count` is `entry.count`); sections don't nest, so each header writes its full path, and a key may have dots of its own (`entry.count = …`). The same key twice in a file is refused (E0744).
- **A `#` comment directly above a message is that message's note** for whoever translates it; an empty line between them detaches it. Metadata (`@name value`) attaches to the message or section right below it.
- **Each message must be valid MF2** (E0742 for its syntax, E0743 for its rules about declarations and variants), with the error pointed at the place in the `.mf2` file. Which MF2 functions a catalog may use, and what each message takes in code, are `@skate.i18n`'s to check.
- **The parser keeps every comment and blank line**, so a catalog read by a tool and written back is the same file, byte for byte.
