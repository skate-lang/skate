# Serve a frontend build

A frontend build tool (Vite, webpack, esbuild) writes an app's JavaScript and CSS to a folder, with a content hash in each name (`dist/assets/main-CZIUkM72.js`). The browser then asks for more chunks, fonts, and source maps, by names that your code never writes. Embed the folder with [`embedFiles`](../std/embed.md#file-sets), and give each file a route with [`addFiles`](../std/http.md#Routes.addFiles). This guide uses Vite. The other tools differ only in where they write.

## Build into the project {#build}

Run the build inside the folder that holds `skate.toml`, so that its output is part of the project. Make Vite write its manifest at the top of `dist/`:

```js
// vite.config.js
export default {
    build: {
        manifest: 'manifest.json',
    },
};
```

Vite's own default, `manifest: true`, writes `dist/.vite/manifest.json`. An embedded file's path can't have a part that starts with `.` ([*Which paths are read*](../std/embed.md#paths)): `embedFile` refuses it, and `**` skips it. With `'manifest.json'`, Vite writes `dist/manifest.json` (checked with Vite 6).

## Serve the files {#serve}

<!-- fragment: embeds a build's dist/ folder, which this page doesn't have -->
```sk8
import @skate.embed [embedFile, embedFiles];
import @skate.html [html];
import @skate.http [Request, Response, Routes];

constant entry = embedFile('dist/assets/main-*.js');

constant handleHome = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setHtml(html`<script type="module" src="/assets/{entry.name}"></script>`));

constant site = Routes.create()
    .add('GET', '/', handleHome)
    .addFiles('/assets', embedFiles('dist/assets/**'), 'dist/assets', immutable = true)
    .addFiles('/', embedFiles('dist/*'), 'dist')
    .finish();
```

- **There are two calls, because a browser can keep only hashed names for good.** `immutable = true` tells the browser to keep `dist/assets/` for a year without asking again. That is safe only for a file whose name changes when its content does. The files at the top (`favicon.svg`, `robots.txt`) keep `addFile`'s default, an `ETag` that the browser checks.
- **The page names the entry by a pattern** that matches exactly one file ([*Patterns*](../std/embed.md#patterns)), so a new build's hash needs no change in the code. A larger app can read the entry and its CSS from `manifest.json` instead.
- **The server also serves `dist/manifest.json`**, at `/manifest.json`. This is harmless, because the manifest names only files that are public already. To leave it out, write `embedFiles('dist/*').filter((file) => file.name != 'manifest.json')`.
- **Skate checks every route as the program loads.** The server doesn't start, and says which file and which line, if it finds one of these:
  - a file outside the folder;
  - a name that a URL can't hold as written;
  - an extension with no type;
  - a route at the same path as one of yours.

## A single-page app {#single-page-app}

An app that routes in the browser answers any path with its page, except under `/assets/`. If a browser asks there for a chunk of an old build, it should get a 404 and not the page's HTML:

<!-- fragment: embeds a build's dist/ folder, which this page doesn't have -->
```sk8
import @skate.embed [embedFile, embedFiles];
import @skate.http [Request, Response, Routes];
import @skate.http.status [Status];

constant page = embedFile('dist/index.html');

constant handleApp = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setFile(page, request));

constant handleMissingAsset = (request: Request, response: Response): Result<Response, Error> =>
    ok(response.setText('no such file').setStatus(Status.notFound));

constant site = Routes.create()
    .addFiles('/assets', embedFiles('dist/assets/**'), 'dist/assets', immutable = true)
    .add('GET', '/assets/*', handleMissingAsset)
    .add('GET', '/*', handleApp)
    .finish();
```

Each file's route is more specific than either wildcard, so it wins whatever order you add them in ([*Routing*](../std/http.md#routing)).

## Your own files {#own-files}

To give the same caching to a stylesheet or script of your own, outside the build, use [`toHashedPath`](../std/embed.md#EmbeddedFile.toHashedPath). The path it gives contains the start of the file's hash, so the path changes whenever the file does. One call names the file in both the routes and the page:

<!-- fragment: embeds a stylesheet, which this page doesn't have -->
```sk8
import @skate.embed [embedFile];
import @skate.html [Page];
import @skate.http [Routes];

constant css = embedFile('assets/site.css');

constant site = Routes.create()
    .addFile(`{css.toHashedPath()}`, css, immutable = true)
    .finish();

constant page = Page.create().addStylesheet(`{css.toHashedPath()}`);
```

If the stylesheet itself names a file, such as a font in a `url(…)`, that file keeps the path written there. Serve it with `addFile` at that path, without `immutable`.

## While you develop {#develop}

Run `vite build --watch` beside `skate serve`. Under the development profile, the server watches each `embedFiles` pattern. It rebuilds when a file that matches is added, changed, or removed ([`skate serve`](../tools/serve.md)), so it serves a new build's chunks with no restart.
