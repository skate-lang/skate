// Hand-written expectations for the constructs a regex grammar finds
// hardest. Each case lists every piece of text that isn't whitespace,
// in order, with the tokens it sits in from the outside in, as
// `type(alias)` joined by ` > `; plain text has none. Written by hand,
// never generated from the grammar's own output.

import assert from 'node:assert/strict';

import { kind, tokenize } from './prism.mjs';

/// `[text, path]` for every leaf of `tokens` that isn't whitespace.
function leaves(tokens, path = []) {
  const out = [];
  for (const token of [].concat(tokens)) {
    if (typeof token === 'string') {
      for (const piece of token.split(/(\s+)/)) {
        if (piece.trim()) out.push([piece, path.join(' > ')]);
      }
    } else {
      out.push(...leaves(token.content, [...path, kind(token)]));
    }
  }
  return out;
}

const T = 'template-string';
const I = 'interpolation';
const IP = 'interpolation-punctuation(punctuation)';
const H = `${I} > interpolation-content`;
const TP = 'template-punctuation(string)';
const L = 'template-label(function)';
const HTML = 'embedded(language-markup)';

const cases = [
  {
    name: 'nested template interpolations, and braces inside an interpolation',
    code: '`a {f(`b {c}`)} {{ d: 1 }.d}`',
    expect: [
      ['`', `${T} > ${TP}`],
      ['a', `${T} > string`],
      ['{', `${T} > ${I} > ${IP}`],
      ['f', `${T} > ${H} > function`],
      ['(', `${T} > ${H} > punctuation`],
      ['`', `${T} > ${H} > ${T} > ${TP}`],
      ['b', `${T} > ${H} > ${T} > string`],
      ['{', `${T} > ${H} > ${T} > ${I} > ${IP}`],
      ['c', `${T} > ${H} > ${T} > ${H}`],
      ['}', `${T} > ${H} > ${T} > ${I} > ${IP}`],
      ['`', `${T} > ${H} > ${T} > ${TP}`],
      [')', `${T} > ${H} > punctuation`],
      ['}', `${T} > ${I} > ${IP}`],
      ['{', `${T} > ${I} > ${IP}`],
      ['{', `${T} > ${H} > punctuation`],
      ['d', `${T} > ${H}`],
      [':', `${T} > ${H} > punctuation`],
      ['1', `${T} > ${H} > number`],
      ['}', `${T} > ${H} > punctuation`],
      ['.', `${T} > ${H} > punctuation`],
      ['d', `${T} > ${H} > property`],
      ['}', `${T} > ${I} > ${IP}`],
      ['`', `${T} > ${TP}`],
    ],
  },
  {
    name: '`//` inside a string, then a real comment',
    code: "constant url = 'http://example.com/\\n'; // the home page",
    expect: [
      ['constant', 'keyword'],
      ['url', ''],
      ['=', 'operator'],
      ["'http://example.com/", 'string'],
      ['\\n', 'string > escape'],
      ["'", 'string'],
      [';', 'punctuation'],
      ['//', 'comment'],
      ['the', 'comment'],
      ['home', 'comment'],
      ['page', 'comment'],
    ],
  },
  {
    name: 'a placeholder, an escape and `//` inside a text template',
    code: 'constant note = `Dear {$name}, see http://x \\{not an interpolation} {count}`;',
    expect: [
      ['constant', 'keyword'],
      ['note', ''],
      ['=', 'operator'],
      ['`', `${T} > ${TP}`],
      ['Dear', `${T} > string`],
      ['{$name}', `${T} > placeholder(variable)`],
      [',', `${T} > string`],
      ['see', `${T} > string`],
      ['http://x', `${T} > string`],
      ['\\{', `${T} > escape`],
      ['not', `${T} > string`],
      ['an', `${T} > string`],
      ['interpolation}', `${T} > string`],
      ['{', `${T} > ${I} > ${IP}`],
      ['count', `${T} > ${H}`],
      ['}', `${T} > ${I} > ${IP}`],
      ['`', `${T} > ${TP}`],
      [';', 'punctuation'],
    ],
  },
  {
    name: 'an HTML template: an interpolation in an attribute, a placeholder, and an embedded <script>',
    code: 'html`<p class="{style}">{$who}</p><script>let n = 1;</script>`',
    expect: [
      ['html', `${T} > ${L}`],
      ['`', `${T} > ${TP}`],
      ['<', `${T} > ${HTML} > tag > tag > punctuation`],
      ['p', `${T} > ${HTML} > tag > tag`],
      ['class', `${T} > ${HTML} > tag > attr-name`],
      ['=', `${T} > ${HTML} > tag > attr-value > punctuation(attr-equals)`],
      ['"', `${T} > ${HTML} > tag > attr-value > punctuation`],
      ['{', `${T} > ${HTML} > tag > attr-value > ${I} > ${IP}`],
      ['style', `${T} > ${HTML} > tag > attr-value > ${H}`],
      ['}', `${T} > ${HTML} > tag > attr-value > ${I} > ${IP}`],
      ['"', `${T} > ${HTML} > tag > attr-value > punctuation`],
      ['>', `${T} > ${HTML} > tag > punctuation`],
      ['{$who}', `${T} > ${HTML} > placeholder(variable)`],
      ['</', `${T} > ${HTML} > tag > tag > punctuation`],
      ['p', `${T} > ${HTML} > tag > tag`],
      ['>', `${T} > ${HTML} > tag > punctuation`],
      ['<', `${T} > ${HTML} > tag > tag > punctuation`],
      ['script', `${T} > ${HTML} > tag > tag`],
      ['>', `${T} > ${HTML} > tag > punctuation`],
      ['let', `${T} > ${HTML} > script > language-javascript > keyword`],
      ['n', `${T} > ${HTML} > script > language-javascript`],
      ['=', `${T} > ${HTML} > script > language-javascript > operator`],
      ['1', `${T} > ${HTML} > script > language-javascript > number`],
      [';', `${T} > ${HTML} > script > language-javascript > punctuation`],
      ['</', `${T} > ${HTML} > tag > tag > punctuation`],
      ['script', `${T} > ${HTML} > tag > tag`],
      ['>', `${T} > ${HTML} > tag > punctuation`],
      ['`', `${T} > ${TP}`],
    ],
  },
  {
    name: 'an XML template: a prefixed name, an interpolation in an attribute, an instruction, a CDATA section, and a placeholder',
    code: 'xml`<m:entry id="{id}"><?pi x?><![CDATA[a]]>{$body}</m:entry>`',
    expect: [
      ['xml', `${T} > ${L}`],
      ['`', `${T} > ${TP}`],
      ['<', `${T} > ${HTML} > tag > tag > punctuation`],
      ['m:', `${T} > ${HTML} > tag > tag > namespace`],
      ['entry', `${T} > ${HTML} > tag > tag`],
      ['id', `${T} > ${HTML} > tag > attr-name`],
      ['=', `${T} > ${HTML} > tag > attr-value > punctuation(attr-equals)`],
      ['"', `${T} > ${HTML} > tag > attr-value > punctuation`],
      ['{', `${T} > ${HTML} > tag > attr-value > ${I} > ${IP}`],
      ['id', `${T} > ${HTML} > tag > attr-value > ${H}`],
      ['}', `${T} > ${HTML} > tag > attr-value > ${I} > ${IP}`],
      ['"', `${T} > ${HTML} > tag > attr-value > punctuation`],
      ['>', `${T} > ${HTML} > tag > punctuation`],
      ['<?pi', `${T} > ${HTML} > prolog`],
      ['x?>', `${T} > ${HTML} > prolog`],
      ['<![CDATA[a]]>', `${T} > ${HTML} > cdata`],
      ['{$body}', `${T} > ${HTML} > placeholder(variable)`],
      ['</', `${T} > ${HTML} > tag > tag > punctuation`],
      ['m:', `${T} > ${HTML} > tag > tag > namespace`],
      ['entry', `${T} > ${HTML} > tag > tag`],
      ['>', `${T} > ${HTML} > tag > punctuation`],
      ['`', `${T} > ${TP}`],
    ],
  },
  {
    // Prism's SQL takes `"…"` for a string, which is where the
    // interpolation goes.
    name: 'an SQL template with an interpolation inside a quoted identifier',
    code: 'sql `SELECT "{column}" FROM t WHERE id = {id}`',
    expect: [
      ['sql', `${T} > ${L}`],
      ['`', `${T} > ${TP}`],
      ['SELECT', `${T} > embedded(language-sql) > keyword`],
      ['"', `${T} > embedded(language-sql) > string`],
      ['{', `${T} > embedded(language-sql) > string > ${I} > ${IP}`],
      ['column', `${T} > embedded(language-sql) > string > ${H}`],
      ['}', `${T} > embedded(language-sql) > string > ${I} > ${IP}`],
      ['"', `${T} > embedded(language-sql) > string`],
      ['FROM', `${T} > embedded(language-sql) > keyword`],
      ['t', `${T} > embedded(language-sql)`],
      ['WHERE', `${T} > embedded(language-sql) > keyword`],
      ['id', `${T} > embedded(language-sql)`],
      ['=', `${T} > embedded(language-sql) > operator`],
      ['{', `${T} > embedded(language-sql) > ${I} > ${IP}`],
      ['id', `${T} > embedded(language-sql) > ${H}`],
      ['}', `${T} > embedded(language-sql) > ${I} > ${IP}`],
      ['`', `${T} > ${TP}`],
    ],
  },
  {
    name: 'emoji and Unicode names, and a keyword inside a longer name',
    code: 'constant 🚀 = (👍🏽: integer, éfor: Élève): integer => café(👍🏽);',
    expect: [
      ['constant', 'keyword'],
      ['🚀', 'function-definition(function)'],
      ['=', 'operator'],
      ['(', 'punctuation'],
      ['👍🏽', ''],
      [':', 'punctuation'],
      ['integer', 'builtin'],
      [',', 'punctuation'],
      ['éfor', ''],
      [':', 'punctuation'],
      ['Élève', 'class-name'],
      [')', 'punctuation'],
      [':', 'punctuation'],
      ['integer', 'builtin'],
      ['=>', 'operator'],
      ['café', 'function'],
      ['(', 'punctuation'],
      ['👍🏽', ''],
      [')', 'punctuation'],
      [';', 'punctuation'],
    ],
  },
  {
    name: 'keywords used as names: a member, a key, and the contextual declaration words',
    code: "routes.match(request); { class: 'card' }; property size = (self: Box): integer => 0;",
    expect: [
      ['routes', ''],
      ['.', 'punctuation'],
      ['match', 'method(function)'],
      ['(', 'punctuation'],
      ['request', ''],
      [')', 'punctuation'],
      [';', 'punctuation'],
      ['{', 'punctuation'],
      ['class', 'property'],
      [':', 'punctuation'],
      ["'card'", 'string'],
      ['}', 'punctuation'],
      [';', 'punctuation'],
      ['property', 'declaration-keyword(keyword)'],
      ['size', 'function-definition(function)'],
      ['=', 'operator'],
      ['(', 'punctuation'],
      ['self', ''],
      [':', 'punctuation'],
      ['Box', 'class-name'],
      [')', 'punctuation'],
      [':', 'punctuation'],
      ['integer', 'builtin'],
      ['=>', 'operator'],
      ['0', 'number'],
      [';', 'punctuation'],
    ],
  },
  {
    name: 'a getter, a type variable, a hook, and a reserved word',
    code: 'type Box = { getter label: string, item: $Item, @toString, public: boolean };',
    expect: [
      ['type', 'keyword'],
      ['Box', 'type-definition(class-name)'],
      ['=', 'operator'],
      ['{', 'punctuation'],
      ['getter', 'member-definition > keyword'],
      ['label', 'member-definition > property'],
      [':', 'punctuation'],
      ['string', 'builtin'],
      [',', 'punctuation'],
      ['item', ''],
      [':', 'punctuation'],
      ['$Item', 'type-variable(class-name)'],
      [',', 'punctuation'],
      ['@toString', 'hook(function)'],
      [',', 'punctuation'],
      ['public', 'property'],
      [':', 'punctuation'],
      ['boolean', 'builtin'],
      ['}', 'punctuation'],
      [';', 'punctuation'],
    ],
  },
  {
    name: 'an import path, numbers, and doc comments',
    code: '//! The file.\nimport @skate.html [html];\n/// A count.\nconstant n = 0x1f + 1_000 + 3.25 + 0b101 + 0o17;',
    expect: [
      ['//!', 'doc-comment(comment)'],
      ['The', 'doc-comment(comment)'],
      ['file.', 'doc-comment(comment)'],
      ['import', 'keyword'],
      ['@skate', 'namespace'],
      ['.', 'namespace > punctuation'],
      ['html', 'namespace'],
      ['[', 'punctuation'],
      ['html', ''],
      [']', 'punctuation'],
      [';', 'punctuation'],
      ['///', 'doc-comment(comment)'],
      ['A', 'doc-comment(comment)'],
      ['count.', 'doc-comment(comment)'],
      ['constant', 'keyword'],
      ['n', ''],
      ['=', 'operator'],
      ['0x1f', 'number'],
      ['+', 'operator'],
      ['1_000', 'number'],
      ['+', 'operator'],
      ['3.25', 'number'],
      ['+', 'operator'],
      ['0b101', 'number'],
      ['+', 'operator'],
      ['0o17', 'number'],
      [';', 'punctuation'],
    ],
  },
  {
    name: 'a keyword before a template is not its label',
    code: 'return `done`;',
    expect: [
      ['return', 'keyword'],
      ['`', `${T} > ${TP}`],
      ['done', `${T} > string`],
      ['`', `${T} > ${TP}`],
      [';', 'punctuation'],
    ],
  },
];

let failed = 0;
for (const { name, code, expect } of cases) {
  try {
    assert.deepEqual(leaves(tokenize(code)), expect);
  } catch (error) {
    failed += 1;
    console.log(`✗ ${name}\n${error.message}\n`);
  }
}

// A template left open, with interpolations and braces enough to make a
// careless pattern backtrack for ever, is given up on quickly.
const open = 'constant t = `' + '{a {b} '.repeat(40) + '\n'.repeat(5);
const started = performance.now();
tokenize(open.repeat(20));
const took = performance.now() - started;
if (took > 2000) {
  failed += 1;
  console.log(`✗ an unclosed template took ${took.toFixed(0)}ms to give up on`);
}

console.log(`${cases.length - failed} of ${cases.length} expectation cases pass, plus the unclosed-template timing`);
if (failed) process.exit(1);
