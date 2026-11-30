# Routes

The app from [step 1](hello.md) says the same thing at every address. This step gives it two pages, `/` and `/hello/Ada`, where the name comes from the address, and a 404 for any other address. A **route** is one of those pages: a method (`GET`), a pattern for the path (`/hello/:name`), and the function that answers it, its **handler**.

## The code {#code}

`skate.toml` is the same as in step 1. `src/index.sk8` now holds a handler for each page, as named functions, and a table of routes:

<!-- example: examples/first-app/02-routes/src/index.sk8 -->
```sk8
import @skate.http [Application, Request, Response, Routes];

// `GET /`.
constant handleHome = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setText('Hello, world!'));

// `GET /hello/Ada`. The route's `:name` is read into the type the
// request states: here a `string`, `request.params.name`.
constant handleHello = (
    request: Request<{ name: string }>,
    response: Response,
): Result<Response, Error> => ok(response.setText(`Hello, {request.params.name}!`));

// Which handler answers which request: a method, a pattern and a
// handler each. The handlers are given no context of the app's.
constant routes = Routes.create()
    .add('GET', '/', handleHome)
    .add('GET', '/hello/:name', handleHello)
    .finish();

// The response to every request: the route's, or, when no route takes
// it, a 404.
constant respond = (request: Request, response: Response): Response =>
    routes.dispatch(request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond);
```

## Run it {#run}

With `skate serve --profile development` running (it picks up the change by itself), <http://127.0.0.1:8080/> says `Hello, world!`, and <http://127.0.0.1:8080/hello/Ada> says `Hello, Ada!`. Any other address, such as `/hello` or `/nothing`, is a 404, with `no page at /nothing` as its text. `curl -i` shows the status line as well as the body:

```sh
curl -i http://127.0.0.1:8080/hello/Ada
```

## What's new {#names}

- **A named function writes its parameters' types**: `(request: Request, response: Response)`. A function written in place, as in step 1, can take its types from where it's passed; a named one says them ([*Functions*](../../language/functions.md)). The handlers still leave off the context.
- **`Request<{ name: string }>`** is a request whose route matched a `name`, as a `string`: `request.params.name`. The pattern's `:name` and the type's field must agree, and `skate check` says so if they don't ([`Routes.add`](../../std/http.md#Routes.add), [*Routing*](../../std/http.md#routing)).
- **`Result<Response, Error>`** says a handler gives back a `Response`, or fails with an error. `ok(…)` is the success. Failing is how a handler stops a request it can't answer ([*Errors*](../../language/errors.md)).
- **`` `Hello, {request.params.name}!` ``** is a text template: what's in `{…}` is put into the text ([*Templates*](../../language/templates.md)).
- **`Routes.create()`** makes an empty table of routes, and each `.add` gives back a copy with one more. With nothing between its parentheses, the table's handlers are given no context from the app, since they need nothing from it yet; [step 5](database.md) names the context they're given ([`Routes.create`](../../std/http.md#Routes.create)).
- **`.finish()`** ends the table in a **router**, the value that answers requests, once it has checked that no two routes could take the same path with neither more specific. If two do, the app doesn't start, and the error names both routes (E0692). It runs once, as the program loads, because `routes` is a top-level constant ([`finish`](../../std/http.md#Routes.finish)).
- **`routes.dispatch(request, response)`** runs the handler of the route that takes the request; routes made with no context are given none. When none does, it fails with a `NotFound`. **`.catch`** turns any failure into a response, and **`response.answer(error)`** chooses it: a 404 for a `NotFound`, and a bare 500 for anything unexpected, with the reason in the server's log ([`dispatch`](../../std/http.md#Router.dispatch), [`answer`](../../std/http.md#Response.answer)). `respond` returns a `Response`, never a failure, so every request gets an answer.
