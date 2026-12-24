# @skate.html

```sk8
import @skate.html [Html, html, ResourceUrl, RefusedUrl, AllowedMetaName, Page];
```

Needs no [grants](../tools/grants.md).

HTML templates, `` html`<p>{name}</p>` ``, and a whole page built from
one. [`Page`](#Page) writes the document that every page needs, and each route
gives it a title and a body. The rules for templates themselves (where
an interpolation can go, and how it's escaped) are in
[*Templates*](../language/templates.md).

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`@toString(ResourceUrl)`](#@toString(ResourceUrl)) · [`AllowedMetaName`](#AllowedMetaName) · [`Html`](#Html) · [`Page`](#Page) · [`Page.create`](#Page.create) · [`RefusedUrl`](#RefusedUrl) · [`ResourceUrl`](#ResourceUrl) · [`ResourceUrl.fromString`](#ResourceUrl.fromString) · [`addMeta`](#Page.addMeta) · [`addScript`](#Page.addScript) · [`addStylesheet`](#Page.addStylesheet) · [`addToHead`](#Page.addToHead) · [`finish`](#Page.finish) · [`html`](#html)

## Recipes {#recipes}

#### A whole page {#whole-page}

First the parts that every page of a site shares, then what one route
adds:

```sk8
// Once, for the whole site:
constant page = Page.create(favicon = '/icon.svg')
    .addStylesheet('/css/site.css')
    .addScript('/js/app.js')
    .addMeta('description', 'Recipes from our kitchen');

// In a route:
constant entryPage = (title: string): Html => page
    .addStylesheet('/css/entry.css')
    .finish({ title, body: html`<h1>{title}</h1>` });
```

Each function returns a `Page` that you can still add to, so the tags
come out in the order you added them. [`Page`](#Page) is written in Skate, in
this file, as any function that returns `Html` could be.

#### What a page loads {#resource-urls}

A value can't choose a URL that a page loads as its own. These are the
URL of a script (SVG's `<script href>` and `xlink:href` too), a
stylesheet or any other `<link>` that loads, a frame, or a plugin, and
the page's `<base>`. An interpolation that starts one of these URLs
must be a [`ResourceUrl`](#ResourceUrl), which is a path on this site or an `https`
URL on an origin that `skate.toml` lists (E0659 otherwise). A URL
written in the template needs no `ResourceUrl`. An interpolation after
a fixed part doesn't need one either, and it holds one segment:

```sk8
// skate.toml: [html] resourceOrigins = ['https://cdn.example']
constant widget = (src: ResourceUrl, version: string): Html => html`
<script src="{src}" defer></script>
<link rel="stylesheet" href="/css/widget-{version}.css" />`;

constant embedded = (src: string): Result<Html, Error> =>
    ok(widget(try ResourceUrl.fromString(src), '2'));
```

**A `<link>` that only names an address doesn't load it**, so it takes
any URL that `<a href>` takes. This is a `<link>` whose `rel` is only
`canonical`, `alternate`, `prev`, `next`, `author`, `license`, or
`me`, written as fixed lowercase text. A page can therefore give its
own absolute address, `<link rel="canonical" href="{address}" />`,
with `address` a `string`. A `<link>` needs a `ResourceUrl` if its
`rel` has any other word, also beside one of these
(`rel="alternate stylesheet"`), or if it has no `rel`.

**A path on this site isn't proof of safety.** Files that people
upload, served from the site's own origin, pass as
`'/uploads/' + name`. Serve uploads from another origin, or never load
them as a script.

[`Page`](#Page)'s helpers take text and make the `ResourceUrl` themselves, and
panic if the URL is refused. A page is a top-level constant, so the
panic stops the program from loading, and doesn't fail a request. If
you already have a `ResourceUrl`, such as an embedded file's
[`toHashedPath()`](embed.md#EmbeddedFile.toHashedPath), put it in a
text template: `` page.addStylesheet(`{css.toHashedPath()}`) ``.
Checking the file that a resource URL loads against a hash
(Subresource Integrity) is **(later)**.

## Types {#types}

### Html {#Html}

```sk8
type Html<$Placeholders> = native
```

Markup, built by an `html` template. `$Placeholders` are the
placeholders that it still has open (`{$title}`), which you fill with
`fill`. `Html` alone (`Html<{}>`) has none, as `string` is `Text<{}>`.
A text template shows the markup as text, `` `{page}` ``. A `string`
never becomes `Html`, because text is never markup. To join an array
of `Html`, call `join` with the markup to put between the items:
`` items.join(html`<hr />`) ``.

### ResourceUrl {#ResourceUrl}

```sk8
type ResourceUrl = opaque(string)
```

A URL that a page can load as its own: a path on this site
(`/js/app.js`), or an `https` URL on an origin listed in
`skate.toml`'s `[html] resourceOrigins`. Only [`ResourceUrl.fromString`](#ResourceUrl.fromString)
makes one. In a template, only a `ResourceUrl` can start
`<script src>` (and SVG's `<script href>` and `xlink:href`), the
`href` of a `<link>` that loads, `<base href>`, `<iframe src>`,
`<object data>`, or `<embed src>`. As text, it's the URL that it
holds.

#### ResourceUrl.fromString {#ResourceUrl.fromString}

```sk8
constant ResourceUrl.fromString = (url: string): Result<ResourceUrl, RefusedUrl>
```

`url` as a [`ResourceUrl`](#ResourceUrl). It must be a path on this site (it starts
with one `/`, not `//` or `/\`), or an `https` URL whose origin (its
host and port) is listed in `[html] resourceOrigins`. Otherwise it
fails with a [`RefusedUrl`](#RefusedUrl) that says why. A space or a control
character anywhere is refused, because a browser drops or trims them.
Percent-encode it instead.

#### @toString(ResourceUrl) {#@toString(ResourceUrl)}

```sk8
constant @toString = (self: ResourceUrl): string
```

### AllowedMetaName {#AllowedMetaName}

```sk8
type AllowedMetaName = 'description' | 'author' | 'keywords'
```

The `<meta>` names that [`Page.addMeta`](#Page.addMeta) takes: those whose `content` is
text for people to read. To write any other tag, use [`Page.addToHead`](#Page.addToHead).

### Page {#Page}

```sk8
type Page = Html<{ title: string, body: Html, head: Html }>
```

A whole HTML document that still needs its `title` and its `body`, and
that you can add to the `head` of. It's an `html` template of a
document, with `{$head}` and `{$body}` still open. Build the parts
that every page shares once, as a top-level constant, and finish the
page in each route:

```sk8
constant page = Page.create(favicon = '/icon.svg').addStylesheet('/site.css');
constant home = page.finish({ title: 'Home', body: html`<p>Hello</p>` });
```

#### Page.create {#Page.create}

```sk8
constant Page.create = (language: string = 'en', favicon: string | null = null): Page
```

A page with nothing in it yet. It has the doctype, `<html lang>` with
`language`, its character set (UTF-8), the viewport that phones need,
its `<title>`, and, when you give a `favicon`, the
`<link rel="icon" />`. It adds no heading of its own. `favicon` must
be a URL that a [`ResourceUrl`](#ResourceUrl) can hold, and anything else panics.

#### addStylesheet {#Page.addStylesheet}

```sk8
constant addStylesheet = (self: Page, url: string): Page
```

Adds a stylesheet to the page's head, after any that you added before
it. The URL must be one that a [`ResourceUrl`](#ResourceUrl) can hold, and anything
else panics.

#### addScript {#Page.addScript}

```sk8
constant addScript = (self: Page, url: string): Page
```

Adds a script to the page's head. The browser loads the script while
it reads the page, and runs it after it has read the page (`defer`),
in the order you added the scripts. The URL must be one that a
[`ResourceUrl`](#ResourceUrl) can hold, and anything else panics.

#### addMeta {#Page.addMeta}

```sk8
constant addMeta = (self: Page, name: AllowedMetaName, content: string): Page
```

Adds a `<meta name="…" content="…" />` tag to the page's head: its
description (which search engines can show under its title), its
author, or its keywords. `content` is escaped. To write any other tag,
use [`Page.addToHead`](#Page.addToHead).

#### addToHead {#Page.addToHead}

```sk8
constant addToHead = (self: Page, markup: Html): Page
```

Adds any other markup to the page's head, such as an Open Graph tag or
a preload.

#### finish {#Page.finish}

```sk8
constant finish = (self: Page, content: { title: string, body: Html }): Html
```

Gives the page its `title` and `body` and closes its head. The page is
then finished, and you can send it.

If you leave out `title` or `body`, it's an error at the call (E0305).
A page sent without `finish` is refused where a finished one is needed
(E0604). The error names what's still open, and suggests
`.finish({ … })`.

## Functions and constants {#functions-and-constants}

### html {#html}

```sk8
constant html
```

The tag of an HTML template: `` html`<p>{name}</p>` `` is an [`Html`](#Html),
with each interpolation escaped by where it sits.

## Errors {#errors}

### RefusedUrl {#RefusedUrl}

```sk8
type RefusedUrl extends Error = {
    url: string,
    reason: string,
    getter message: string,
}
```

A URL that [`ResourceUrl.fromString`](#ResourceUrl.fromString) refused, and why.

Source: `packages/skate/html.sk8`
