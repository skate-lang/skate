# @skate.xml

```sk8
import @skate.xml [Xml, xml, InvalidDocument];
```

Needs no [permissions](../tools/permissions.md).

XML templates, `` xml`<loc>{url}</loc>` ``, and the bytes of a whole
document to send: an Atom feed, a sitemap, or an XML API's request
body. You write an `xml` template as you write an `html` one. The
rules for both (where an interpolation can go, and how it's escaped)
are in [*Templates*](../language/templates.md#xml).

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`InvalidDocument`](#InvalidDocument) · [`Xml`](#Xml) · [`toBytes`](#Xml.toBytes) · [`xml`](#xml)

## Recipes {#recipes}

#### A feed {#feed}

Each entry is a fragment. An array of them joins in the feed, and
[`Xml.toBytes`](#Xml.toBytes) makes the document:

```sk8
import @skate.http [Response];

type Post = { id: string, title: string, body: string, day: string };

constant renderEntry = (post: Post): Xml => xml`
<entry>
  <title>{post.title}</title>
  <id>https://example.com/news/{post.id}</id>
  <link href="https://example.com/news/{post.id}" />
  <updated>{post.day}T00:00:00Z</updated>
  <content type="html">{post.body}</content>
</entry>`;

constant renderFeed = (posts: Post[]): Xml => xml`
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>News</title>
  <id>https://example.com/news</id>
  {posts.map(renderEntry)}
</feed>`;

constant sendFeed = (response: Response, posts: Post[]): Result<Response, Error> =>
    ok(response.setBody(try renderFeed(posts).toBytes(), 'application/atom+xml'));
```

If a post's body is `Html`, it goes in the same way: the template
shows its markup, escaped, as Atom's `type="html"` needs. `setBody`
sends any `…+xml` type with `Content-Security-Policy: sandbox`, which
a feed reader ignores.

#### What it guarantees {#guarantees}

**Every `Xml` is well-formed XML 1.0, whatever its interpolations
hold.** [`Xml.toBytes`](#Xml.toBytes) gives a well-formed document in UTF-8, or says
what to change. No value can add an element, an attribute, a comment,
or an entity. `skate check` checks each literal. A document's
namespace prefixes are checked when the document is made, because an
entry can use a prefix that the feed around it declares.

**It doesn't check**:

- **whether it's valid for a vocabulary**: nothing checks that an Atom
  entry has an `<id>`, or that `<updated>` holds a date;
- **URLs**: XML has no URL attributes, so `href="{url}"` is escaped,
  but its scheme isn't checked. If a visitor gave the URL, check it
  where it's made;
- **what a browser does with it**: the `xml` label doesn't know SVG or
  XHTML. So `` xml`<svg><script>{code}</script></svg>` `` is
  well-formed, and runs `code` in a browser that shows it. Send XML
  with `setBody`, which sandboxes it, and make a page's markup with
  `html`.

Reading XML is **(later)**. A reader will never make an `Xml`.

## Types {#types}

### Xml {#Xml}

```sk8
type Xml<$Placeholders> = native
```

XML, built by an `xml` template: one or more elements, with text
around them. `$Placeholders` are the placeholders that it still has
open (`{$title}`), which you fill with `fill`. `Xml` alone (`Xml<{}>`)
has none. A text template shows the XML as text, `` `{feed}` ``,
unchecked and without the declaration that [`Xml.toBytes`](#Xml.toBytes) writes. A
`string` never becomes `Xml`. Join fragments with `+`. To join an
array of fragments with another between them, use `join`:
`` entries.join(xml` `) ``.

#### toBytes {#Xml.toBytes}

```sk8
constant toBytes = (self: Xml): Result<bytes, InvalidDocument>
```

The document, in UTF-8: `<?xml version="1.0" encoding="UTF-8"?>`, a
line break, and the markup. It fails with an [`InvalidDocument`](#InvalidDocument) if the
markup isn't one valid document:

- It has no root element, or more than one.
- It has text outside its root.
- It uses a namespace prefix that no element around the use declares
  (`xmlns:media="…"`).
- It declares XML's own namespace,
  `http://www.w3.org/XML/1998/namespace`. Only the prefix `xml` can
  name that namespace, and it needs no declaration (`xml:lang="en"`).

## Functions and constants {#functions-and-constants}

### xml {#xml}

```sk8
constant xml
```

The tag of an XML template: `` xml`<loc>{url}</loc>` `` is an [`Xml`](#Xml),
with each interpolation escaped by where it sits.

## Errors {#errors}

### InvalidDocument {#InvalidDocument}

```sk8
type InvalidDocument extends Error = {
    reason: string,
    getter message: string,
}
```

XML that [`Xml.toBytes`](#Xml.toBytes) can't send as a document. `reason` says what to
change and why, and is the message.

Source: `packages/skate/xml.sk8`
