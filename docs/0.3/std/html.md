# @skate.html

```sk8
import @skate.html [Html, html, AllowedMetaName, Page];
```

HTML templates, `` html`<p>{name}</p>` ``, and a whole page built
from one: [`Page`](#Page) writes the document every page needs, and each route
gives it a title and a body. The rules for templates themselves, where
a hole sits and how it's escaped, are in
[*Templates*](../language/templates.md).

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`AllowedMetaName`](#AllowedMetaName) · [`Html`](#Html) · [`Page`](#Page) · [`Page.create`](#Page.create) · [`addMeta`](#Page.addMeta) · [`addScript`](#Page.addScript) · [`addStylesheet`](#Page.addStylesheet) · [`addToHead`](#Page.addToHead) · [`finish`](#Page.finish) · [`html`](#html)

Needs no [grants](../tools/grants.md).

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

## Types {#types}

### Html {#Html}

```sk8
type Html<$Params> = native
```

Markup, built by an `html` template. `$Params` are the placeholders it
still has open (`{$title}`), filled with `fill`; `Html` alone
(`Html<{}>`) has none, as `string` is `Text<{}>`. There is no
conversion between `Html` and `string` either way.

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
adds no heading of its own.

#### addStylesheet {#Page.addStylesheet}

```sk8
constant addStylesheet = (self: Page, url: string): Page
```

Adds a stylesheet to the page's head, after any added before it. The
URL goes through the same check as any `href`.

#### addScript {#Page.addScript}

```sk8
constant addScript = (self: Page, url: string): Page
```

Adds a script to the page's head. It loads while the page is read and
runs once it has been (`defer`), in the order the scripts were added.
The URL goes through the same check as any `src`.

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
with each hole escaped by where it sits.

Source: `packages/skate/html.sk8`
