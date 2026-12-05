# @skate.html

```sk8
import @skate.html [Html, html, ResourceUrl, RefusedUrl, AllowedMetaName, Page];
```

Needs no [grants](../tools/grants.md).

HTML templates, `` html`<p>{name}</p>` ``, and a whole page built
from one: [`Page`](#Page) writes the document every page needs, and each route
gives it a title and a body. The rules for templates themselves, where
an interpolation sits and how it's escaped, are in
[*Templates*](../language/templates.md).

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`@toString(ResourceUrl)`](#@toString(ResourceUrl)) · [`AllowedMetaName`](#AllowedMetaName) · [`Html`](#Html) · [`Page`](#Page) · [`Page.create`](#Page.create) · [`RefusedUrl`](#RefusedUrl) · [`ResourceUrl`](#ResourceUrl) · [`ResourceUrl.fromString`](#ResourceUrl.fromString) · [`addMeta`](#Page.addMeta) · [`addScript`](#Page.addScript) · [`addStylesheet`](#Page.addStylesheet) · [`addToHead`](#Page.addToHead) · [`finish`](#Page.finish) · [`html`](#html)

## Recipes {#recipes}

#### A whole page {#whole-page}

What every page of a site shares, then what one route adds:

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

Each addition gives back a `Page` whose head is still open, so tags
come out in the order they were added. [`Page`](#Page) is written in Skate, in
this file, as any function returning `Html` could be.

#### What a page loads {#resource-urls}

A URL a page loads as its own, a script (SVG's `<script href>` and
`xlink:href` too), a stylesheet or any other `<link>` that loads, a
frame, a plugin or the page's `<base>`, can't be chosen by a value:
an interpolation that starts one must be a [`ResourceUrl`](#ResourceUrl), which is
a path on this site or an `https` URL on an origin `skate.toml`
lists (E0659 otherwise). A URL written in the template needs nothing,
and neither does an interpolation after a fixed part, which holds
one segment:

```sk8
// skate.toml: [html] resourceOrigins = ['https://cdn.example']
constant widget = (src: ResourceUrl, version: string): Html => html`
<script src="{src}" defer></script>
<link rel="stylesheet" href="/css/widget-{version}.css" />`;

constant embedded = (src: string): Result<Html, Error> =>
    ok(widget(try ResourceUrl.fromString(src), '2'));
```

**A `<link>` that only names an address doesn't load it**: one
whose `rel` is only `canonical`, `alternate`, `prev`, `next`,
`author`, `license` or `me`, written as fixed lowercase text, takes
any URL `<a href>` takes, so a page can give its own absolute
address, `<link rel="canonical" href="{address}" />` with `address`
a `string`. A `rel` with any other word, a word that loads among
them (`rel="alternate stylesheet"`), or no `rel`, needs a
`ResourceUrl`.

**A path on this site isn't proof of safety**: files people upload,
served from the site's own origin, pass as `'/uploads/' + name`.
Serve uploads from another origin, or never load them as a script.
[`Page`](#Page)'s helpers take text and make the `ResourceUrl` themselves,
panicking on one that's refused: a page is a top-level constant, so
that stops the program loading rather than a request. A `ResourceUrl`
you already have, such as an embedded file's
[`toHashedPath()`](embed.md#EmbeddedFile.toHashedPath), goes in a
text template: `` page.addStylesheet(`{css.toHashedPath()}`) ``. Checking the
file a resource URL loads against a hash (Subresource Integrity) is
**(later)**.

## Types {#types}

### Html {#Html}

```sk8
type Html<$Placeholders> = native
```

Markup, built by an `html` template. `$Placeholders` are the
placeholders it still has open (`{$title}`), filled with `fill`;
`Html` alone (`Html<{}>`) has none, as `string` is `Text<{}>`.
A text template shows its markup as text, `` `{page}` ``; a `string`
never becomes `Html`, since text is never markup. An array of them
joins with a page between them: `` items.join(html`<hr />`) ``.

### ResourceUrl {#ResourceUrl}

```sk8
type ResourceUrl = opaque(string)
```

A URL a page may load as its own: a path on this site (`/js/app.js`),
or an `https` URL on an origin listed in `skate.toml`'s `[html]
resourceOrigins`. Only [`ResourceUrl.fromString`](#ResourceUrl.fromString) makes one, and only a
`ResourceUrl` may start `<script src>` (and SVG's `<script href>` and
`xlink:href`), the `href` of a `<link>` that loads, `<base href>`,
`<iframe src>`, `<object data>` or `<embed src>` in a template. It
shows as the URL it holds.

#### ResourceUrl.fromString {#ResourceUrl.fromString}

```sk8
constant ResourceUrl.fromString = (url: string): Result<ResourceUrl, RefusedUrl>
```

`url` as a [`ResourceUrl`](#ResourceUrl), if it's a path on this site (it starts
with one `/`, not `//` or `/\`) or an `https` URL whose origin, its
host and port, is listed in `[html] resourceOrigins`; a [`RefusedUrl`](#RefusedUrl)
saying why otherwise. A space or a control character anywhere is
refused, since a browser drops or trims them; percent-encode it.

#### @toString(ResourceUrl) {#@toString(ResourceUrl)}

```sk8
constant @toString = (self: ResourceUrl): string
```

### AllowedMetaName {#AllowedMetaName}

```sk8
type AllowedMetaName = 'description' | 'author' | 'keywords'
```

The `<meta>` names [`Page.addMeta`](#Page.addMeta) takes: those whose `content` is text
for people to read. Any other tag is written with [`Page.addToHead`](#Page.addToHead).

### Page {#Page}

```sk8
type Page = Html<{ title: string, body: Html, head: Html }>
```

A whole HTML document, waiting for its `title`, its `body` and anything
more its `head` needs: an `html` template of a document, with `{$head}`
and `{$body}` still open. Build the parts every page shares once, as a
top-level constant, and finish it in each route:

```sk8
constant page = Page.create(favicon = '/icon.svg').addStylesheet('/site.css');
constant home = page.finish({ title: 'Home', body: html`<p>Hello</p>` });
```

#### Page.create {#Page.create}

```sk8
constant Page.create = (language: string = 'en', favicon: string | null = null): Page
```

A page with nothing in it yet: the doctype, `<html lang>` with
`language`, its character set (UTF-8), the viewport phones need, its
`<title>`, and the favicon's `<link rel="icon" />` when one is given. It
adds no heading of its own. `favicon` must be one a [`ResourceUrl`](#ResourceUrl) can
be: anything else panics.

#### addStylesheet {#Page.addStylesheet}

```sk8
constant addStylesheet = (self: Page, url: string): Page
```

Adds a stylesheet to the page's head, after any added before it. The
URL must be one a [`ResourceUrl`](#ResourceUrl) can be: anything else panics.

#### addScript {#Page.addScript}

```sk8
constant addScript = (self: Page, url: string): Page
```

Adds a script to the page's head. It loads while the page is read and
runs once it has been (`defer`), in the order the scripts were added.
The URL must be one a [`ResourceUrl`](#ResourceUrl) can be: anything else panics.

#### addMeta {#Page.addMeta}

```sk8
constant addMeta = (self: Page, name: AllowedMetaName, content: string): Page
```

Adds a `<meta name="…" content="…" />` tag to the page's head: its
description, which search engines may show under its title, its
author or its keywords. `content` is escaped. Any other tag is written
with [`Page.addToHead`](#Page.addToHead).

#### addToHead {#Page.addToHead}

```sk8
constant addToHead = (self: Page, markup: Html): Page
```

Adds any other markup to the page's head: an Open Graph tag, a preload.

#### finish {#Page.finish}

```sk8
constant finish = (self: Page, content: { title: string, body: Html }): Html
```

Gives the page its `title` and `body` and closes its head, so it is
finished and can be sent.

Leaving out `title` or `body` is an error at the call (E0305). A page
sent without `finish` is refused where a finished one is needed
(E0604), naming what's still open, with `.finish({ … })` as the fix.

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

A URL [`ResourceUrl.fromString`](#ResourceUrl.fromString) refused, and why.

Source: `packages/skate/html.sk8`
