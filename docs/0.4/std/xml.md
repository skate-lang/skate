# @skate.xml

```sk8
import @skate.xml [Xml, xml, InvalidDocument];
```

Needs no [grants](../tools/grants.md).

XML templates, `` xml`<loc>{url}</loc>` ``, and the bytes of a whole
document to send: an Atom feed, a sitemap, or an XML API's request
body. An `xml` template is written as an `html` one is, and the rules
for both, where an interpolation sits and how it's escaped, are in
[*Templates*](../language/templates.md#xml).

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants) · [Errors](#errors)

**All names:** [`InvalidDocument`](#InvalidDocument) · [`Xml`](#Xml) · [`toBytes`](#Xml.toBytes) · [`xml`](#xml)

## Recipes {#recipes}

#### A feed {#feed}

Entries are fragments, joined in the feed with an array, and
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

A post's body that is `Html` goes in the same way, shown as its
markup and escaped, which is what Atom's `type="html"` wants.
`setBody` sends any `…+xml` type with `Content-Security-Policy:
sandbox`, which a feed reader ignores.

#### What it guarantees {#guarantees}

**Every `Xml` is well-formed XML 1.0, whatever its interpolations
hold**, and [`Xml.toBytes`](#Xml.toBytes) gives a well-formed document in UTF-8 or says
what to change: no value can add an element, an attribute, a comment,
or an entity. A literal is checked when the program is, and a
document's namespace prefixes when it's made, since an entry may use a
prefix the feed around it declares.

**It doesn't check**:

- **validity for a vocabulary**: nothing checks that an Atom entry
  has an `<id>`, or that `<updated>` holds a date;
- **URLs**: XML has no URL attributes, so `href="{url}"` is escaped
  and its scheme isn't checked; check a URL a visitor gave where it's
  made;
- **what a browser does with it**: the label doesn't know SVG or
  XHTML, so `` xml`<svg><script>{code}</script></svg>` `` is
  well-formed and runs `code` in a browser that shows it. Send XML
  with `setBody`, which sandboxes it, and make a page's markup with
  `html`.

Reading XML is **(later)**, and a reader will never make an `Xml`.

## Types {#types}

### Xml {#Xml}

```sk8
type Xml<$Placeholders> = native
```

XML, built by an `xml` template: one element or several, with text
around them. `$Placeholders` are the placeholders it still has open
(`{$title}`), filled with `fill`; `Xml` alone (`Xml<{}>`) has none.
A text template shows its markup as text, `` `{feed}` ``, unchecked
and without the declaration [`Xml.toBytes`](#Xml.toBytes) writes; a `string` never
becomes `Xml`. Fragments join with `+`, and an array of them with
another between them: `` entries.join(xml` `) ``.

#### toBytes {#Xml.toBytes}

```sk8
constant toBytes = (self: Xml): Result<bytes, InvalidDocument>
```

The document: `<?xml version="1.0" encoding="UTF-8"?>`, a line
break, and the markup, in UTF-8. An [`InvalidDocument`](#InvalidDocument) if it isn't one
document: it has more than one root element, or none, or text outside
its root, or a namespace prefix that no element around its use
declares (`xmlns:media="…"`), or it declares XML's own namespace,
`http://www.w3.org/XML/1998/namespace`, which only the prefix `xml`
can name, and without a declaration (`xml:lang="en"`).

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

XML [`Xml.toBytes`](#Xml.toBytes) can't send as a document: `reason` says what to change
and why, and is the message.

Source: `packages/skate/xml.sk8`
