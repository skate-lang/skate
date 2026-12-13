# prism-skate

Skate syntax highlighting for [Prism](https://prismjs.com/), for blogs,
documentation and other pages that show Skate code. It registers the
language `skate`, with `sk8` as an alias, so a block marked
`language-skate` or `language-sk8` is highlighted.

`html`, `xml`, `sql`, and `regex` templates are highlighted as HTML (with
the CSS and JavaScript inside `<style>` and `<script>`), XML, SQL, and
regular expressions, when Prism has those languages loaded (Prism's
`markup` is both HTML and XML); their interpolations
(`{expr}`) are highlighted as Skate, also inside attribute values and SQL
strings, and so are placeholders (`{$name}`) and escapes (`` \` ``, `\{`,
`\\`). Without the language, or with any other label, a template is a
text template.

## Versions

The package's version is the Skate it describes: prism-skate X.Y.x
highlights Skate X.Y. It's published from Skate's own release tag,
`vX.Y.Z`, so there's no separate tag for it.

## Install

```sh
npm install prismjs prism-skate
```

## Use

In a page, load it after Prism and the languages templates embed:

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

The embedded languages are put in by an `after-tokenize` hook, so they
appear through `Prism.highlight`, `Prism.highlightElement` and
`Prism.highlightAll`, not through a bare `Prism.tokenize`.

## Tokens

The usual Prism names, so any theme colours them: `keyword`, `boolean`,
`string`, `number`, `comment`, `operator`, `punctuation`, `function`,
`class-name`, `builtin`, `property`, `namespace`. More specific names,
each aliased to one of those, let a theme go further:

| Token | Alias | What |
|---|---|---|
| `doc-comment`, `hashbang` | `comment` | `///` and `//!` comments; a `#!` first line |
| `reserved`, `declaration-keyword` | `keyword` | reserved words (`class`, `public`, …); `property` starting a declaration |
| `function-definition` | `function` | the name a function is declared with |
| `method`, `hook` | `function` | `.name(…)`; `@iterate` |
| `type-definition`, `type-variable` | `class-name` | `type Name`; `$Item` |
| `template-string` | | a template; inside it `template-label` (`function`), `template-punctuation` (`string`), `string`, `escape`, `placeholder` (`variable`) and `interpolation` |
| `embedded` | `language-markup`, `language-sql`, `language-regex` | an `html`, `xml`, `sql`, or `regex` template's text |

Types are told from values by capitalisation (`User`, `Élève`), as Skate
code is written, and the built-in types (`string`, `integer`, `s8`,
`Result`, …) are `builtin`. Names may use letters from any script, or
emoji only (`🚀`).

## Limits

Prism matches with regular expressions, which can't count, so a template
is matched with interpolations and braces nested up to five levels deep; deeper
than that, the template is left as plain text rather than ended in the
wrong place. No code in Skate's own corpus nests more than two.

## Development

```sh
npm install
npm test
```

`npm test` runs `test/corpus.mjs`, which highlights every `.sk8` file in
the repository's `corpus/` and `examples/` and fails on anything left
untokenized but names, on a keyword from the lexer's table
(`crates/skate-syntax/src/generated/kinds.rs`) that isn't a keyword, on a
string, template or comment that doesn't end where it should, and on an
`html`, `xml`, `sql`, or `regex` template not highlighted as its language; then
`test/expect.mjs`, hand-written expectations for the hardest cases; then
builds `prism-skate.min.js` and checks it highlights the examples the
same; and last, that `docs/site/prism.js` and the homepage's copy,
`homepage/assets/prism.js`, are what `build-site.mjs` writes. From the repository's root, `make prism` runs it.

The documentation site (`docs/`) highlights its code with this
grammar: it depends on this folder as the Skate package
`@local.prismskate` (`skate.toml`, `skate/index.sk8`), which embeds
`prism-skate.js` as it is here, for the pages of the version `main`
carries. `make release` copies it into the folder of the version it
releases (`docs/X.Y/prism-skate.js`), whose pages load that copy from
then on, so a change here doesn't change how an older version's
examples look; a fix for one is made in its copy, by hand. The
Prism it loads first, `docs/site/prism.js`, is written from the
`prismjs` this folder pins by `make prism-site`, and committed, so the
site builds with no npm.

The homepage (`homepage/`) is pinned to the latest release, so it
serves the grammar frozen into that release's docs folder, as its own
copy, `homepage/assets/prism-skate.js`, beside its copy of Prism; a
test of the repository checks both are the same bytes as the docs'.

## License

MIT: see [LICENSE](LICENSE).
