# A database

The app forgets each name as soon as it has answered. This step keeps the names in a SQLite database, which is a single file beside `skate.toml`. The home page lists the latest names.

The handlers that read and write the database need access to it, and the app's **context** gives it to them. The context is a value that the app builds once, as the program loads. The server passes it, as the last argument, to every function it calls. Here the context holds the database. A handler that needs the database takes the context as its last parameter. A handler that doesn't, such as the greeting's, leaves it off.

## The code {#code}

A program may open no file until `skate.toml` says so, so `skate.toml` now lists the database under `[files]`:

<!-- example: examples/first-app/05-database/skate.toml -->
```toml
[project]
skate = '0.6'

# The program may open no file until this says so: the database it
# keeps, beside this file.
[files]
write = ['hello.sqlite']
```

`src/index.sk8` declares the context, creates the table when the app starts, and reads and writes the names:

<!-- example: examples/first-app/05-database/src/index.sk8 -->
```sk8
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

// The home page, with a form that asks for a name, and the names that
// said hello last, newest first.
constant renderHome = (names: string[]): Html => Page.create().finish({
    title: 'Hello',
    body: html`<h1>Hello, world!</h1>
<form method="post" action="/hello">
    <label>Your name <input name="name" required /></label>
    <button type="submit">Say hello</button>
</form>
<h2>Who said hello</h2>
<ul>{names.map(renderName)}</ul>`,
});

// One name, as a link to its greeting.
constant renderName = (name: string): Html =>
    html`<li><a href="{helloRoute.fill({ name })}">{name}</a></li>`;

// An interpolation in an `html` template is escaped, so a name in the
// URL is shown as text: it can't add markup to the page.
constant renderHello = (name: string): Html => Page.create().finish({
    title: `Hello, {name}`,
    body: html`<h1>Hello, {name}!</h1>
<p><a href="/">Back</a></p>`,
});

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
constant routes = Routes.create(Context)
    .add('GET', '/', handleHome)
    .add('GET', '/hello/:name', handleHello)
    .add('POST', '/hello', handleGreeting)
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

## Run it {#run}

The running server picks up the change to `skate.toml` too. Say hello as two people, through the form or with `curl -d name=Ada http://127.0.0.1:8080/hello`. The home page lists the names, newest first, and each is a link to its greeting. The file `hello.sqlite` is now beside `skate.toml`. If you stop the server and start it again, the names are still there.

Without the `[files]` lines, the program wouldn't start. `skate serve` would say that `hello.sqlite` isn't in `skate.toml`'s `[files] write`, and give the lines to add.

## What's new {#names}

- **`[files] write`** lists the files the program may open and change. The program can't open any other file, whatever the code says ([*What a program may reach*](../../tools/permissions.md#files)).
- **`Database.configure('sqlite:hello.sqlite')`** describes the database. It opens nothing: each request connects when it first needs to. `db` is a top-level constant, computed once as the program loads. If the address is wrong, the `try` stops the program loading ([`Database.configure`](../../std/sql.md#Database.configure), [*A SQLite file*](../../std/sql.md#sqlite)).
- **`type Context = { db: Database }`** is the context's type, and **`Context({ db })`** builds the value the app holds. `Routes.create(Context)` replaces the earlier `Routes.create()`, and says that its handlers are given a `Context`. `respond` passes the context on to `dispatch`, as the last argument. The handlers could use the `db` constant directly. Passing the database in instead puts what a handler uses in its parameters, and lets a test give it a database of its own ([step 6](tests.md)).
- **The context comes last.** `handleHome` and `handleGreeting` take `context: Context` after the request and response. `handleHello` needs nothing from the context, so it leaves it off ([`Handler`](../../std/http.md#Handler)).
- **`` sql`…` ``** is a query. Skate sends an interpolation in it, such as `{name}`, to the database beside the SQL text, never as part of it. So no name can change what the query does ([`sql`](../../std/sql.md#sql), [*Templates*](../../language/templates.md)).
- **`fetchAll(string, …)`** reads every row into the type it's given, here the one column as text. **`execute`** runs a query for what it changes ([`fetchAll`](../../std/sql.md#Database.fetchAll), [`execute`](../../std/sql.md#Database.execute), [*Reading rows*](../../std/sql.md#rows)).
- **`onStart = prepare`** runs once, before the first request, and creates the table if it isn't there. If it fails, the server doesn't start, and says why ([`Application.create`](../../std/http.md#Application.create)).
