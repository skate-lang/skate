# @skate.markdown

```sk8
import @skate.markdown [renderMarkdown, Heading, listHeadings];
```

Needs no [grants](../tools/grants.md).

Text written in Markdown (a README, a comment, a help page) rendered
as [`Html`](html.md#Html) for a page: `import @skate.markdown [renderMarkdown];`.
[`listHeadings`](#listHeadings) gives the same text's headings, for a page's table of
contents.

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Heading`](#Heading) · [`listHeadings`](#listHeadings) · [`renderMarkdown`](#renderMarkdown)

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

#### A page with its contents beside it {#contents}

Each heading with an id becomes an entry that links to it, and
`linkHeadings` gives the heading itself a link a reader can copy. A
heading without an id has nothing to link to, so it's left out.

```sk8
import @skate.html [Html, html];

constant renderEntry = (heading: Heading): Html => {
    constant id = heading.id;
    if (id == null) {
        return html``;
    }
    return html`<li class="level-{heading.level}"><a href="#{id}">{heading.text}</a></li>`;
};

constant helpPage = (text: string): Html =>
    html`<nav><ul>{listHeadings(text, topHeading = 2).map(renderEntry)}</ul></nav>
    <article>{renderMarkdown(text, topHeading = 2, linkHeadings = true)}</article>`;
```

## Types {#types}

### Heading {#Heading}

```sk8
type Heading = {
    level: integer,
    text: string,
    id: string | null,
}
```

A heading in Markdown text, as [`listHeadings`](#listHeadings) finds it.

- `level: integer`: Its level after `topHeading`, from 1 to 6: the `<h…>`
  [`renderMarkdown`](#renderMarkdown) writes it as.
- `text: string`: Its words as a reader sees them, without the markup:
  ``## Run `skate` *now*`` is `'Run skate now'`, and `&amp;` is
  `&`. An image in it is its description, and HTML in it is its
  text, as written. It's a `string`, so a hole in an `html`
  template escapes it.
- `id: string | null`: The id it writes as `{#id}`, without the braces, or `null` when
  it writes none or a heading before it took the same one: the id
  [`renderMarkdown`](#renderMarkdown) gives it.

## Functions and constants {#functions-and-constants}

### renderMarkdown {#renderMarkdown}

```sk8
constant renderMarkdown = (text: string, topHeading: integer = 1, linkHeadings: boolean = false): Html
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
`topHeading` makes it. An id is ASCII letters, digits and
`- _ . $ @ ( ) , [ ]`, enough for the ids `skate doc` gives an item
(`{#Message.setHeader}`, `{#$Item[].map}`); any other braces at the
end (`{#a b}`, `{#a&b}`, `{.class}`, `{key=value}`) are shown as
text, as written, and never become a class or an attribute. When
two headings write the same id, the first keeps it and the later
ones get none. A heading without one gets no `id`: one made from
its words could clash with the page's own.

`linkHeadings = true` ends each heading that has an id with a link
to it, for a reader to follow or copy. `## Field defaults
{#field-defaults}` becomes

```html
<h2 id="field-defaults">Field defaults <a class="heading-link" href="#field-defaults" aria-label="Link to this section">#</a></h2>
```

The label is what a screen reader says in place of the `#`. A
URL's fragment can't hold `[` or `]`, so the link writes them as
`%5B` and `%5D` (`{#$Item[].map}` links to `#$Item%5B%5D.map`), and
the browser decodes them to find the id. A heading without an id
gets no link. To show the link only while the heading is pointed at
or the link has the keyboard's focus, a stylesheet hides it the rest
of the time:

```css
.heading-link { opacity: 0; }
:hover > .heading-link, .heading-link:focus { opacity: 1; }
```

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

### listHeadings {#listHeadings}

```sk8
constant listHeadings = (text: string, topHeading: integer = 1): Heading[]
```

The headings in `text`, written in Markdown, in the order they come:
for a table of contents beside the text that [`renderMarkdown`](#renderMarkdown) gives.
Each has the level, words and id [`renderMarkdown`](#renderMarkdown) gives the same
heading, with the same `topHeading`, so an entry's link goes to its
heading. A heading in a quote or a list is listed too. Only 1 to 6
are levels for `topHeading`, and anything else panics.

```sk8
// [{ level: 2, text: 'Install', id: 'install' }, { level: 3, text: 'By hand', id: null }]
constant contents = listHeadings('# Install {#install}\n\n## By hand', topHeading = 2);
```

Source: `packages/skate/markdown.sk8`
