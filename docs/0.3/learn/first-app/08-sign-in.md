# Signing in

The last step lets a visitor sign in. The app remembers who they are between requests in a **session**: what the app knows about one visitor, kept on the server, while the visitor's browser holds only a random identifier in a cookie. Saying hello now needs a signed-in visitor, and uses their name, so the home page's form becomes a button, and the name is asked for on a sign-in page instead.

A **step** checks that the visitor is signed in. It's a function that runs before the handlers of the routes added after it, and either answers itself (here, by sending the browser to sign in) or calls `next` to go on to the handler.

Signing in here asks only for a name, so anyone can sign in as anyone. A real app checks a password too, with [`hashPassword`](../../std/crypto.md#hashPassword) and [`verifyPassword`](../../std/crypto.md#verifyPassword); the rest of what follows stays the same.

## The code {#code}

`skate.toml` and `assets/site.css` are unchanged: the sessions are kept in the same database file as the names. `src/index.sk8` adds the sessions, the sign-in page, signing in and out, and the step:

<!-- example: examples/first-app/08-sign-in/src/index.sk8 -->
```sk8
import @skate.embed [embedFile];
import @skate.errors [Validator];
import @skate.html [html, Html, Page];
import @skate.http [Application, Handler, Request, Response, Route, Routes];
import @skate.session [SessionStore];
import @skate.sql [sql, Database];

// The database, in `hello.sqlite` beside `skate.toml`. `configure` only
// checks the URL: each request connects when it first needs to. If
// the URL were wrong, `try` would stop the program loading.
constant db = try Database.configure('sqlite:hello.sqlite');

// What the app remembers about a visitor between requests: who they
// signed in as.
export type Visitor = { name: string };

// The visitors' sessions, kept in the same database. The browser holds
// only a random identifier, in a cookie.
constant sessions = try SessionStore.create(Visitor, db);

// What the app gives every function the server calls: the database and
// the sessions. A handler that needs it takes it, last.
export type Context = { db: Database, sessions: SessionStore<Visitor> };

// What the routes after `requireVisitor` are given: the context, and
// who is signed in.
type SignedIn extends Context = { visitor: Visitor };

// What the sign-in form sends: its fields, by name.
type SignInForm = { name: string };

// What a name must be beyond its type: each rule is a path into the
// form, what must hold, and what to tell the visitor when it doesn't.
constant signInRules = Validator.create(SignInForm)
    .require('/name', (form) => form.name.trim().length > 0, 'can\'t be empty')
    .require('/name', (form) => form.name.length <= 40, 'can be 40 characters at most');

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

// The home page: a button to say hello for a visitor who is signed in,
// a link to sign in for one who isn't, and the names that said hello
// last, newest first.
constant renderHome = (visitor: Visitor | null, names: string[]): Html =>
    renderPage(
        'Hello, world!',
        html`{(visitor == null) ? renderSignInLink() : renderSignedIn(visitor)}
    <h2>Who said hello</h2>
    <ul>{names.map(renderName)}</ul>`,
    );

constant renderSignInLink = (): Html => html`<p><a href="/sign-in">Sign in</a> to say hello.</p>`;

constant renderSignedIn = (visitor: Visitor): Html => html`<p>Signed in as {visitor.name}.</p>
<form method="post" action="/hello"><button type="submit">Say hello</button></form>
<form method="post" action="/sign-out"><button type="submit">Sign out</button></form>`;

// One name, as a link to its greeting.
constant renderName = (name: string): Html =>
    html`<li><a href="{helloRoute.fill({ name })}">{name}</a></li>`;

// A hole in an `html` template is escaped, so a name in the URL is
// shown as text: it can't add markup to the page.
constant renderHello = (name: string): Html =>
    renderPage(`Hello, {name}!`, html`<p><a href="/">Back</a></p>`);

constant renderSignIn = (): Html =>
    renderPage(
        'Sign in',
        html`<form method="post" action="/sign-in">
        <label>Your name <input name="name" required></label>
        <button type="submit">Sign in</button>
    </form>`,
    );

// `GET /`. `read` gives the visitor's session, or `null` when they
// have none. A hole in an `sql` template is never part of the SQL text:
// it's sent beside it, so a name can't change the query.
constant handleHome = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant visitor = try context.sessions.read(request);
    constant names = try context.db.fetchAll(
        string,
        sql`SELECT name FROM greetings ORDER BY id DESC LIMIT 10`,
    );
    return ok(response.setHtml(renderHome(visitor, names)));
};

// `GET /hello/Ada`. The route's `:name` is read into the type the
// request states: here a `string`, `request.params.name`. This
// handler doesn't need the context, so it leaves it off.
constant handleHello = (
    request: Request<{ name: string }>,
    response: Response,
): Result<Response, Error> => ok(response.setHtml(renderHello(request.params.name)));

// `GET /sign-in`.
constant handleSignInPage = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setHtml(renderSignIn()));

// `POST /sign-in`, from the sign-in form. A form that doesn't fit
// `SignInForm`, or breaks a rule, is answered 422. `lock` waits until
// no other request is changing the session; `save` keeps the visitor
// and sets the cookie, and `renew = true` gives the session a new
// identifier, so one planted in the browser before signing in is
// worthless.
constant handleSignIn = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant form = try request.decodeForm(SignInForm, rules = signInRules);
    constant session = try context.sessions.lock(request);
    constant saved = try session.save(response, Visitor({ name: form.name.trim() }), renew = true);
    return ok(saved.redirect('/'));
};

// `POST /sign-out`: the session is removed, and the browser told to
// forget its cookie.
constant handleSignOut = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant session = try context.sessions.lock(request);
    constant removed = try session.remove(response);
    return ok(removed.redirect('/'));
};

// A step: it runs before every route added after it, and calls `next`
// to go on to the route's handler. A visitor who isn't signed in is
// sent to sign in instead; one who is goes on, with who they are in the
// context.
constant requireVisitor = (
    request: Request,
    response: Response,
    next: Handler<SignedIn>,
    context: Context,
): Result<Response, Error> => {
    constant visitor = try context.sessions.read(request);
    return ok(response.redirect('/sign-in')) if (visitor == null);
    return next(request, response, SignedIn({ ...context, visitor }));
};

// `POST /hello`, from the home page's button, for a visitor who is
// signed in: their name is kept, and the browser is sent to its
// greeting with a 303, so it follows with a `GET`, and reloading that
// page doesn't send the form again.
constant handleGreeting = (
    request: Request,
    response: Response,
    context: SignedIn,
): Result<Response, Error> => {
    constant name = context.visitor.name;
    try context.db.execute(sql`INSERT INTO greetings (name) VALUES ({name})`);
    return ok(response.redirect(helloRoute.fill({ name })));
};

// Which handler answers which request: a method, a pattern and a
// handler each. Each handler is given a `Context`, if it takes one,
// and the routes after `requireVisitor` a `SignedIn`. The stylesheet is
// embedded: read when the program is compiled, and served with a type
// from its extension.
constant routes = Routes.create(Context)
    .add('GET', '/', handleHome)
    .add('GET', '/hello/:name', handleHello)
    .add('GET', '/sign-in', handleSignInPage)
    .add('POST', '/sign-in', handleSignIn)
    .add('POST', '/sign-out', handleSignOut)
    .addFile('/site.css', embedFile('assets/site.css'))
    .addStep(requireVisitor)
    .add('POST', '/hello', handleGreeting);

// Creates the table, once, before the first request. If it fails, the
// server doesn't start, and says why. The sessions make their own.
constant prepare = (context: Context): Result<void, Error> => {
    try context.db.execute(
        sql`CREATE TABLE IF NOT EXISTS greetings (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL
        )`,
    );
};

// The response to every request: the route's, or, when no route takes
// it, a 404. A failure is answered here too: a database that can't be
// reached is a 500, and the log says why.
constant respond = (request: Request, response: Response, context: Context): Response =>
    routes.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    onRequest = respond,
    context = Context({ db, sessions }),
    onStart = prepare,
);
```

The tests sign in as a browser does: they keep the cookie a response sets, and send it back with the next request. `src/index.test.sk8`:

<!-- example: examples/first-app/08-sign-in/src/index.test.sk8 -->
```sk8
// Tests call the app's functions as the server does, with requests they
// build and a context of their own, so no server or network is
// involved.

import @skate.http [Headers, Request, Response];
import @skate.session [SessionStore];
import @skate.sql [Database];
import @skate.test [assert, assertEqual, createResponse, describe, test];
import index [app, Context, Visitor];

// A context with a private, empty database, which holds the sessions
// too, and which `onStart` has given its table, as the server does
// before the first request. Each test starts with an empty one.
constant createContext = (): Context => {
    constant db = Database.configure('sqlite::memory:') ?? panic('the URL is right');
    constant context = Context({
        db,
        sessions: SessionStore.create(Visitor, db) ?? panic('the settings are right'),
    });
    app.onStart(context) ?? panic('the table is made');
    return context;
};

// `createResponse()` is the response the server starts each request
// with. `cookie` is what a browser sends back: see `readCookie`.
constant send = (context: Context, request: Request): Response =>
    app.onRequest(request, createResponse(), context);

constant get = (context: Context, path: string, cookie: string = ''): Response =>
    send(context, Request.create('GET', path, headers = Headers({ cookie })));

constant post = (context: Context, path: string, cookie: string = ''): Response =>
    send(context, Request.create('POST', path, headers = Headers({ cookie })));

// What a browser sends when the sign-in form is filled in.
constant signIn = (context: Context, name: string): Response =>
    send(context, Request.create('POST', '/sign-in').setForm(type { name: string }, { name }));

// The cookie a browser keeps from a response, as it sends it back:
// `name=value`, without the attributes after the first `;`.
constant readCookie = (sent: Response): string =>
    (sent.headers.get('set-cookie') ?? '').split(';')[0] ?? '';

// A body is `bytes`; these are text the app wrote.
constant readText = (sent: Response): string => string(sent.body) ?? panic('the body is text');

describe('signing in', () => {
    test('keeps the visitor in a session', () => {
        constant context = createContext();
        constant sent = signIn(context, ' Ada ');
        assertEqual(sent.status, 303);
        assertEqual(sent.headers.get('location'), '/');
        assert(readText(get(context, '/', readCookie(sent))).contains('<p>Signed in as Ada.</p>'));
    });
    test('refuses an empty name', () => {
        constant sent = signIn(createContext(), '   ');
        assertEqual(sent.status, 422);
        assertEqual(readText(sent), '`/name` can\'t be empty');
    });
    test('is offered to a visitor who isn\'t signed in', () => {
        assert(readText(get(createContext(), '/')).contains('<a href="/sign-in">Sign in</a>'));
    });
    test('ends at signing out', () => {
        constant context = createContext();
        constant cookie = readCookie(signIn(context, 'Ada'));
        assertEqual(post(context, '/sign-out', cookie).status, 303);
        assert(readText(get(context, '/', cookie)).contains('Signed in') == false);
    });
});

describe('saying hello', () => {
    test('sends a visitor who isn\'t signed in to sign in, and keeps nothing', () => {
        constant context = createContext();
        constant sent = post(context, '/hello');
        assertEqual(sent.status, 303);
        assertEqual(sent.headers.get('location'), '/sign-in');
        assert(readText(get(context, '/')).contains('<li>') == false);
    });
    test('keeps the visitor\'s name, newest first, and sends them to the greeting', () => {
        constant context = createContext();
        post(context, '/hello', readCookie(signIn(context, 'Ada')));
        constant sent = post(context, '/hello', readCookie(signIn(context, 'Grace')));
        assertEqual(sent.headers.get('location'), '/hello/Grace');
        constant home = readText(get(context, '/'));
        assert(
            home.contains(
                '<li><a href="/hello/Grace">Grace</a></li><li><a href="/hello/Ada">Ada</a></li>',
            ),
        );
    });
});

describe('the greeting', () => {
    test('escapes the name in the URL', () => {
        constant page = readText(get(createContext(), '/hello/%3Cb%3EAda'));
        assert(page.contains('<h1>Hello, &lt;b&gt;Ada!</h1>'));
    });
});

describe('every page', () => {
    test('links the stylesheet, which is served', () => {
        constant context = createContext();
        constant link = '<link rel="stylesheet" href="/site.css">';
        assert(readText(get(context, '/')).contains(link));
        assert(readText(get(context, '/sign-in')).contains(link));
        constant stylesheet = get(context, '/site.css');
        assertEqual(stylesheet.status, 200);
        assertEqual(stylesheet.headers.get('content-type'), 'text/css; charset=utf-8');
    });
});

test('answers 404 where there is no page', () => {
    assertEqual(get(createContext(), '/nothing').status, 404);
});
```

## Run it {#run}

At <http://127.0.0.1:8080/>, the page offers to sign in. Sign in with a name, and the home page says who you are, with a button to say hello and one to sign out. Signing out forgets the session, and the browser its cookie. Asked without signing in, `curl -i -X POST http://127.0.0.1:8080/hello` is sent to `/sign-in`. `skate test` runs nine tests.

## What's new {#names}

- **`SessionStore.create(Visitor, db)`** keeps sessions holding a `Visitor` each, in the database given. Making it does no I/O: the table is made by the first request that uses a session ([`SessionStore.create`](../../std/session.md#SessionStore.create), [*How a session is kept*](../../std/session.md#keeping)).
- **`context.sessions.read(request)`** gives the visitor's data, or `null` when they aren't signed in. **`lock`** waits until no other request is changing the session, and **`save`** stores the data and sets the cookie on the response. `renew = true` gives the session a new identifier at sign-in, so one planted in a browser beforehand is worthless. **`remove`** ends it ([`read`](../../std/session.md#SessionStore.read), [`lock`](../../std/session.md#SessionStore.lock), [`save`](../../std/session.md#Session.save), [`remove`](../../std/session.md#Session.remove)).
- **`Visitor | null`** is a value that's a `Visitor` or nothing, and `(visitor == null) ? … : …` chooses between two values. After `visitor == null` is ruled out, `visitor` is a `Visitor` ([*Unions, absence and type tests*](../../language/unions.md)).
- **`requireVisitor`** is a step: a handler with a `next` before its context. **`.addStep(requireVisitor)`** runs it before every route added after it, so `POST /hello` is the only route it guards ([`addStep`](../../std/http.md#Routes.addStep), [*Steps*](../../std/http.md#steps)).
- **`type SignedIn extends Context = { visitor: Visitor }`** is a context with one more field. The step builds one, `SignedIn({ ...context, visitor })`, and hands it to `next`, so a handler added after the step can take a `SignedIn` and read `context.visitor`. A handler that takes a `SignedIn` anywhere else is an error from `skate check`, which names the step to add before it ([*Records*](../../language/records.md)).
- **`return … if (…)`** returns only when the condition holds ([*Control flow*](../../language/control-flow.md)).
- **The forms post with no token**, and that's safe: the routes refuse a form another site's page sends, and the session's cookie isn't sent with one ([*Cross-origin requests*](../../std/http.md#cross-origin)).

## Where to go next {#next}

This app is the starting point later tutorials build on. To start an app of your own, **`skate init`** writes one much like step 7 without its database: a project with a `Context`, routes, a page that links a stylesheet, a JSON endpoint and tests, which checks, passes its tests and serves as it is ([`skate init`](../../tools/init.md)).

- [*How Skate code runs*](../how-skate-code-runs.md) says what happens to a request, and what's shared between requests.
- [*The standard library*](../../std/http.md) has a page for each file, starting with `@skate.http`.
- [*The language*](../../language/syntax.md) describes every rule, starting with its syntax.
- [*Tools and the server*](../../tools/skate.md) covers each command, `skate.toml`, and the server.
- The guides do jobs that span several of these, such as [translating a page](../../guides/translate-a-page.md), and `examples/guestbook` is a larger app of the same kind, with JSON and translations.
