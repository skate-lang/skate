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

**The defaults are safe for text anyone wrote**: a visitor's comment
renders with no ids of its own (they're the page's to give) and with
`rel="nofollow ugc"` on its links to other sites. The page says when
the text may name its headings (`idPrefix`) and what its links say
(`linkRel`).

**(later):** footnotes, syntax highlighting, a base URL for relative
links (which in a README point into the package, not the page), a
plain-text excerpt, and rendering doc comments with it.

## Recipes {#recipes}

#### A visitor's comment {#comment}

Nothing to remember: no id from the text can clash with the page's,
and a link out tells search engines the site doesn't vouch for it.

```sk8
import @skate.html [Html, html];

constant renderComment = (author: string, text: string): Html =>
    html`<article><h3>{author}</h3>{renderMarkdown(text, topHeading = 4)}</article>`;
```

#### A visitor's post with its contents beside it {#contents}

`idPrefix` gives the text's ids a start of the page's choosing, so
the post's `{#install}` is `post-7-install` on the page, and a link
in it to `#install` goes there. Put the item's own id in the prefix,
so two posts on one page can't write the same id. Each heading with
an id becomes an entry that links to it, and `linkHeadings` gives
the heading itself a link a reader can copy. A heading without an id
has nothing to link to, so it's left out.

```sk8
import @skate.html [Html, html];

constant renderEntry = (heading: Heading): Html => {
    constant id = heading.id;
    if (id == null) {
        return html``;
    }
    return html`<li class="level-{heading.level}"><a href="#{id}">{heading.text}</a></li>`;
};

constant renderPost = (id: integer, text: string): Html => {
    constant prefix = `post-{id}-`;
    return html`<nav><ul>{listHeadings(text, topHeading = 2, idPrefix = prefix).map(renderEntry)}</ul></nav>
    <article>{renderMarkdown(text, topHeading = 2, linkHeadings = true, idPrefix = prefix)}</article>`;
};
```

#### The site's own text {#own-text}

A README the site ships, or its help pages, can keep the ids it
writes as they are and vouch for its links: `idPrefix = ''` hands the
text the page's ids, and `linkRel = ''` writes no `rel`. Never pass
these for text a visitor wrote.

```sk8
import @skate.html [Html, html];

constant packagePage = (name: string, readme: string): Html =>
    html`<h1>{name}</h1><article>{renderMarkdown(readme, topHeading = 2, idPrefix = '', linkRel = '')}</article>`;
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
  text, as written. It's a `string`, so an interpolation in an
  `html` template escapes it.
- `id: string | null`: The id it has on the page: the `idPrefix` and then the one it
  writes as `{#id}`, without the braces. `null` with no `idPrefix`,
  when it writes none, or when a heading before it took the same
  one: the id [`renderMarkdown`](#renderMarkdown) gives it.

## Functions and constants {#functions-and-constants}

### renderMarkdown {#renderMarkdown}

```sk8
constant renderMarkdown = (text: string, topHeading: integer = 1, linkHeadings: boolean = false, idPrefix: string | null = null, linkRel: string = 'nofollow ugc'): Html
```

`text`, written in Markdown, as HTML to put in a page. It renders
CommonMark, with GitHub's tables, strikethrough (`~~gone~~`) and task
lists (`- [x] done`): one dialect, with no switches. The result is
[`Html`](html.md#Html), so it goes into an `html` interpolation or a page's `body`
as markup, and isn't escaped again; text in it is escaped once (`&`
and `&amp;` both become `&amp;`).

`topHeading` is the level a `#` becomes, so a README under a page's
own `<h1>` starts at 2: every heading moves down by the same amount
and stops at `<h6>`. Only 1 to 6 are levels, and anything else
panics.

**Ids are the page's.** A heading that ends in `{#id}` asks for that
`id`, and the braces aren't shown. With `idPrefix` left `null` it
gets none: `## Field defaults {#field-defaults}` is
`<h2>Field defaults</h2>`, so nothing a visitor writes can take an
id the page uses, or point the page's own links at the visitor's
text. With a prefix, the id is the prefix and then the one written:
`idPrefix = 'post-7-'` makes it `<h2 id="post-7-field-defaults">`,
at whatever level `topHeading` makes it, and a link in the text to
`#field-defaults` goes to `#post-7-field-defaults`. Put the item's
own id in the prefix (`post-{post.id}-`), so two texts on one page
can't write the same id. `idPrefix = ''` gives the text the page's
ids as written, for the site's own text only. An id is ASCII
letters, digits and `- _ . $ @ ( ) , [ ]`, enough for the ids `skate
doc` gives an item (`{#Message.setHeader}`, `{#$Item[].map}`), and a
prefix holds the same characters (anything else panics); any other
braces at the end (`{#a b}`, `{#a&b}`, `{.class}`, `{key=value}`)
are shown as text, as written, and never become a class or an
attribute. When two headings write the same id, the first keeps it
and the later ones get none. A heading without one gets no `id`: one
made from its words could clash with the page's own.

`linkHeadings = true` ends each heading that has an id with a link
to it, for a reader to follow or copy. It needs an `idPrefix`, since
without one no heading has an id, and panics without one. `## Field
defaults {#field-defaults}` with `idPrefix = ''` becomes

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
is shown as text, never run. A link's URL passes the check a URL
interpolation applies (`http`, `https`, `mailto`, `tel` or relative,
after entities are decoded, in any case), and a link that fails,
`javascript:` or `data:` say, is shown as its text alone.
`<name@example.com>` links to `mailto:name@example.com`. An image
loads only from an `https` or relative URL, since one from elsewhere
would tell its host who's reading in plain text; any other is shown
as its description, and so is one starting with two of `/` and `\`
(`//host/cat.png`, which a browser loads from that host). An image
from another `https` host still tells it who's reading: a page
showing visitors' text can stop that with an `img-src` in its
content security policy. Images have `loading="lazy"`.

**A link to another site gets `rel="nofollow ugc"`**, telling search
engines the site doesn't vouch for it, so a comment form isn't worth
filling with links: a link with a scheme (`https:`, `http:`) or
starting `//`, not one on this site, to `#` a place on the page,
`mailto:` or `tel:`. `linkRel` sets what it gets: words of ASCII
letters, digits and `-`, one space apart (anything else panics), or
`''` for none, for the site's own text. No link opens a new window,
so none needs `noopener`. A link or image title is escaped as an
attribute. A code block's language becomes `class="language-…"` when
it's letters, digits, `+` and `-` (`rust`, `c++`), and is left out
otherwise.

### listHeadings {#listHeadings}

```sk8
constant listHeadings = (text: string, topHeading: integer = 1, idPrefix: string | null = null): Heading[]
```

The headings in `text`, written in Markdown, in the order they come:
for a table of contents beside the text that [`renderMarkdown`](#renderMarkdown) gives.
Each has the level, words and id [`renderMarkdown`](#renderMarkdown) gives the same
heading, with the same `topHeading` and `idPrefix`, so an entry's
link goes to its heading. A heading in a quote or a list is listed
too. Only 1 to 6 are levels for `topHeading`, and anything else
panics, as an `idPrefix` [`renderMarkdown`](#renderMarkdown) refuses does.

```sk8
// [{ level: 2, text: 'Install', id: 'help-install' }, { level: 3, text: 'By hand', id: null }]
constant contents = listHeadings('# Install {#install}\n\n## By hand', topHeading = 2, idPrefix = 'help-');
```

Source: `packages/skate/markdown.sk8`
