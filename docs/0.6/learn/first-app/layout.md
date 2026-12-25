# A layout and a stylesheet

Each page so far is a bare document. This step gives every page the same **layout**: a header that links home, the page's heading, and a stylesheet. The layout is a function that each page calls. The stylesheet is a file in the project. Skate makes it part of the program, and the program serves it.

## The code {#code}

`skate.toml` is unchanged. The stylesheet is a new file, `assets/site.css`:

<!-- example: examples/first-app/07-layout/assets/site.css -->
```css
/* Every page links this, from the layout in src/index.sk8. */
:root {
  color-scheme: light dark;
  --muted: #5c6670;
  --accent: #2160c4;
}
@media (prefers-color-scheme: dark) {
  :root { --muted: #9aa4ae; --accent: #7aa7ff; }
}
body { margin: 0; font: 1rem/1.6 system-ui, sans-serif; }
header, main { max-width: 40rem; margin: 0 auto; padding: 1rem 1.25rem; }
header { border-bottom: 1px solid var(--muted); }
header a { font-weight: bold; text-decoration: none; }
a { color: var(--accent); }
form { display: flex; gap: 0.5rem; align-items: end; }
```

In `src/index.sk8`, `renderPage` is the layout, and both pages call it. The routes serve the stylesheet at `/site.css`:

<!-- example: examples/first-app/07-layout/src/index.sk8 -->
```sk8
import @skate.embed [embedFile];
import @skate.errors [Validator];
import @skate.html [html, Html, Page];
import @skate.http [Application, Request, Response, Route, Routes];
import @skate.sql [sql, Database];

// The database, in `hello.sqlite` beside `skate.toml`. `configure` only
// checks the URL: each request connects when it first needs to. If
// the URL were wrong, `try` would stop the program loading.
constant db = try Database.configure('sqlite:hello.sqlite');

// What the app gives every function the server calls: here, the
// database. A handler that needs it takes it, last.
export type Context = { db: Database };

// What the form sends: its fields, by name.
type Greeting = { name: string };

// What a greeting must be beyond its type: each rule is a path into
// it, what must hold, and what to tell the visitor when it doesn't.
constant greetingRules = Validator.create(Greeting)
    .require('/name', (greeting) => greeting.name.trim().length > 0, 'can\'t be empty')
    .require('/name', (greeting) => greeting.name.length <= 40, 'can be 40 characters at most');

// The greeting's page, as a route of its own, so a link to it can be
// built: `helloRoute.fill({ name: 'Ada' })` is `'/hello/Ada'`.
constant helloRoute = Route.create('/hello/:name', type { name: string });

// What every page shares: the document around it, linking the
// stylesheet. `page` is built once; each page finishes it with its own
// title and body.
constant page = Page.create().addStylesheet('/site.css');

// The layout: a header linking home, then the page's own content.
constant renderPage = (title: string, content: Html): Html => page.finish({
    title,
    body: html`<header><a href="/">Hello</a></header>
<main>
    <h1>{title}</h1>
    {content}
