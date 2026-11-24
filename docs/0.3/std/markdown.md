# @skate.markdown

## Markdown {#markdown}

```sk8
import @skate.markdown [renderMarkdown];

constant packagePage = (name: string, readme: string): Html =>
    html`<h1>{name}</h1><article>{renderMarkdown(readme, topHeading = 2)}</article>`;
```

`@skate.markdown` turns text written in Markdown (a README, a comment, a help page) into `Html` for a page. It has one function so far.

- **`renderMarkdown(text, topHeading = 1)`** renders CommonMark, with GitHub's tables, strikethrough (`~~gone~~`) and task lists (`- [x] done`): one dialect, with no switches. The result is `Html`, so it goes into an `html` hole or a `Page`'s `body` as markup, and isn't escaped again; text in it is escaped once (`&` and `&amp;` both become `&amp;`).
- **`topHeading`** is the level a `#` becomes, so a README under a page's own `<h1>` starts at 2; every heading moves down by the same amount and stops at `<h6>`. Only 1 to 6 are levels, and anything else panics. Headings get no `id`, since a generated one could clash with the page's own.
- **Nothing in the text can write markup of its own.** HTML written in it, a block or a tag in a line (`<script>`, `<img src=x onerror=…>`), is shown as text, as in doc comments. A link's URL passes the check a URL hole applies (`http`, `https`, `mailto`, `tel` or relative, after entities are decoded, in any case), and a link that fails, `javascript:` or `data:` say, is shown as its text alone. `<name@example.com>` links to `mailto:name@example.com`. An image loads only from an `https` or relative URL, since one from elsewhere would tell its host who's reading in plain text; any other is shown as its description. Images have `loading="lazy"`. A link or image title is escaped as an attribute. A code block's language becomes `class="language-…"` when it's letters, digits, `+` and `-` (`rust`, `c++`), and is left out otherwise.
- **It needs no capability**: rendering is work on the text, and nothing in it is fetched.
- CommonMark's own examples run against it in `skate-std`'s tests; those it renders differently are listed with the reason (mostly raw HTML).
- **(later):** footnotes, heading anchors, syntax highlighting, a base URL for relative links (which in a README point into the package, not the page), `rel` on links, a plain-text excerpt, and rendering doc comments with it.
