// Writes `docs/site/prism.js`, the Prism the documentation site serves:
// Prism's core and the languages its pages' code blocks are marked with,
// or that Skate's templates embed, from the `prismjs` this folder pins.
// The Skate grammar isn't in it: the site embeds `prism-skate.js` from
// this folder and serves it beside this file.
//
//   node build-site.mjs           writes the file (`make prism-site`)
//   node build-site.mjs --check   fails if writing it would change it,
//                                 run by `npm test`
//
// The file is committed, so building the site needs no npm.

import { readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const target = join(here, '../../docs/site/prism.js');

// In load order: each needs the ones before it (`javascript` extends
// `clike`; `markup` highlights `<style>` and `<script>` with `css` and
// `javascript` once they're loaded). Prism's own aliases cover the
// fences the docs use under other names: `sh` is `bash`, `js` is
// `javascript`, `html` is `markup`, `text` is plain.
const components = [
  'core', 'markup', 'css', 'clike', 'javascript', 'bash', 'json', 'sql', 'regex', 'toml',
];

const prism = dirname(require.resolve('prismjs/package.json'));
const { version } = JSON.parse(readFileSync(join(prism, 'package.json'), 'utf8'));
const licence = readFileSync(join(prism, 'LICENSE'), 'utf8').trimEnd();

const header = [
  `PrismJS ${version}, https://prismjs.com/: ${components.join(', ')}.`,
  'Written by editors/prism/build-site.mjs from the minified components;',
  'regenerate it with `make prism-site` rather than editing it.',
  '',
  ...licence.split('\n'),
];
const text = [
  '/*',
  ...header.map((line) => (line ? ` * ${line}` : ' *')),
  ' */',
  ...components.map((name) =>
    readFileSync(join(prism, 'components', `prism-${name}.min.js`), 'utf8').trimEnd(),
  ),
  '',
].join('\n');

if (process.argv.includes('--check')) {
  let written = null;
  try {
    written = readFileSync(target, 'utf8');
  } catch {}
  if (written !== text) {
    console.error(
      'docs/site/prism.js differs from what build-site.mjs writes: run `make prism-site` and commit it.',
    );
    process.exit(1);
  }
} else {
  writeFileSync(target, text);
}
