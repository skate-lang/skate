# Tests

Checking every page by hand after each change gets slow. This step adds tests: code that calls the app the way the server does and checks what it answers. They need no server and no network, and each one runs against a database of its own, so they never touch `hello.sqlite`.

From here on, every step keeps its tests, and adds to them.

## The code {#code}

`skate.toml` and `src/index.sk8` are the same as in [step 5](05-database.md). The tests go in a new file, `src/index.test.sk8`:

<!-- example: examples/first-app/06-tests/src/index.test.sk8 -->
```sk8
// Tests call the app's functions as the server does, with requests they
// build and a context of their own, so no server or network is
// involved.

import @skate.http [Request, Response];
import @skate.sql [Database];
import @skate.test [assert, assertEqual, createResponse, describe, test];
import index [app, Context];

// A context with a private, empty database, which `onStart` has given
// its table, as the server does before the first request. Each test
// starts with an empty one.
constant createContext = (): Context => {
    constant context = Context({
        db: Database.configure('sqlite::memory:') ?? panic('the URL is right'),
    });
    app.onStart(context) ?? panic('the table is made');
    return context;
};

// `createResponse()` is the response the server starts each request
// with.
constant send = (context: Context, request: Request): Response =>
    app.onRequest(request, createResponse(), context);

constant get = (context: Context, path: string): Response =>
    send(context, Request.create('GET', path));

// What a browser sends when the home page's form is filled in.
constant postName = (context: Context, name: string): Response =>
    send(context, Request.create('POST', '/hello').setForm(type { name: string }, { name }));

// A body is `bytes`; these are text the app wrote.
constant readText = (sent: Response): string => string(sent.body) ?? panic('the body is text');

describe('saying hello', () => {
    test('sends the browser to the greeting', () => {
        constant sent = postName(createContext(), ' Ada ');
        assertEqual(sent.status, 303);
        assertEqual(sent.headers.get('location'), '/hello/Ada');
    });
    test('lists the names, newest first', () => {
        constant context = createContext();
        postName(context, 'Ada');
        postName(context, 'Grace');
        constant home = readText(get(context, '/'));
        assert(
            home.contains(
                '<li><a href="/hello/Grace">Grace</a></li><li><a href="/hello/Ada">Ada</a></li>',
            ),
        );
    });
    test('refuses an empty name, and keeps nothing', () => {
        constant context = createContext();
        constant sent = postName(context, '   ');
        assertEqual(sent.status, 422);
        assertEqual(readText(sent), '`/name` can\'t be empty');
        assert(readText(get(context, '/')).contains('<li>') == false);
    });
});

describe('the greeting', () => {
    test('escapes the name in the URL', () => {
        constant page = readText(get(createContext(), '/hello/%3Cb%3EAda'));
        assert(page.contains('<h1>Hello, &lt;b&gt;Ada!</h1>'));
    });
});

test('answers 404 where there is no page', () => {
    assertEqual(get(createContext(), '/nothing').status, 404);
});
```

## Run it {#run}

In the project's folder:

```sh
skate test
```

```text
src/index.test.sk8
  ✓ saying hello › sends the browser to the greeting
  ✓ saying hello › lists the names, newest first
  ✓ saying hello › refuses an empty name, and keeps nothing
  ✓ the greeting › escapes the name in the URL
  ✓ answers 404 where there is no page

5 tests in 1 file: 5 passed, 0 failed
```

To see one fail, change `'Hello, world!'` in `index.sk8` to something else, or break a rule: the report says which test failed, and shows both values `assertEqual` compared.

## What's new {#names}

- **A file whose name ends in `.test.sk8` is a test file**, and `skate test` runs every one in the project. Unlike other files, its top level may call functions: each `test('…', () => …)` declares a test, and `describe` groups them under a heading ([*Test files*](../../language/files-and-imports.md#test-files), [`skate test`](../../tools/test.md)).
- **`import index [app, Context]`** imports from the app's own `src/index.sk8`, by its name without `.sk8`. That's why `app` and `Context` are exported.
- **The test calls `app.onStart` and `app.onRequest` itself**, with a context of its own, the way the server calls them with the app's ([*Calling the app*](../../std/test.md#calling-the-app)).
- **`'sqlite::memory:'`** is a database that lives only in memory, private to the test, and empty when each test starts, so tests can't see each other's names ([*A SQLite file*](../../std/sql.md#sqlite)).
- **`Request.create`** builds a request as the server would, **`setForm`** gives it a form's body, and **`createResponse()`** is the response the server starts each request with ([`Request.create`](../../std/http.md#Request.create), [`setForm`](../../std/http.md#Message.setForm), [`createResponse`](../../std/test.md#createResponse)).
- **`assert` and `assertEqual`** stop the test when what they check doesn't hold ([`assert`](../../std/test.md#assert), [`assertEqual`](../../std/test.md#assertEqual)).
- **`?? panic('…')`** takes the value out of a `Result`, and stops with that message if there isn't one: here a mistake in the test, not something to handle ([*Errors*](../../language/errors.md)).

Next: [A layout and a stylesheet](07-layout.md).