</main>`,
});

// The home page, with a form that asks for a name, and the names that
// said hello last, newest first.
constant renderHome = (names: string[]): Html =>
    renderPage(
        'Hello, world!',
        html`<form method="post" action="/hello">
        <label>Your name <input name="name" required /></label>
        <button type="submit">Say hello</button>
    </form>
    <h2>Who said hello</h2>
    <ul>{names.map(renderName)}</ul>`,
    );

// One name, as a link to its greeting.
constant renderName = (name: string): Html =>
    html`<li><a href="{helloRoute.fill({ name })}">{name}</a></li>`;

// An interpolation in an `html` template is escaped, so a name in the
// URL is shown as text: it can't add markup to the page.
constant renderHello = (name: string): Html =>
    renderPage(`Hello, {name}!`, html`<p><a href="/">Back</a></p>`);

// `GET /`. An interpolation in an `sql` template is never part of the
// SQL text: it's sent beside it, so a name can't change the query.
constant handleHome = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant names = try context.db.fetchAll(
        string,
        sql`SELECT name FROM greetings ORDER BY id DESC LIMIT 10`,
    );
    return ok(response.setHtml(renderHome(names)));
};

// `GET /hello/Ada`. The route's `:name` is read into the type the
// request states: here a `string`, `request.params.name`. This
// handler doesn't need the database, so it leaves off the context.
constant handleHello = (
    request: Request<{ name: string }>,
    response: Response,
): Result<Response, Error> => ok(response.setHtml(renderHello(request.params.name)));

// `POST /hello`, from the home page's form: the name is kept, and the
// browser is sent to its greeting with a 303, so it follows with a
// `GET`, and reloading that page doesn't send the form again. A form
// that doesn't fit `Greeting`, or breaks a rule, is answered 422.
constant handleGreeting = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant greeting = try request.decodeForm(Greeting, rules = greetingRules);
    constant name = greeting.name.trim();
    try context.db.execute(sql`INSERT INTO greetings (name) VALUES ({name})`);
    return ok(response.redirect(helloRoute.fill({ name })));
};

// Which handler answers which request: a method, a pattern and a
// handler each. Each handler is given a `Context`, if it takes one.
// The stylesheet is embedded: read when the program is compiled, and
// served with a type from its extension.
constant routes = Routes.create(Context)
    .add('GET', '/', handleHome)
    .add('GET', '/hello/:name', handleHello)
    .add('POST', '/hello', handleGreeting)
    .addFile('/site.css', embedFile('assets/site.css'))
    .finish();

// Creates the table, once, before the first request. If it fails, the
// server doesn't start, and says why.
constant prepare = (context: Context): Result<void, Error> => {
    try context.db.execute(
        sql`CREATE TABLE IF NOT EXISTS greetings (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL
        )`,
    );
};

// The response to every request: the route's, or, when no route matches
// it, a 404. A failure is answered here too: a database that can't be
// reached is a 500, and the log says why.
constant respond = (request: Request, response: Response, context: Context): Response =>
    routes.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    onRequest = respond,
    context = Context({ db }),
    onStart = prepare,
);
```

`src/index.test.sk8` has two more tests, for what every page now shares:

<!-- fragment: the tests this step adds to the file -->
```sk8
describe('every page', () => {
    test('links the stylesheet, which is served', () => {
        constant context = createContext();
        constant link = '<link rel="stylesheet" href="/site.css" />';
        assert(readText(get(context, '/')).contains(link));
        assert(readText(get(context, '/hello/Ada')).contains(link));
        constant stylesheet = get(context, '/site.css');
        assertEqual(stylesheet.status, 200);
        assertEqual(stylesheet.headers.get('content-type'), 'text/css; charset=utf-8');
    });
    test('has a header linking home', () => {
        constant page = readText(get(createContext(), '/hello/Ada'));
        assert(page.contains('<header><a href="/">Hello</a></header>'));
    });
});
```

## Run it {#run}

The pages at <http://127.0.0.1:8080/> now share the header and the stylesheet. The stylesheet follows the system's light or dark setting. <http://127.0.0.1:8080/site.css> is the stylesheet itself, sent with the type `text/css`. `skate test` runs seven tests.

Under the `development` profile, the server watches the stylesheet as well as the code. Change a colour in `site.css`, save the file, and reload the page.

## What's new {#names}

- **`page`** is a top-level constant, built once: a document that links the stylesheet, but has no title or body yet. **`renderPage`** finishes it for each page, with that page's title and content ([`Page`](../../std/html.md#Page), [`addStylesheet`](../../std/html.md#Page.addStylesheet)).
- **A layout is a function** that takes the page's parts, `title` and `content`. The content is `Html` from the page's own template. There are no special layout files: a piece of a page is a function that returns `Html`, called in an interpolation ([*Templates*](../../language/templates.md)).
- **`embedFile('assets/site.css')`** makes the file part of the program. Skate reads the file when it compiles the program, so a missing file is an error from `skate check`, not a 404 ([`embedFile`](../../std/embed.md#embedFile)).
- **`.addFile('/site.css', …)`** serves an embedded file at that path, with a type from its extension. It also sends an `ETag`, so a browser that already has the file gets a short `304 Not Modified` instead of the file ([`addFile`](../../std/http.md#Routes.addFile)).
