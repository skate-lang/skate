# Hello, world

These pages build a small web app in eight steps. The app starts as a page that says hello, and ends with a database, tests, and signing in. Each step adds one thing to the step before it, and says what that thing is for. Every step is a whole project in Skate's repository, under `examples/first-app/`. The files these pages show are exactly those files, checked and tested with Skate itself.

You need Skate installed ([*Install*](../install.md)). This first step is the smallest app there is: it answers every request with `Hello, world!`.

## Make the project {#project}

A **project** is a folder with a `skate.toml` in it. Make a folder called `hello`, and write two files in it by hand. The first, `skate.toml`, says which version of Skate the project is written for:

<!-- example: examples/first-app/01-hello/skate.toml -->
```toml
[project]
skate = '0.5'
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

Open <http://127.0.0.1:8080> in a browser, and the page says `Hello, world!`. Every other address on the server, such as `/anything`, says the same, because the app answers every request the same way. To stop the server, press Ctrl-C.

A profile is a named group of settings for one way to run the app. The `development` profile is for working on it. An error shows a detailed page, and the server reloads the program when you save a file. You can leave the server running while you follow the next steps ([`skate serve`](../../tools/serve.md#development), [*Profiles*](../../tools/profiles.md)).

`skate check` checks the code without running it, and prints `no problems found`. The folder of every step but step 5 also has a test file in the repository, `src/index.test.sk8`; [step 6](tests.md) explains tests.

## What's in it {#names}

- **`import @skate.http [Application]`** imports the name `Application` from `@skate.http`, the standard library's file for HTTP. Every name a file uses is declared in it, imported by name, or built in ([*Files and imports*](../../language/files-and-imports.md)).
- **`export constant app`** is what the server serves: the entrypoint's exported constant named `app`. A `constant` is a name for a value that never changes, and `export` lets the server, and later the tests, see it ([`Application`](../../std/http.md#Application)).
- **`Application.create(onRequest = …)`** makes the app. `onRequest = …` gives an argument by its name. The call leaves out the other parameters, `context` and `onStart`, so they take their defaults ([`Application.create`](../../std/http.md#Application.create)).
- **`(request, response) => …`** is a function, written in place. The server calls it with `request` and `response`. `request` is what the browser sent (its method, address, and headers). `response` is a response the function can fill in and return. The server also passes a third argument, the app's **context**. This function leaves it off, because a function may take fewer parameters than it's given ([*Functions*](../../language/functions.md)). [Step 5](database.md) uses the context.
- **`response.setText(…)`** gives the response a body of plain text, and the function returns it ([`setText`](../../std/http.md#Message.setText)).
