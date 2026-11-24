# @skate.html

## A whole page {#Page}

```sk8
import @skate.html [Page];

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

- **`Page`** is `Html<{ title: string, body: Html, head: Html }>`, an `html` template of a whole document waiting for its title, its body and anything more its head needs. **`Page.create(language = 'en', favicon = null)`** makes one: the doctype, `<html lang>`, UTF-8, the viewport phones need, `<title>`, the favicon's `<link rel="icon">` when one is given, and the open `{$head}` and `{$body}`. It adds no heading of its own. It's written in Skate in `@skate.html`, as any function returning `Html` could be.
- **`addStylesheet(url)`, `addScript(url)` (loaded with `defer`), `addMeta(name, content)` (`<meta name="…" content="…">`, where `name` is an `AllowedMetaName`, `'description'`, `'author'` or `'keywords'`, and `content` is escaped) and `addToHead(markup)`** each fill `head` with their tag and a new `{$head}`, and give back a `Page`, so the head stays open and tags come out in the order they were added. The shared part is built once as a top-level constant and each route adds its own. URLs go through the same check as any `href`.
- **`finish({ title, body })`** gives the page its title and body and closes the head, giving back a finished `Html`. Leaving out `title` or `body` is an error at the call that names it (E0305), and a page sent without `finish` is refused where a finished one is needed (E0604), naming what's open, with `.finish({ … })` as the fix.
