# Hello, world

These pages build a small web app in eight steps, from a page that says hello to an app with a database, tests and signing in. Each step adds one thing to the step before it, and says what it's for. Every step is a whole project in Skate's repository, under `examples/first-app/`, and the files these pages show are those files exactly, checked and tested with Skate itself.

You need Skate installed ([*Install*](../install.md)). This first step is the smallest app there is: it answers every request with `Hello, world!`.

## Make the project {#project}

A **project** is a folder with a `skate.toml` in it. Make a folder called `hello`, and in it write two files by hand. The first, `skate.toml`, says which version of Skate the project is written for:

<!-- example: examples/first-app/01-hello/skate.toml -->
```toml
[project]
skate = '0.3'
```

The second, `src/index.sk8`, is the program. `index.sk8` in `src/` is the project's **entrypoint**, the file the server starts from:

<!-- example: examples/first-app/01-hello/src/index.sk8 -->
```sk8
import @skate.http [Application];

// The server calls this function once for each request, and sends the
// response it returns.
export constant app = Application.create(
    onRequest = (request, response) => response.setText('Hello, world!'),
);
```

## Run it {#run}

In the `hello` folder, start the server:

```sh
skate serve --profile development
```

Open <http://127.0.0.1:8080> in a browser, and the page says `Hello, world!`. So does every other address on the server, such as `/anything`, since the app answers every request the same way. Stop the server with Ctrl-C.

The `development` profile is for working on an app: an error shows a detailed page, and the server reloads the program when you save a file, so you can leave it running while you follow the next steps ([`skate serve`](../../tools/serve.md#development), [*Profiles*](../../tools/profiles.md)).

`skate check` checks the code without running it, and prints `no problems found`. Every step's folder in the repository also has a test file, `src/index.test.sk8`; [step 6](06-tests.md) explains tests.

## What's in it {#names}

- **`import @skate.http [Application]`** brings the name `Application` in from `@skate.http`, the standard library's file for HTTP. Every name a file uses is declared in it, imported by name, or built in ([*Files and imports*](../../language/files-and-imports.md)).
- **`export constant app`** is what the server serves: the entrypoint's exported constant named `app`. A `constant` is a name for a value that never changes, and `export` lets the server, and later the tests, see it ([`Application`](../../std/http.md#Application)).
- **`Application.create(onRequest = …)`** makes the app. `onRequest = …` gives an argument by its name. The app's other parameters, `context` and `onStart`, are left out, so they take their defaults ([`Application.create`](../../std/http.md#Application.create)).
- **`(request, response) => …`** is a function, written in place. The server calls it with `request`, what the browser sent (its method, address and headers), and `response`, a response it can fill in and return. The server also passes a third argument, the app's **context**, which this function leaves off: a function may take fewer parameters than it's given ([*Functions*](../../language/functions.md)). [Step 5](05-database.md) uses the context.
- **`response.setText(…)`** gives the response a body of plain text, and the function returns it ([`setText`](../../std/http.md#Message.setText)).

Next: [Routes](02-routes.md), a different answer for each address.
