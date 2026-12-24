# Skate

Skate is a strictly typed language, designed for general-purpose programming and built first for the web. Today Skate programs run on a bytecode VM: as web apps under the Skate server, as scripts, and as tests. Native compilation comes later.

## A first look {#first-look}

A web app with one HTML page and one JSON endpoint, in `src/index.sk8`:

<!-- example: examples/hello/src/index.sk8 -->
```sk8
import @skate.html [html, Page];
import @skate.http [Application, Request, Response, Routes];

type Greeting = { greeting: string, name: string };

// `GET /?name=Ada`: a page. An interpolation in an `html` template is
// escaped, so a name can't add markup to it.
constant handleHome = (request: Request, response: Response): Result<Response, Error> => {
    constant name = request.url.query.get('name') ?? 'world';
    constant body = html`<h1>Hello, {name}!</h1>`;
    return ok(response.setHtml(Page.create().finish({ title: 'Hello', body })));
};

// `GET /greetings/Ada`: JSON. `:name` is read into the type the request
// states.
constant handleGreeting = (
    request: Request<{ name: string }>,
    response: Response,
): Result<Response, Error> =>
    ok(response.setJson(Greeting, Greeting({ greeting: 'Hello', name: request.params.name })));

// The routes: a method, a pattern and a handler each. The handlers
// need nothing from the app, so the routes are made with no context.
constant routes = Routes.create()
    .add('GET', '/', handleHome)
    .add('GET', '/greetings/:name', handleGreeting)
    .finish();

// What the server serves. It calls `respond` once for each request; no
// route for the path is a 404.
export constant app = Application.create(onRequest = respond);

constant respond = (request: Request, response: Response): Response =>
    routes.dispatch(request, response).catch((error) => ok(response.answer(error)));
```

[`skate serve`](tools/serve.md) serves it. [*Your first app*](learn/first-app/hello.md) builds an app like it step by step, from a hello world to signing in. The server handles each request on its own. When a request is done, everything its code opened is closed, so the next request starts with nothing left over ([*How Skate code runs*](learn/how-skate-code-runs.md)).

A test calls the app directly, with no server or network, in `src/index.test.sk8`. [`skate test`](tools/test.md) runs it:

<!-- example: examples/hello/src/index.test.sk8 -->
```sk8
import @skate.http [Request];
import @skate.test [assertEqual, createResponse, test];
import index [app];

test('the greeting is JSON', () => {
    constant request = Request.create('GET', '/greetings/Ada');
    constant sent = app.onRequest(request, createResponse(), app.context);
    assertEqual(string(sent.body) ?? panic('text'), '{"greeting":"Hello","name":"Ada"}');
});
```

A script is a file that exports `main`. The parameters of `main` are the script's command line. This script is `src/greet.sk8`. [`skate run`](tools/run.md) runs it: `skate run src/greet.sk8 Ada` prints `Hello, Ada!`, and `--help` prints its usage.

<!-- example: examples/hello/src/greet.sk8 -->
```sk8
#!/usr/bin/env skate-run
import @skate.io [print];

/// Greets `name`, or everyone with `--everyone`.
export constant main = (name: string, everyone: boolean = false): void => {
    print((everyone) ? 'Hello, everyone!' : `Hello, {name}!`);
};
```

## Status {#status}

Skate is at an early stage, and these pages describe version 0.5. Before 1.0, each minor version may change the language, so a project names the version it's written for in its `skate.toml` (`skate = '0.5'`). `skate check --write` moves a project to the Skate you're running. The changelog says what the command can't do for you.

In these pages, **(later)** marks something that's planned but not built yet. **(provisional)** marks a decision that may change when there's real Skate code to judge it by. [*What's settled, and what isn't*](about/status.md) says which parts are which, and [*Planned features*](about/planned-features.md) lists what's coming.

## How these pages are organised {#organisation}

- **Learn** teaches Skate. It puts topics in an order for learning, and leaves some things out. It has [installing Skate](learn/install.md), [the `skate` commands](learn/commands.md) in brief, [*Your first app*](learn/first-app/hello.md), and [*How Skate code runs*](learn/how-skate-code-runs.md). *Your first app* has eight steps, from a hello world to signing in. If you know JavaScript or TypeScript, [*Skate for JavaScript developers*](learn/skate-for-javascript.md) lists where Skate is close but spelt differently.
- **The language** specifies what's true of every Skate program, with no `import`: its syntax, types, errors, and the rest. It's complete, and its pages are in reading order, starting with [*Syntax*](language/syntax.md).
- **The standard library** has a page for each file, such as [`@skate.http`](std/http.md), grouped by what it's for.
- **Tools and the server** covers each `skate` command in full, `skate.toml`, and the Skate server: the request lifecycle, its limits, and its log.
- **Guides** show how to do a job that spans several of these, such as translating an app. They link to the rules and don't repeat them.
- **Diagnostics** explains each error and warning code. Until its pages are written, use `skate explain <code>` to print the explanation of a code.
- **About Skate** says what Skate is for, the principles behind it, and what's settled.
