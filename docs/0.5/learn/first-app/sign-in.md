# Accounts and signing in

The last step gives visitors accounts. A visitor signs up with a name and a password. The app keeps the name and a **hash** of the password: a value made from the password that can check a password later, but can't be turned back into it. So the database never holds the password itself. To sign a visitor in, the app looks up the account by name and checks the password against the hash.

To remember who signed in between requests, the app uses a **session**: what the app knows about one visitor. The session is kept on the server, and the visitor's browser holds only a random identifier, in a cookie. Saying hello now needs a signed-in visitor, and uses the name from their account. So the home page's form becomes a button.

A **middleware** checks that the visitor is signed in. It's a function that runs before the handlers of the routes added after it. It either answers the request itself (here, by sending the browser to sign in) or calls `next` to go on to the handler.

## The code {#code}

`skate.toml` and `assets/site.css` are unchanged. The accounts and the sessions are kept in the same database file as the names. `src/index.sk8` adds the accounts table, the sign-up and sign-in pages, the handlers for signing up, in, and out, the sessions, and the middleware:

<!-- example: examples/first-app/08-sign-in/src/index.sk8 -->
```sk8
import @skate.crypto [hashPassword, verifyPassword];
import @skate.embed [embedFile];
import @skate.errors [Validator];
import @skate.html [html, Html, Page];
import @skate.http [Application, Conflict, Forbidden, Handler, Request, Response, Route, Routes];
import @skate.session [SessionBackend, SessionStore];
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
constant sessions = try SessionStore.create(Visitor, SessionBackend.fromDatabase(db));

// What the app gives every function the server calls: the database and
// the sessions. A handler that needs it takes it, last.
export type Context = { db: Database, sessions: SessionStore<Visitor> };

// What the routes after `requireVisitor` are given: the context, and
// who is signed in.
type SignedIn extends Context = { visitor: Visitor };

// What the sign-up and sign-in forms send: their fields, by name. A
// `Secret` can't be shown, logged or compared by accident.
type AccountForm = { name: string, password: Secret<string> };

// What a new account must be beyond its type: each rule is a path into
// the form, what must hold, and what to tell the visitor when it
// doesn't. `reveal` is the one way to what a `Secret` holds.
constant signUpRules = Validator.create(AccountForm)
    .require('/name', (form) => form.name.trim().length > 0, 'can\'t be empty')
    .require('/name', (form) => form.name.length <= 40, 'can be 40 characters at most')
    .require(
        '/password',
        (form) => form.password.reveal().length >= 8,
        'needs 8 characters or more',
    );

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

constant renderSignInLink = (): Html =>
    html`<p><a href="/sign-in">Sign in</a> or <a href="/sign-up">sign up</a> to say hello.</p>`;

constant renderSignedIn = (visitor: Visitor): Html => html`<p>Signed in as {visitor.name}.</p>
<form method="post" action="/hello"><button type="submit">Say hello</button></form>
<form method="post" action="/sign-out"><button type="submit">Sign out</button></form>`;

// One name, as a link to its greeting.
constant renderName = (name: string): Html =>
    html`<li><a href="{helloRoute.fill({ name })}">{name}</a></li>`;

// An interpolation in an `html` template is escaped, so a name in the
// URL is shown as text: it can't add markup to the page.
constant renderHello = (name: string): Html =>
    renderPage(`Hello, {name}!`, html`<p><a href="/">Back</a></p>`);

// The sign-up and sign-in pages: the same form, posted to `action`.
constant renderAccountForm = (title: string, action: string): Html =>
    renderPage(
        title,
        html`<form method="post" action="{action}">
        <label>Your name <input name="name" required /></label>
        <label>Password <input name="password" type="password" required /></label>
        <button type="submit">{title}</button>
    </form>`,
    );

// `GET /`. `read` gives the visitor's session, or `null` when they
// have none. An interpolation in an `sql` template is never part of the
// SQL text: it's sent beside it, so a name can't change the query.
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

// `GET /sign-up`.
constant handleSignUpPage = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setHtml(renderAccountForm('Sign up', '/sign-up')));

// `POST /sign-up`, from the sign-up form. A form that doesn't fit
// `AccountForm`, or breaks a rule, is answered 422. Only the password's
// hash is kept, never the password. The table allows each name once:
// a name already taken adds no row, and is answered 409 with the
// reason.
constant handleSignUp = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant form = try request.decodeForm(AccountForm, rules = signUpRules);
    constant name = form.name.trim();
    constant passwordHash = hashPassword(form.password);
    constant added = try context.db.execute(
        sql`INSERT INTO accounts (name, password_hash) VALUES ({name}, {passwordHash})
            ON CONFLICT (name) DO NOTHING`,
    );
    fail Conflict({ reason: `the name {name} is taken` }) if (added.affectedRows == 0);
    return ok(response.redirect('/sign-in'));
};

// `GET /sign-in`.
constant handleSignInPage = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setHtml(renderAccountForm('Sign in', '/sign-in')));

// `POST /sign-in`, from the sign-in form. `verifyPassword` is given the
// stored hash, or `null` for a name with no account, and takes as long
// either way; a wrong password and an unknown name get the same
// answer, so the form doesn't say which names have an account. A hash
// made with older settings is replaced while the password is at hand.
// `lock` waits until no other request is changing the session; `save`
// keeps the visitor and sets the cookie, and `renew = true` gives the
// session a new identifier, so one planted in the browser before
// signing in is worthless.
constant handleSignIn = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant form = try request.decodeForm(AccountForm);
    constant name = form.name.trim();
    constant stored = try context.db.fetchOneOrNull(
        string,
        sql`SELECT password_hash FROM accounts WHERE name = {name}`,
    );
    constant checked = try verifyPassword(form.password, stored);
    fail Forbidden({ reason: 'wrong name or password' }) if (checked == 'incorrect');
    if (checked == 'outdated') {
        constant passwordHash = hashPassword(form.password);
        try context.db.execute(
            sql`UPDATE accounts SET password_hash = {passwordHash} WHERE name = {name}`,
        );
    }
    constant session = try context.sessions.lock(request);
    constant saved = try session.save(response, Visitor({ name }), renew = true);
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

// A middleware: it runs before every route added after it, and calls `next`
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
    .add('GET', '/sign-up', handleSignUpPage)
    .add('POST', '/sign-up', handleSignUp)
    .add('GET', '/sign-in', handleSignInPage)
    .add('POST', '/sign-in', handleSignIn)
    .add('POST', '/sign-out', handleSignOut)
    .addFile('/site.css', embedFile('assets/site.css'))
    .addMiddleware(requireVisitor)
    .add('POST', '/hello', handleGreeting)
    .finish();

// Creates the tables, once, before the first request. If it fails,
// the server doesn't start, and says why. `UNIQUE` has the database
// refuse a second account with the same name. The sessions make their
// own table.
constant prepare = (context: Context): Result<void, Error> => {
    try context.db.execute(
        sql`CREATE TABLE IF NOT EXISTS greetings (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL
        )`,
    );
    try context.db.execute(
        sql`CREATE TABLE IF NOT EXISTS accounts (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL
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
    context = Context({ db, sessions }),
    onStart = prepare,
);
```

The tests sign up and sign in as a browser does. They send the forms, keep the cookie that a response sets, and send it back with the next request. This is `src/index.test.sk8`:

<!-- example: examples/first-app/08-sign-in/src/index.test.sk8 -->
```sk8
// Tests call the app's functions as the server does, with requests they
// build and a context of their own, so no server or network is
// involved.

