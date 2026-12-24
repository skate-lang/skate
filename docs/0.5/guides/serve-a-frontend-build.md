# Serve a frontend build

A frontend build tool (Vite, webpack, esbuild) writes an app's JavaScript and CSS to a folder, with a content hash in each name (`dist/assets/main-CZIUkM72.js`), and the browser then asks for more chunks, fonts and source maps by names your code never writes. Embed the folder with [`embedFiles`](../std/embed.md#file-sets) and give each file a route with [`addFiles`](../std/http.md#Routes.addFiles). This guide uses Vite; the others differ only in where they write.

## Build into the project {#build}

Run the build inside the folder that holds `skate.toml`, so its output is part of the project, and have Vite write its manifest at the top of `dist/`:

```js
// vite.config.js
export default {
    build: {
        manifest: 'manifest.json',
    },
};
```

Vite's own default, `manifest: true`, writes `dist/.vite/manifest.json`, and an embedded file's path can't have a part starting with `.` ([*Which paths are read*](../std/embed.md#paths)): `embedFile` refuses it and `**` skips it. With `'manifest.json'` it's `dist/manifest.json` (checked with Vite 6).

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

- **Two calls, because only hashed names can be cached for good**: `immutable = true` tells the browser to keep `dist/assets/` for a year without asking, which is safe only for a file whose name changes when it does. The files at the top (`favicon.svg`, `robots.txt`) keep `addFile`'s default, an `ETag` the browser checks.
- **The page names the entry by a pattern** that matches exactly one file ([*Patterns*](../std/embed.md#patterns)), so a new build's hash needs no change in code. A larger app reads the entry and its CSS from `manifest.json` instead.
- **`dist/manifest.json` is served too**, at `/manifest.json`, which is harmless: it names only files that are public already. Leave it out with `embedFiles('dist/*').filter((file) => file.name != 'manifest.json')`.
- **Every route is checked as the program loads**: a file outside the folder, a name a URL can't hold as written, an extension with no type, or a route at the same path as one of yours stops the server starting and says which file and which line.

## A single-page app {#single-page-app}

An app that routes in the browser answers its page for any path, except under `/assets/`, where a chunk an old build named should get a 404 rather than the page's HTML:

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

Each file's route is more specific than either wildcard, so it wins whatever order they're added in ([*Routing*](../std/http.md#routing)).

## Your own files {#own-files}

A stylesheet or script of your own, outside the build, gets the same caching from [`toHashedPath`](../std/embed.md#EmbeddedFile.toHashedPath): its path has the start of the file's hash in it, so it changes whenever the file does, and one call names the file in the routes and in the page:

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

A file the stylesheet names itself, such as a font in a `url(…)`, keeps the path written there: serve it with `addFile` at that path, without `immutable`.

## While you develop {#develop}

Run `vite build --watch` beside `skate serve`. Under the development profile the server watches each `embedFiles` pattern and rebuilds when a file it matches is added, changed or removed ([`skate serve`](../tools/serve.md)), so a new build's chunks are served with no restart.
