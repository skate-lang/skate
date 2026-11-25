# @skate.markdown

```sk8
import @skate.markdown [renderMarkdown];
```

Text written in Markdown (a README, a comment, a help page) rendered
as [`Html`](html.md#Html) for a page: `import @skate.markdown [renderMarkdown];`. It
has one function so far.

**On this page:** [Recipes](#recipes) · [Functions and constants](#functions-and-constants)

**All names:** [`renderMarkdown`](#renderMarkdown)

Rendering needs no capability: it's work on the text, and nothing in
it is fetched. CommonMark's own examples run against it in
`skate-std`'s tests; those it renders differently are listed with the
reason (mostly raw HTML).

**(later):** footnotes, syntax highlighting, a base URL for relative
links (which in a README point into the package, not the page), `rel`
on links, a plain-text excerpt, and rendering doc comments with it.

## Recipes {#recipes}

#### A package's README on its page {#markdown}

```sk8
import @skate.html [Html, html];

constant packagePage = (name: string, readme: string): Html =>
    html`<h1>{name}</h1><article>{renderMarkdown(readme, topHeading = 2)}</article>`;
```

## Functions and constants {#functions-and-constants}

### renderMarkdown {#renderMarkdown}

```sk8
constant renderMarkdown = (text: string, topHeading: integer = 1): Html
```

`text`, written in Markdown, as HTML to put in a page. It renders
CommonMark, with GitHub's tables, strikethrough (`~~gone~~`) and task
lists (`- [x] done`): one dialect, with no switches. The result is
[`Html`](html.md#Html), so it goes into an `html` hole or a page's `body` as markup,
and isn't escaped again; text in it is escaped once (`&` and `&amp;`
both become `&amp;`).

`topHeading` is the level a `#` becomes, so a README under a page's
own `<h1>` starts at 2: every heading moves down by the same amount
and stops at `<h6>`. Only 1 to 6 are levels, and anything else
panics.

A heading that ends in `{#id}` gets that `id`, and the braces aren't
shown: `## Field defaults {#field-defaults}` is
`<h2 id="field-defaults">Field defaults</h2>`, at whatever level
`topHeading` makes it. An id is ASCII letters, digits, `-` and `_`;
any other braces at the end (`{#a b}`, `{.class}`, `{key=value}`)
are shown as text, as written, and never become a class or an
attribute. When two headings write the same id, the first keeps it
and the later ones get none. A heading without one gets no `id`:
one made from its words could clash with the page's own.

**Nothing in the text can write markup of its own.** HTML written in
it, a block or a tag in a line (`<script>`, `<img src=x onerror=…>`),
is shown as text, never run. A link's URL passes the check a URL hole
applies (`http`, `https`, `mailto`, `tel` or relative, after entities
are decoded, in any case), and a link that fails, `javascript:` or
`data:` say, is shown as its text alone. `<name@example.com>` links to
`mailto:name@example.com`. An image loads only from an `https` or
relative URL, since one from elsewhere would tell its host who's
reading in plain text; any other is shown as its description. Images
have `loading="lazy"`. A link or image title is escaped as an
attribute. A code block's language becomes `class="language-…"` when
it's letters, digits, `+` and `-` (`rust`, `c++`), and is left out
otherwise.

Source: `packages/skate/markdown.sk8`
