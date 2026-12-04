// The minified build, loaded as a page loads it: plain scripts, Prism
// first, with no `require` in sight. It must highlight every example
// exactly as the source loaded through `require` does.

import { readFileSync, readdirSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';

import { Prism } from './prism.mjs';

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '../../..');

const page = vm.createContext({});
const scripts = [
  require.resolve('prismjs/components/prism-core.js'),
  ...['markup', 'css', 'clike', 'javascript', 'sql', 'regex'].map((name) =>
    require.resolve(`prismjs/components/prism-${name}.js`),
  ),
  join(here, '../prism-skate.min.js'),
];
for (const script of scripts) vm.runInContext(readFileSync(script, 'utf8'), page, { filename: script });
const browser = vm.runInContext('Prism', page);
if (browser.languages.sk8 !== browser.languages.skate) throw new Error('the minified build has no `sk8` alias');

const files = [];
const walk = (dir) => {
  for (const entry of readdirSync(dir)) {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) walk(path);
    else if (entry.endsWith('.sk8')) files.push(path);
  }
};
walk(join(root, 'examples'));

let differ = 0;
for (const file of files) {
  const code = readFileSync(file, 'utf8');
  const expected = Prism.highlight(code, Prism.languages.skate, 'skate');
  const actual = browser.highlight(code, browser.languages.sk8, 'sk8');
  if (actual !== expected) {
    differ += 1;
    console.log(`✗ ${file}: the minified build highlights it differently`);
  }
}
console.log(`${files.length - differ} of ${files.length} examples highlight the same from the minified build`);

// With no markup loaded, an `html` template is a text template: its
// interpolations are still Skate, and nothing claims to be markup.
const bare = vm.createContext({});
for (const script of [scripts[0], scripts.at(-1)]) vm.runInContext(readFileSync(script, 'utf8'), bare);
const alone = vm.runInContext('Prism', bare);
const html = alone.highlight('html`<p>{user.name}</p>`', alone.languages.skate, 'skate');
const fallback = html.includes('class="token interpolation"') && !html.includes('language-markup');
if (!fallback) console.log(`✗ without markup loaded, an html template is highlighted as:\n${html}`);
else console.log('without markup loaded, an html template is a text template');
if (differ || !fallback) process.exit(1);
