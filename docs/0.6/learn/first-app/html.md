# An HTML page

So far the app answers with plain text. This step makes both pages HTML, built with `html` templates. A template's interpolations, the values in `{…}`, are **escaped**: a name in the address is shown as text. Whatever the name contains, it can't add markup to the page.

## The code {#code}

`skate.toml` is unchanged. In `src/index.sk8`, two functions build the pages, and the handlers send what they build:

<!-- example: examples/first-app/03-html/src/index.sk8 -->
```sk8
import @skate.html [html, Html, Page];
import @skate.http [Application, Request, Response, Routes];

// The home page: a whole HTML document, its title and its body.
constant renderHome = (): Html => Page.create().finish({
    title: 'Hello',
    body: html`<h1>Hello, world!</h1>
<p>Say hello to <a href="/hello/Ada">Ada</a>.</p>`,
});

// An interpolation in an `html` template is escaped, so a name in the
// URL is shown as text: it can't add markup to the page.
constant renderHello = (name: string): Html => Page.create().finish({
    title: `Hello, {name}`,
    body: html`<h1>Hello, {name}!</h1>
<p><a href="/">Back</a></p>`,
});

// `GET /`.
constant handleHome = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setHtml(renderHome()));

// `GET /hello/Ada`. The route's `:name` is read into the type the
// request states: here a `string`, `request.params.name`.
constant handleHello = (
    request: Request<{ name: string }>,
    response: Response,
): Result<Response, Error> => ok(response.setHtml(renderHello(request.params.name)));

// Which handler answers which request: a method, a pattern and a
// handler each. The handlers are given no context of the app's.
constant routes = Routes.create()
    .add('GET', '/', handleHome)
    .add('GET', '/hello/:name', handleHello)
    .finish();

// The response to every request: the route's, or, when no route matches
// it, a 404.
constant respond = (request: Request, response: Response): Response =>
    routes.dispatch(request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond);
```

## Run it {#run}

<http://127.0.0.1:8080/> is now a page with a heading and a link to Ada's greeting. Try a name with markup in it: <http://127.0.0.1:8080/hello/%3Cb%3EAda> (`%3Cb%3E` is `<b>` in an address). The page shows `Hello, <b>Ada!` as it's written, not in bold. In the browser's "view source", the page's HTML has `<h1>Hello, &lt;b&gt;Ada!</h1>`.

## What's new {#names}

- **`` html`…` ``** is an HTML template. Its value is `Html`, not text. Skate checks the template when it checks the program, so a tag left open is an error from `skate check`, not a broken page. An interpolation that holds text is escaped for the place where it sits. An interpolation that holds `Html` is put in as markup, so you can build pages from smaller templates ([`html`](../../std/html.md#html), [*Templates*](../../language/templates.md)).
- **`Page.create().finish({ title, body })`** builds a whole document around the body: the doctype, the character set, the viewport that phones need, and the title ([`Page`](../../std/html.md#Page), [`finish`](../../std/html.md#Page.finish)).
- **`renderHome` and `renderHello`** are plain functions that return `Html`. The handlers only choose what to send, which keeps them short.
- **`response.setHtml(…)`** sends the page with the type `text/html; charset=utf-8` ([`setHtml`](../../std/http.md#Response.setHtml)).
