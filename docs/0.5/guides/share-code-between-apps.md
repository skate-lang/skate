# Sharing code between apps in one repository

A shop and a wiki are in one repository, and both write their pages' titles and paths the same way. The code they share goes in a small library project of its own. Each app depends on the library by its path: a **path dependency** ([Packages](../tools/packages.md#path-dependencies)). The worked example is `examples/shared-code`:

```text
examples/shared-code/
  shared/   the library, @local.shared
  app/      the shop
  wiki/     the wiki
```

Each folder is a project with its own `skate.toml`, so you check, test, build, and deploy each app on its own.

## The library {#the-library}

A `[package]` table makes `shared/` a library. The table gives its name, a version, and the files that the apps may import. The name is under `@local`, the namespace for code that's never published. The version stays `0.0.0`, because nothing asks for a version of this library:

<!-- example: examples/shared-code/shared/skate.toml -->
```toml
[project]
skate = '0.5'
source = '.'

# A library, never published: `app/` and `wiki/` depend on it by its
# path. `@local` is the namespace for code like this.
[package]
name = '@local.shared'
version = '0.0.0'
exports = ['index']
```

<!-- example: examples/shared-code/shared/index.sk8 -->
```sk8
//! What the shop and the wiki both show: their pages' titles, and the
//! paths made from them.

/// A title as a path segment: trimmed, lowercase, its words joined by
/// `-`. `slugify(' Opening Hours ')` is `'opening-hours'`.
export constant slugify = (title: string): string =>
    title.trim().toLowerCase().split(' ').join('-');

/// What a page's `<title>` says: the page's own title, then the
/// company's name.
export constant writePageTitle = (page: string): string => `{page} · Acme`;
```

Its tests are beside it, in `shared/index.test.sk8`, and `skate test` in `shared/` runs them.

## Depending on it {#depending-on-it}

In each app's folder, run `skate package add`. It reads the library's `skate.toml`, shows what the library's code needs, and writes the dependency. Here the code needs nothing, so it's **pure**:

```text
$ cd examples/shared-code/app
$ skate package add @local.shared --path ../shared
@local.shared ../shared  pure
```

<!-- example: examples/shared-code/app/skate.toml -->
```toml
[project]
skate = '0.5'

# The shop. `../shared` is read in place: an edit there is what the next
# `skate check` here sees.
[dependencies]
'@local.shared' = { path = '../shared' }
```

The app imports the library by its name, as it would any package:

<!-- example: examples/shared-code/app/src/index.sk8 -->
```sk8
import @local.shared [slugify, writePageTitle];
import @skate.http [Application, Request, Response, Routes];

// `GET /`: the shop's front page.
constant handleHome = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setText(writePageTitle('Shop')));

// `GET /products/Blue Mug`: where a product's page is.
constant handleProduct = (
    request: Request<{ name: string }>,
    response: Response,
): Result<Response, Error> =>
    ok(
        response.setText(
            `{writePageTitle(request.params.name)}: /products/{slugify(request.params.name)}`,
        ),
    );

constant routes = Routes.create()
    .add('GET', '/', handleHome)
    .add('GET', '/products/:name', handleProduct)
    .finish();

constant respond = (request: Request, response: Response): Response =>
    routes.dispatch(request, response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond);
```

`wiki/` does the same. Each app's `skate.lock` records the library by its folder alone, with no version or hash. Commit it like any lock file:

<!-- example: examples/shared-code/wiki/skate.lock -->
```json
{
  "version": 2,
  "packages": [
    {
      "name": "@local.shared",
      "path": "../shared"
    }
  ]
}
```

## Changing the shared code {#changing-the-shared-code}

Skate copies and fetches nothing: `skate check`, `skate test`, and `skate serve` in `app/` read `../shared` as it is. After you edit the library, the next check of the shop, or of the wiki, reads the edit.

