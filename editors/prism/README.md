# prism-skate

Skate syntax highlighting for [Prism](https://prismjs.com/), for blogs,
documentation, and other pages that show Skate code. It registers the
language `skate`, with `sk8` as an alias. Prism then highlights a block
marked `language-skate` or `language-sk8`.

If Prism has the languages loaded, `html`, `xml`, `sql`, and `regex`
templates are highlighted as HTML (with the CSS and JavaScript inside
`<style>` and `<script>`), XML, SQL, and regular expressions. Prism's
`markup` is both HTML and XML. Interpolations (`{expr}`), placeholders
(`{$name}`), and escapes (`` \` ``, `\{`, `\\`) are highlighted as Skate,
also inside attribute values and SQL strings. Without the language, or
with any other label, a template is a text template.

## Versions

The package's version is the Skate it describes: prism-skate X.Y.x
highlights Skate X.Y. It's published from Skate's own release tag,
`vX.Y.Z`, so there's no separate tag for it.

## Install

```sh
npm install prismjs prism-skate
```

## Use

In a page, load it after Prism and after the languages that templates
embed:

```html
<link rel="stylesheet" href="prism.css" />
<script src="prism.js"></script>             <!-- with markup, css, javascript, sql and regex -->
<script src="prism-skate.min.js"></script>

<pre><code class="language-skate">constant greet = (name: string): string => `Hello, {name}!`;</code></pre>
```

With a bundler or in Node:

```js
const Prism = require('prismjs');
require('prismjs/components/')(['markup', 'css', 'javascript', 'sql', 'regex']);
require('prism-skate');

const html = Prism.highlight(code, Prism.languages.skate, 'skate');
```

An `after-tokenize` hook adds the embedded languages. So they appear
with `Prism.highlight`, `Prism.highlightElement`, and
`Prism.highlightAll`, but not if you call `Prism.tokenize` directly.

## Tokens

The grammar uses the usual Prism names, so any theme colours them:
`keyword`, `boolean`, `string`, `number`, `comment`, `operator`,
`punctuation`, `function`, `class-name`, `builtin`, `property`, and
`namespace`. It also has more specific names for themes that want them,
each with one of those as its alias:

| Token | Alias | What |
|---|---|---|
| `doc-comment`, `hashbang` | `comment` | `///` and `//!` comments; a `#!` first line |
| `reserved`, `declaration-keyword` | `keyword` | reserved words (`class`, `public`, …); `property` starting a declaration |
| `function-definition` | `function` | the name a function is declared with |
| `method`, `hook` | `function` | `.name(…)`; `@iterate` |
| `type-definition`, `type-variable` | `class-name` | `type Name`; `$Item` |
| `template-string` | | a template; inside it `template-label` (`function`), `template-punctuation` (`string`), `string`, `escape`, `placeholder` (`variable`), and `interpolation` |
| `embedded` | `language-markup`, `language-sql`, `language-regex` | an `html`, `xml`, `sql`, or `regex` template's text |

The grammar recognises a type by its capital letter (`User`, `Élève`),
because Skate code is written that way. The built-in types (`string`,
`integer`, `s8`, `Result`, …) are `builtin`. Names may use letters from
any script, or emoji only (`🚀`).

## Limits

Prism matches with regular expressions, which can't count. So the grammar
matches a template with interpolations and braces nested up to five levels
deep. If a template nests deeper, it stays plain text, because the grammar
could end it in the wrong place. No code in Skate's own corpus nests more
than two levels.

## Development

```sh
npm install
npm test
```

`npm test` does this:

1. It runs `test/corpus.mjs`, which highlights every `.sk8` file in the repository's `corpus/` and `examples/`. The test fails if:
   - any text other than a name has no token;
   - a keyword from the lexer's table (`crates/skate-syntax/src/generated/kinds.rs`) isn't highlighted as a keyword;
   - a string, template, or comment doesn't end where it should;
   - an `html`, `xml`, `sql`, or `regex` template isn't highlighted as its language.
2. It runs `test/expect.mjs`, which has hand-written expectations for the hardest cases.
3. It builds `prism-skate.min.js`, and checks that it highlights the examples in the same way.
4. It checks that `docs/site/prism.js` and the homepage's copy, `homepage/assets/prism.js`, are what `build-site.mjs` writes.

From the repository's root, `make prism` runs it.

The documentation site (`docs/`) highlights its code with this grammar.
It depends on this folder as the Skate package `@local.prismskate`
(`skate.toml`, `skate/index.sk8`). That package embeds the
`prism-skate.js` in this folder, for the pages of the version that
`main` carries.

`make release` copies the grammar into the folder of the version that it
releases (`docs/X.Y/prism-skate.js`), and that version's pages then load
the copy. So a change here doesn't change how an older version's
examples look. To fix the grammar of an older version, edit its copy by
hand.

The site first loads Prism itself, from `docs/site/prism.js`. `make
prism-site` writes that file from the `prismjs` version that this folder
pins. The file is committed, so the site builds without npm.

The homepage (`homepage/`) is pinned to the latest release, so it serves
the grammar from that release's docs folder. It has its own copy,
`homepage/assets/prism-skate.js`, beside its copy of Prism. A test in
the repository checks that both copies have the same bytes as the docs'.

## License

MIT: see [LICENSE](LICENSE).