import @skate.http [Headers, Request, Response];
import @skate.session [SessionBackend, SessionStore];
import @skate.sql [sql, Database];
import @skate.test [assert, assertEqual, createResponse, describe, test];
import index [app, Context, Visitor];

// A context with a private, empty database, which holds the sessions
// too, and which `onStart` has given its table, as the server does
// before the first request. Each test starts with an empty one.
constant createContext = (): Context => {
    constant db = Database.configure('sqlite::memory:') ?? panic('the URL is right');
    constant context = Context({
        db,
        sessions: SessionStore.create(Visitor, SessionBackend.fromDatabase(db)) ??
            panic('the settings are right'),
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

// What a browser sends when the sign-up or sign-in form is filled in.
// A form's fields are text: the password is a plain `string` here.
type Filled = { name: string, password: string };

constant signUp = (context: Context, name: string, password: string): Response =>
    send(context, Request.create('POST', '/sign-up').setForm(Filled, { name, password }));

constant signIn = (context: Context, name: string, password: string): Response =>
    send(context, Request.create('POST', '/sign-in').setForm(Filled, { name, password }));

// A visitor with an account, signed in: the cookie their browser keeps.
constant signInAs = (context: Context, name: string): string => {
    signUp(context, name, 'correct horse');
    return readCookie(signIn(context, name, 'correct horse'));
};

// The cookie a browser keeps from a response, as it sends it back:
// `name=value`, without the attributes after the first `;`.
constant readCookie = (sent: Response): string =>
    (sent.headers.get('set-cookie') ?? '').split(';')[0] ?? '';

// A body is `bytes`; these are text the app wrote.
constant readText = (sent: Response): string => string(sent.body) ?? panic('the body is text');

describe('signing up', () => {
    test('keeps the account, and sends the visitor to sign in', () => {
        constant context = createContext();
        constant sent = signUp(context, ' Ada ', 'correct horse');
        assertEqual(sent.status, 303);
        assertEqual(sent.headers.get('location'), '/sign-in');
        // Only the hash is kept, made with this release's settings.
        constant stored = context.db.fetchOne(
            string,
            sql`SELECT password_hash FROM accounts WHERE name = 'Ada'`,
        ) ?? panic('the account is kept');
        assert(stored.startsWith('$pbkdf2-sha512$i=220000,'));
        assert(stored.contains('correct horse') == false);
    });
    test('refuses a name that\'s taken, and keeps the first account', () => {
        constant context = createContext();
        signUp(context, 'Ada', 'correct horse');
        constant sent = signUp(context, 'Ada', 'battery staple');
        assertEqual(sent.status, 409);
        assertEqual(readText(sent), 'the name Ada is taken');
        assertEqual(signIn(context, 'Ada', 'correct horse').status, 303);
        assertEqual(signIn(context, 'Ada', 'battery staple').status, 403);
    });
    test('refuses an empty name and a short password', () => {
        constant sent = signUp(createContext(), '   ', 'horse');
        assertEqual(sent.status, 422);
        assertEqual(
            readText(sent),
            '`/name` can\'t be empty; `/password` needs 8 characters or more',
        );
    });
});

describe('signing in', () => {
    test('keeps the visitor in a session', () => {
        constant context = createContext();
        signUp(context, 'Ada', 'correct horse');
        constant sent = signIn(context, ' Ada ', 'correct horse');
        assertEqual(sent.status, 303);
        assertEqual(sent.headers.get('location'), '/');
        assert(readText(get(context, '/', readCookie(sent))).contains('<p>Signed in as Ada.</p>'));
    });
    test('refuses a wrong password and an unknown name alike', () => {
        constant context = createContext();
        signUp(context, 'Ada', 'correct horse');
        constant wrong = signIn(context, 'Ada', 'Correct horse');
        constant unknown = signIn(context, 'Grace', 'correct horse');
        assertEqual(wrong.status, 403);
        assertEqual(readText(wrong), 'wrong name or password');
        assertEqual(unknown.status, 403);
        assertEqual(readText(unknown), 'wrong name or password');
        assertEqual(wrong.headers.get('set-cookie'), null);
        assertEqual(unknown.headers.get('set-cookie'), null);
    });
    test('replaces a hash made with older settings', () => {
        constant context = createContext();
        // 'Correct Horse', hashed with 1,000 iterations, not 220,000.
        constant older = '$pbkdf2-sha512$i=1000,l=32$AAECAwQFBgcICQoLDA0ODw$mOhMEwdJcyu7ncDalB8xm+BmHGx/V8ugy/XBu5I+cJ8';
        context.db.execute(
            sql`INSERT INTO accounts (name, password_hash) VALUES ('Ada', {older})`,
        ) ?? panic('the account is kept');
        assertEqual(signIn(context, 'Ada', 'Correct Horse').status, 303);
        constant stored = context.db.fetchOne(
            string,
            sql`SELECT password_hash FROM accounts WHERE name = 'Ada'`,
        ) ?? panic('the account is kept');
        assert(stored.startsWith('$pbkdf2-sha512$i=220000,'));
        assertEqual(signIn(context, 'Ada', 'Correct Horse').status, 303);
    });
    test('is offered to a visitor who isn\'t signed in', () => {
        constant home = readText(get(createContext(), '/'));
        assert(home.contains('<a href="/sign-in">Sign in</a> or <a href="/sign-up">sign up</a>'));
    });
    test('ends at signing out', () => {
        constant context = createContext();
        constant cookie = signInAs(context, 'Ada');
        assert(readText(get(context, '/', cookie)).contains('Signed in as Ada.'));
        assertEqual(post(context, '/sign-out', cookie).status, 303);
        assert(readText(get(context, '/', cookie)).contains('Signed in') == false);
        assertEqual(post(context, '/hello', cookie).headers.get('location'), '/sign-in');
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
        post(context, '/hello', signInAs(context, 'Ada'));
        constant sent = post(context, '/hello', signInAs(context, 'Grace'));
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
        constant link = '<link rel="stylesheet" href="/site.css" />';
        assert(readText(get(context, '/')).contains(link));
        assert(readText(get(context, '/sign-in')).contains(link));
        assert(readText(get(context, '/sign-up')).contains(link));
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

At <http://127.0.0.1:8080/>, the page offers to sign in or sign up. Sign up with a name and a password of 8 characters or more, and the app sends you to sign in. Sign in, and the home page says who you are, with a button to say hello and one to sign out. Then try the other cases:

- A wrong password and a name with no account both get the answer `wrong name or password`.
- Signing up with a name that's taken gets an answer such as `the name Ada is taken`.
- When you sign out, the app removes the session, and the browser removes its cookie.
- Without signing in, `curl -i -X POST http://127.0.0.1:8080/hello` is sent to `/sign-in`.

`skate test` runs thirteen tests.

## What's new {#names}

- **`name TEXT NOT NULL UNIQUE`** has the database refuse a second account with the same name. **`ON CONFLICT (name) DO NOTHING`** makes that refusal add no row instead of failing, so **`added.affectedRows == 0`** says the name is taken. Two visitors who sign up with one name at the same time can't both get it. They could if the app looked first and inserted after ([`execute`](../../std/sql.md#Database.execute), [`Executed`](../../std/sql.md#Executed)).
- **`Secret<string>`** holds the password from the form. It can't reach a page, the log, or `==` by accident. **`reveal()`** is the one way to get the text, here to count its characters ([`Secret`](../../std/secret.md#Secret), [*Secrets*](../../std/secret.md#secrets)).
- **`hashPassword(form.password)`** gives the text to store: the hash, together with the settings it was made with ([`hashPassword`](../../std/crypto.md#hashPassword)).
- **`verifyPassword(form.password, stored)`** checks a password against a stored hash, and answers `'correct'`, `'incorrect'`, or `'outdated'`. `'outdated'` means that the password is right, but the hash was made with other settings than this release's. The app then stores a new hash while it has the password. For a name with no account, `stored` is `null`, and the check takes just as long. So neither the answer nor its time says which names have an account ([`verifyPassword`](../../std/crypto.md#verifyPassword), [`PasswordCheck`](../../std/crypto.md#PasswordCheck)).
- **`fetchOneOrNull`** reads the one row a query finds, or gives `null` when it finds none ([`fetchOneOrNull`](../../std/sql.md#Database.fetchOneOrNull)).
- **`fail Conflict({ reason: … })`** and **`fail Forbidden({ reason: … })`** refuse a request with a status, 409 and 403, and a message for the visitor. `answer` sends both ([*Client errors and other errors*](../../std/http.md#client-errors)).
- **`SessionStore.create(Visitor, SessionBackend.fromDatabase(db))`** keeps sessions in the database it's given, and each session holds a `Visitor`. Making the store does no I/O: the first request that uses a session makes the table ([`SessionStore.create`](../../std/session.md#SessionStore.create), [*How a session is kept*](../../std/session.md#keeping)).
- **`context.sessions.read(request)`** gives the visitor's data, or `null` when they aren't signed in. **`lock`** waits until no other request is changing the session, and **`save`** stores the data and sets the cookie on the response. `renew = true` gives the session a new identifier at sign-in, so an identifier that someone put in the browser beforehand is useless. **`remove`** ends the session ([`read`](../../std/session.md#SessionStore.read), [`lock`](../../std/session.md#SessionStore.lock), [`save`](../../std/session.md#Session.save), [`remove`](../../std/session.md#Session.remove)).
- **`Visitor | null`** is the type of a value that's a `Visitor` or nothing, and `(visitor == null) ? … : …` chooses between two values. After `visitor == null` is ruled out, `visitor` is a `Visitor` ([*Unions, absence and type tests*](../../language/unions.md)).
- **`requireVisitor`** is a middleware: a handler with a `next` before its context. **`.addMiddleware(requireVisitor)`** runs it before every route added after it. Only `POST /hello` is added after it, so that's the only route it guards ([`addMiddleware`](../../std/http.md#Routes.addMiddleware), [*Middleware*](../../std/http.md#middleware)).
- **`type SignedIn extends Context = { visitor: Visitor }`** is a context with one more field. The middleware builds one, `SignedIn({ ...context, visitor })`, and passes it to `next`. A handler added after the middleware can then take a `SignedIn` and read `context.visitor`. If a handler takes a `SignedIn` anywhere else, `skate check` reports an error that names the middleware to add before it ([*Records*](../../language/records.md)).
- **`return … if (…)`** and **`fail … if (…)`** leave the function only when the condition holds ([*Control flow*](../../language/control-flow.md)).
- **The forms post with no token**, and that's safe. Without protection, a page on another site could send a form as the visitor. This is cross-site request forgery (CSRF). The routes refuse a form that another site's page sends, and the browser doesn't send the session's cookie with one ([*Cross-origin requests*](../../std/http.md#cross-origin)).

## Where to go next {#next}

To start an app of your own, use **`skate init`**. It writes a project much like step 7 without its database: a `Context`, routes, a page that links a stylesheet, a JSON endpoint, and tests. The project passes `skate check` and its own tests, and you can serve it without changes ([`skate init`](../../tools/init.md)).

- [*How Skate code runs*](../how-skate-code-runs.md) says what happens to a request, and what's shared between requests.
- [*The standard library*](../../std/http.md) has a page for each file, starting with `@skate.http`.
- [*The language*](../../language/syntax.md) describes every rule, starting with its syntax.
- [*Tools and the server*](../../tools/skate.md) covers each command, `skate.toml`, and the server.
- The guides show how to do jobs that span several of these, such as [translating a page](../../guides/translate-a-page.md). `examples/guestbook` is a larger app of the same kind, with JSON and translations.
