# @skate.markdown

```sk8
import @skate.markdown [renderMarkdown, Heading, listHeadings];
```

Needs no [permissions](../tools/permissions.md).

Text written in Markdown (a README, a comment, or a help page),
rendered as [`Html`](html.md#Html) for a page:
`import @skate.markdown [renderMarkdown];`. [`listHeadings`](#listHeadings) gives the
headings of the same text, for a page's table of contents.

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`Heading`](#Heading) · [`listHeadings`](#listHeadings) · [`renderMarkdown`](#renderMarkdown)

Rendering needs no permission, because it only works on the text and
fetches nothing. The tests of `skate-std` run CommonMark's own
examples against it. They list each example that it renders
differently, with the reason (mostly raw HTML).

**The defaults are safe for text that anyone wrote.** A visitor's
comment renders with no ids of its own, because only the page can give
ids, and its links to other sites have `rel="nofollow ugc"`. Your code
says when the text can name its headings (`idPrefix`) and which `rel`
its links get (`linkRel`).

**(later):** footnotes, syntax highlighting, a base URL for relative
links (which in a README point into the package, not the page), a
plain-text excerpt, and rendering doc comments with it.

## Recipes {#recipes}

#### A visitor's comment {#comment}

You don't have to set anything. No id from the text can clash with the
page's ids, and a link to another site tells search engines that your
site doesn't vouch for it.

```sk8
import @skate.html [Html, html];

constant renderComment = (author: string, text: string): Html =>
    html`<article><h3>{author}</h3>{renderMarkdown(text, topHeading = 4)}</article>`;
```

#### A visitor's post with its contents beside it {#contents}

`idPrefix` puts a prefix that you choose in front of the text's ids.
The post's `{#install}` is then `post-7-install` on the page, and a
link in the post to `#install` goes there. Put the item's own id in
the prefix, so that two posts on one page can't write the same id.
Each heading with an id becomes an entry that links to it, and
`linkHeadings` gives the heading itself a link that a reader can copy.
A heading without an id has nothing to link to, so it's left out.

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

For a README that the site ships, or its help pages, you can keep the
ids as written and vouch for the links. `idPrefix = ''` lets the text
use the page's ids, and `linkRel = ''` writes no `rel`. Never pass
these for text that a visitor wrote.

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

- `level: integer`: Its level after `topHeading`, from 1 to 6. [`renderMarkdown`](#renderMarkdown) writes
  the heading as the `<h…>` of this level.
- `text: string`: Its words as a reader sees them, without the markup:
  ``## Run `skate` *now*`` is `'Run skate now'`, and `&amp;` is `&`.
  For an image in the heading, it has the image's description, and
  for HTML, the HTML as written. It's a `string`, so an
  interpolation in an `html` template escapes it.
- `id: string | null`: The id that the heading has on the page, as [`renderMarkdown`](#renderMarkdown) gives
  it: the `idPrefix` and then the id that the heading writes as
  `{#id}`, without the braces. It's `null` with no `idPrefix`, when
  the heading writes no id, or when a heading before it took the
  same one.

## Functions and constants {#functions-and-constants}

### renderMarkdown {#renderMarkdown}

```sk8
constant renderMarkdown = (text: string, topHeading: integer = 1, linkHeadings: boolean = false, idPrefix: string | null = null, linkRel: string = 'nofollow ugc'): Html
```

`text`, written in Markdown, as HTML to put in a page. It renders
CommonMark, with GitHub's tables, strikethrough (`~~gone~~`), and task
lists (`- [x] done`). This is the only dialect, and it has no options.
The result is [`Html`](html.md#Html), so it goes into an `html` interpolation or a
page's `body` as markup, and isn't escaped again. Text in it is
escaped once (`&` and `&amp;` both become `&amp;`).

`topHeading` is the level that a `#` becomes, so a README under a
page's own `<h1>` starts at 2. Every heading moves down by the same
amount, and stops at `<h6>`. The levels are 1 to 6, and anything else
panics.

**The page controls the ids.** A heading that ends in `{#id}` asks for
that `id`, and the braces aren't shown. If `idPrefix` is `null`, the
default, the heading gets no id: `## Field defaults {#field-defaults}`
is `<h2>Field defaults</h2>`. So nothing that a visitor writes can
take an id that the page uses, or point the page's own links at the
visitor's text.

With a prefix, the id is the prefix and then the id as written.
`idPrefix = 'post-7-'` makes the heading
`<h2 id="post-7-field-defaults">`, at the level that `topHeading`
gives. A link in the text to `#field-defaults` goes to
`#post-7-field-defaults`. Put the item's own id in the prefix
(`post-{post.id}-`), so that two texts on one page can't write the
same id. `idPrefix = ''` gives the headings their ids as written. Use
it only for the site's own text.

An id is ASCII letters, digits, and `- _ . $ @ ( ) , [ ]`, which is
enough for the ids that `skate doc` gives an item
(`{#Message.setHeader}`, `{#$Item[].map}`). A prefix holds the same
characters, and anything else panics. Any other braces at the end
(`{#a b}`, `{#a&b}`, `{.class}`, `{key=value}`) are shown as text, as
written, and never become a class or an attribute. When two headings
write the same id, the first keeps it and the later ones get none. A
heading that writes no id gets none, because an id made from its words
could clash with the page's own.

`linkHeadings = true` ends each heading that has an id with a link to
it, for a reader to follow or copy. It needs an `idPrefix`, because no
heading has an id without one, and panics if there is none.
`## Field defaults {#field-defaults}` with `idPrefix = ''` becomes

```html
<h2 id="field-defaults">Field defaults <a class="heading-link" href="#field-defaults" aria-label="Link to this section">#</a></h2>
```

The label is what a screen reader says in place of the `#`. A URL's
fragment can't hold `[` or `]`, so the link writes them as `%5B` and
`%5D` (`{#$Item[].map}` links to `#$Item%5B%5D.map`), and the browser
decodes them to find the id. A heading without an id gets no link. If
you want to show the link only while the pointer is on the heading or
the link has the keyboard's focus, hide it the rest of the time with a
stylesheet:

```css
.heading-link { opacity: 0; }
:hover > .heading-link, .heading-link:focus { opacity: 1; }
```

**Nothing in the text can write markup of its own.** HTML written in
it, a block or a tag in a line (`<script>`, `<img src=x onerror=…>`),
is shown as text and never run. A link's URL must pass the check that
a URL interpolation applies: `http`, `https`, `mailto`, `tel`, or
relative, after entities are decoded, in any case. If a link fails,
such as one with `javascript:` or `data:`, only its text is shown.
`<name@example.com>` links to `mailto:name@example.com`.

An image loads only from an `https` or relative URL, because a request
to any other would tell its host, in plain text, who is reading. Any
other image is shown as its description. So is an image whose URL
starts with two of `/` and `\` (`//host/cat.png`, which a browser
loads from that host). An image from another `https` host still tells
that host who is reading. To stop that on a page that shows visitors'
text, put an `img-src` in its content security policy. Images have
`loading="lazy"`.

**A link to another site gets `rel="nofollow ugc"`**, which tells
search engines that your site doesn't vouch for it, so that spammers
gain nothing by filling a comment form with links. This is a link with
a scheme (`https:`, `http:`) or one that starts with `//`. It isn't a
link on this site, a link to a place on the page (`#`), or a `mailto:`
or `tel:` link. `linkRel` sets the link's `rel`. It's words of ASCII
letters, digits, and `-`, one space apart (anything else panics), or
`''` for none, for the site's own text. No link opens a new window, so
none needs `noopener`.

The title of a link or an image is escaped as an attribute. A code
block's language becomes `class="language-…"` when it's letters,
digits, `+`, and `-` (`rust`, `c++`), and is left out otherwise.

### listHeadings {#listHeadings}

```sk8
constant listHeadings = (text: string, topHeading: integer = 1, idPrefix: string | null = null): Heading[]
```

The headings in `text`, written in Markdown, in order, for a table of
contents beside the text that [`renderMarkdown`](#renderMarkdown) gives. With the same
`topHeading` and `idPrefix`, each has the level, words, and id that
[`renderMarkdown`](#renderMarkdown) gives that heading, so an entry's link goes to its
heading. A heading in a quote or a list is included too. The levels
for `topHeading` are 1 to 6, and anything else panics. An `idPrefix`
that [`renderMarkdown`](#renderMarkdown) refuses panics here too.

```sk8
// [{ level: 2, text: 'Install', id: 'help-install' }, { level: 3, text: 'By hand', id: null }]
constant contents = listHeadings('# Install {#install}\n\n## By hand', topHeading = 2, idPrefix = 'help-');
```

Source: `packages/skate/markdown.sk8`