If a change breaks a caller, that app's check fails at the call. If the error is inside the library, both apps' checks report it, and name the file by where it is (`../shared/index.sk8`). `skate test` in an app runs only that app's tests, so run the library's tests in `shared/`.

## When shared code needs network {#when-shared-code-needs-network}

Suppose the shop starts to show what's in stock. You put the client for the stock service in the shared library, because the wiki may want it one day:

```sk8
//! What the shop and the wiki both show: their pages' titles, and the
//! paths made from them.

import @skate.http [HttpClient];

/// A title as a path segment: trimmed, lowercase, its words joined by
/// `-`. `slugify(' Opening Hours ')` is `'opening-hours'`.
export constant slugify = (title: string): string =>
    title.trim().toLowerCase().split(' ').join('-');

/// What a page's `<title>` says: the page's own title, then the
/// company's name.
export constant writePageTitle = (page: string): string => `{page} · Acme`;

/// A client for the stock service, which says what's in stock.
export constant connectStock = (): Result<HttpClient, Error> =>
    HttpClient.configure('https://stock.example.com');
```

To make a client of its own, the library needs the `network` permission, and neither app allowed the library any permission. The wiki's check therefore fails, though the wiki never calls `connectStock`: a permission covers what the library's code can do, not only what one app calls.

This is different from a package fetched from git. That package changes only at a new version, and `skate package upgrade` stops on a version that needs more. A library read in place can change at any edit, so **every `skate check` of each app compares what the library's code needs with what the app allows it**.

```text
$ cd examples/shared-code/wiki
$ skate check
error[E0776]: `@local.shared` needs network, which this project doesn't allow it
   ╭▸ skate.toml:6:1
   │
 6 │ '@local.shared' = { path = '../shared' }
   │ ━━━━━━━━━━━━━━━ the line to change
   │
   ⸬  ../shared/index.sk8:16:17
   │
16 │ export constant connectStock = (): Result<HttpClient, Error> =>
   │                 ──────────── @local.shared: network through `HttpClient.configure`
   │
   ├ note: A library read from its folder is checked whenever this project is: what its code can do by itself, with everything it pulls in, has to fit its `allow`.
   ╰ help: if it should, allow it here: `'@local.shared' = { path = '../shared', allow = ['network'] }`; otherwise take the call out of `@local.shared`
```

`skate check --write` won't add the permission: only a person decides what a dependency may do. You can do one of three things:

- **Allow the permission where it's wanted.** In the shop's `skate.toml`, write the line that the help gives, `'@local.shared' = { path = '../shared', allow = ['network'] }`, and add the service to `[network] destinations` ([`destinations`](../tools/skate-toml/network.md#destinations)). The wiki needs the same permission while the client is in the library that it uses.
- **Keep the network out of the shared library.** Put the client in the shop, or in a second library, `@local.stock`, that only the shop depends on. The wiki's `allow` list then stays empty.
- **Pass the client as a parameter.** The shop makes the client, and the shared code takes it as a parameter. Code that uses a client it's given needs no permission ([Packages](../tools/packages.md)).

The library's own `skate check` in `shared/` also asks for `capabilities = ['network']` under its `[package]` (E0714), so what the library says it needs stays true.

## Deploying {#deploying}

`skate build` in `app/` compiles the library into `app.sk8r`, which then runs without `shared/` beside it ([`skate build`](../tools/build.md)). `skate check app.sk8r` lists the library among the program's packages. Build and deploy each app on its own.

## Publishing it later {#publishing-it-later}

You can't publish a library that has a path dependency, or one that is named under `@local`. To publish `shared/`:

1. Give it a namespace of its own (`@acme.shared`).
2. Tag a version in its own repository.
3. In each app, change the dependency's line to `'@acme.shared' = { git = '…', version = '1.0.0' }` with `skate package add`.
4. Change each import to the new name.

If you name a library under its own namespace from the start, only the dependency's line changes.
