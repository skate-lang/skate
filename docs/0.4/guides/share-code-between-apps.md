# Sharing code between apps in one repository

A shop and a wiki live in one repository, and both write their pages' titles and paths the same way. The code they share goes in a small library project of its own, which each app depends on by its path: a **path dependency** ([Packages](../tools/packages.md#path-dependencies)). The worked example is `examples/shared-code`:

```text
examples/shared-code/
  shared/   the library, @local.shared
  app/      the shop
  wiki/     the wiki
```

Each folder is a project with its own `skate.toml`, so each app is checked, tested, built and deployed on its own.

## The library {#the-library}

A `[package]` table makes `shared/` a library: its name, a version, and the files the apps may import. It's named under `@local`, the namespace for code that's never published, and its version stays `0.0.0`, since nothing asks for a version of it:

<!-- example: examples/shared-code/shared/skate.toml -->
```toml
[project]
skate = '0.4'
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

In each app's folder, `skate package add` reads the library's `skate.toml`, shows what its code needs (nothing, here: it's **pure**) and writes the dependency:

```text
$ cd examples/shared-code/app
$ skate package add @local.shared --path ../shared
@local.shared ../shared  pure
```

<!-- example: examples/shared-code/app/skate.toml -->
```toml
[project]
skate = '0.4'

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

`wiki/` does the same. Each app's `skate.lock` records the library by its folder alone, with no version or hash, and is committed like any lock:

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

Nothing is copied or fetched: `skate check`, `skate test` and `skate serve` in `app/` read `../shared` as it is, so an edit there is what the shop's next check sees, and the wiki's. A change that breaks a caller fails that app's check at the call, and an error inside the library is reported by both apps' checks, named by where the file is (`../shared/index.sk8`). `skate test` in an app runs that app's tests only; run the library's in `shared/`.

## When shared code needs network {#when-shared-code-needs-network}

Say the shop starts showing what's in stock, and the client for the stock service goes in the shared library, because the wiki may want it one day:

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

Making a client of its own needs the `network` capability, and neither app allowed the library any. This is the difference from a package fetched from git: that one changes only at a new version, which `skate package upgrade` stops on, while a library read in place changes at any edit, so **every `skate check` of each app compares what the library's code needs with what the app allows it**. The wiki's check fails, though the wiki never calls `connectStock`: a grant covers what the library's code can do, not only what one app calls.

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
   ╰ help: if it should, grant it here: `'@local.shared' = { path = '../shared', allow = ['network'] }`; otherwise take the call out of `@local.shared`
```

`skate check --write` won't add the grant: only a person decides what a dependency may do. There are three ways on:

- **Grant it where it's wanted.** In the shop's `skate.toml`, the line the help gives, `'@local.shared' = { path = '../shared', allow = ['network'] }`, with the service in `[network] destinations` ([`destinations`](../tools/skate-toml/network.md#destinations)). The wiki needs the same grant while the client is in the library it uses.
- **Keep the network out of the shared library.** Put the client in the shop, or in a second library, `@local.stock`, that only the shop depends on, so the wiki's grant stays empty.
- **Hand the client in.** The shop makes the client, and the shared code takes it as a parameter: using a client it's given needs no capability ([Packages](../tools/packages.md)).

The library's own `skate check` in `shared/` also asks for `capabilities = ['network']` under its `[package]` (E0714), so what it says it needs stays true.

## Deploying {#deploying}

`skate build` in `app/` compiles the library into `app.sk8r`, which then runs with no `shared/` beside it ([`skate build`](../tools/build.md)); `skate check app.sk8r` counts it among the program's packages. Each app is built and deployed on its own.

## Publishing it later {#publishing-it-later}

A library with a path dependency, or named under `@local`, isn't published. To publish `shared/`, give it a namespace of its own (`@acme.shared`), tag a version in its own repository, and change each app's line to `'@acme.shared' = { git = '…', version = '1.0.0' }` with `skate package add`, and each import to the new name. A library named under its own namespace from the start needs only the line changed.
