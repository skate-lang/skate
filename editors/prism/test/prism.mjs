// Prism with the grammar loaded, as a page would have it: the languages
// a Skate template embeds first, then `prism-skate.js`.

import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
export const Prism = require('prismjs');
require('prismjs/components/')(['markup', 'css', 'javascript', 'sql', 'regex']);
require('../prism-skate.js');

/// The tokens of `code`, with the hooks run as `Prism.highlight` runs
/// them, since the embedded languages are put in by one.
export function tokenize(code, language = 'skate') {
  const env = { code, grammar: Prism.languages[language], language };
  Prism.hooks.run('before-tokenize', env);
  env.tokens = Prism.tokenize(env.code, env.grammar);
  Prism.hooks.run('after-tokenize', env);
  return env.tokens;
}

/// A token's type with its aliases: `function-definition(function)`.
export function kind(token) {
  const aliases = [].concat(token.alias ?? []);
  return aliases.length ? `${token.type}(${aliases.join(',')})` : token.type;
}

/// The text a token or token list covers.
export function text(token) {
  if (typeof token === 'string') return token;
  if (Array.isArray(token)) return token.map(text).join('');
  return text(token.content);
}
