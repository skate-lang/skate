# A form

This step puts a form on the home page that asks for a name. The browser sends it as a `POST`, the app reads it into a record and checks it, and then sends the browser on to the greeting with a **redirect**: a response that tells the browser to go to another address.

## The code {#code}

`skate.toml` is unchanged. `src/index.sk8` adds the form, its type and its rules, and a handler for `POST /hello`:

<!-- example: examples/first-app/04-form/src/index.sk8 -->
```sk8
import @skate.errors [Validator];
import @skate.html [html, Html, Page];
import @skate.http [Application, Request, Response, Route, Routes];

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

// The home page, with a form that asks for a name.
constant renderHome = (): Html => Page.create().finish({
    title: 'Hello',
    body: html`<h1>Hello, world!</h1>
<form method="post" action="/hello">
    <label>Your name <input name="name" required></label>
    <button type="submit">Say hello</button>
</form>`,
});

// A hole in an `html` template is escaped, so a name in the URL is
// shown as text: it can't add markup to the page.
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

// `POST /hello`, from the home page's form. A form that doesn't fit
// `Greeting`, or breaks a rule, fails with every problem in it, and is
// answered 422. Otherwise the browser is sent to the greeting's page
// with a 303, so it follows with a `GET`, and reloading that page
// doesn't send the form again.
constant handleGreeting = (request: Request, response: Response): Result<Response, Error> => {
    constant greeting = try request.decodeForm(Greeting, rules = greetingRules);
    return ok(response.redirect(helloRoute.fill({ name: greeting.name.trim() })));
};

// Which handler answers which request: a method, a pattern and a
// handler each. `type {}` is the empty record: the handlers are given
// no context of the app's.
constant routes = Routes.create(type {})
    .add('GET', '/', handleHome)
    .add('GET', '/hello/:name', handleHello)
    .add('POST', '/hello', handleGreeting);

// The response to every request: the route's, or, when no route takes
// it, a 404.
constant respond = (request: Request, response: Response): Response =>
    routes.dispatch(request, response, {}).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond);
```

## Run it {#run}

At <http://127.0.0.1:8080/>, type a name and press **Say hello**: the browser goes to `/hello/` and the name. `curl` shows the two halves, the redirect and where it points:

```sh
curl -i -d 'name=Grace Hopper' http://127.0.0.1:8080/hello
```

It answers `303 See Other`, with `location: /hello/Grace%20Hopper`: the space is written `%20` in an address. A name of only spaces breaks the first rule, and is answered `422 Unprocessable Entity` with the text `` `/name` can't be empty ``:

```sh
curl -i -d 'name= ' http://127.0.0.1:8080/hello
```

The browser doesn't let you send the form empty, because of the input's `required`, but the app can't count on that: anything can send a request.

## What's new {#names}

- **`type Greeting = { name: string }`** declares a record type: a value with a `name` field holding a `string`. It's the form's fields, so the type says what the app expects to receive ([*Records*](../../language/records.md)).
- **`request.decodeForm(Greeting, rules = greetingRules)`** reads the form into a `Greeting`. A form that doesn't fit the type, or breaks a rule, fails with an `InvalidBody` that lists every problem, and `response.answer` makes it a 422 ([`decodeForm`](../../std/http.md#Request.decodeForm), [*Requests and their bodies*](../../std/http.md#bodies)).
- **A `Validator`** holds the rules a value must keep beyond its type. `'/name'` is the field each rule is about, and the text is what the visitor is told ([*Rules beyond the type*](../../std/errors.md#validators)).
- **`try`** passes a failure on: if the form can't be read, `handleGreeting` stops there and fails with the same error ([*Errors*](../../language/errors.md)).
- **`Route.create` and `fill`** build the greeting's address from a name, written correctly whatever the name holds ([`Route.create`](../../std/http.md#Route.create), [`fill`](../../std/http.md#Route.fill)).
- **`response.redirect(…)`** answers `303 See Other`, which sends the browser to the address with a `GET`. Answering a form this way means reloading the page that follows doesn't send the form again ([`redirect`](../../std/http.md#Response.redirect)).

Next: [A database](05-database.md), so the app remembers who said hello.
