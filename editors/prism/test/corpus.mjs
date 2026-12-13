// The grammar over every Skate file in the repository: the compiler's
// corpus and the examples, the code the language is defined by.
//
// Prism leaves a plain name as text, untokenized, so the demand is on
// everything else. In Skate code (the file, and every
// interpolation in a template),
//
//   1. the text left untokenized is whitespace and names, nothing more:
//      a stray quote, backtick, digit, operator or bracket there is code
//      the grammar missed;
//   2. a keyword or reserved word, from the lexer's own table, is never
//      left as text, and is a `keyword` (`true` and `false` a `boolean`)
//      unless it's a name reached through `.` or a key before `:`
//      (`routes.match`, `{ class: 'card' }`), which the lexer lexes as a
//      keyword and the parser takes as a name; a `keyword` token is a
//      word from that table, or `property`, `getter` or `setter`, which
//      are keywords only where a declaration starts;
//   3. a string is one token from its quote to the same quote, on one
//      line, and a template one token from its label or backtick to its
//      closing backtick;
//   4. a comment starts with `//` (a hashbang with `#!`, as the file's
//      first line);
//   5. a template labelled `html`, `xml`, `sql`, or `regex` is tokenized
//      as that language, with every interpolation, placeholder, and
//      escape put back;
//   6. the tokens spell the file exactly.
//
// A file that the lexer or parser refuses on purpose is skipped: the
// parser's error corpus, `corpus/err`, and a reject case whose expected
// error is the lexer's or the parser's (`E00…`, `E01…`), as the
// tree-sitter check skips them.

import { lstatSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

import { kind, text, tokenize } from './prism.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '../../..');

/// The lexer's keywords and reserved words, from the table its token
/// kinds are generated from.
function lexerWords() {
  const source = readFileSync(join(root, 'crates/skate-syntax/src/generated/kinds.rs'), 'utf8');
  const block = (name) => {
    const body = new RegExp(`\\n    ${name} \\{\\n([\\s\\S]*?)\\n    \\}`).exec(source);
    if (!body) throw new Error(`no \`${name}\` block in kinds.rs`);
    return [...body[1].matchAll(/=> "([^"]+)"/g)].map((m) => m[1]);
  };
  return { keywords: block('keywords'), reserved: block('reserved') };
}

const { keywords, reserved } = lexerWords();
const lexed = new Set([...keywords, ...reserved]);
const contextual = new Set(['property', 'getter', 'setter']);
const NAME = /^(?:[\p{L}\p{Nl}_][\p{L}\p{Nl}\p{Mn}\p{Mc}\p{Nd}\p{Pc}]*|[\p{Extended_Pictographic}\p{Regional_Indicator}][\p{Extended_Pictographic}\p{Regional_Indicator}\p{Emoji_Modifier}\p{Cf}️]*)$/u;
const EMBEDDED = new Set(['html', 'xml', 'sql', 'regex']);

function files() {
  const found = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir)) {
      if (entry === 'node_modules' || entry === 'target') continue;
      const path = join(dir, entry);
      // lstat, not stat: the corpus holds a dangling link on purpose
      // (file_details), which stat would throw on.
      if (lstatSync(path).isDirectory()) walk(path);
      else if (entry.endsWith('.sk8')) found.push(path);
    }
  };
  walk(join(root, 'corpus'));
  walk(join(root, 'examples'));
  return found.sort();
}

function skipped(path, code) {
  return relative(root, path).startsWith('corpus/err/') || /^\/\/ expect: error E0[01]\d\d\b/m.test(code);
}

const types = (token) => new Set([token.type, ...[].concat(token.alias ?? [])]);

/// Every problem with the tokens of `code`, as `line:column: message`.
function check(code) {
  const problems = [];
  const where = (offset) => {
    const before = code.slice(0, offset);
    const line = before.split('\n').length;
    const column = [...before.slice(before.lastIndexOf('\n') + 1)].length + 1;
    return `${line}:${column}`;
  };
  const say = (offset, message) => problems.push(`${where(offset)}: ${message}`);

  // Skate code: the file, or an interpolation's inside.
  function skate(tokens, offset) {
    for (const token of tokens) {
      const length = text(token).length;
      if (typeof token === 'string') plain(token, offset);
      else visit(token, offset);
      offset += length;
    }
  }

  function plain(piece, offset) {
    for (const match of piece.matchAll(/\S+/g)) {
      const word = match[0];
      const at = offset + match.index;
      if (lexed.has(word)) say(at, `the keyword \`${word}\` is left as text`);
      else if (!NAME.test(word)) say(at, `\`${word}\` is left untokenized`);
    }
  }

  function visit(token, offset) {
    const content = text(token);
    const is = types(token);
    const leaf = typeof token.content === 'string';
    if (leaf && lexed.has(content) && !is.has('keyword') && !is.has('boolean')) {
      const member = is.has('property') || is.has('method') || is.has('function-definition');
      if (!member) say(offset, `the keyword \`${content}\` is a \`${kind(token)}\`, not a keyword`);
    }
    if (is.has('boolean') && !['true', 'false'].includes(content)) {
      say(offset, `\`${content}\` is a boolean`);
    }
    if (token.type === 'keyword' || is.has('keyword')) {
      if (!lexed.has(content) && !contextual.has(content)) {
        say(offset, `\`${content}\` is a keyword, but the lexer has no such word`);
      }
    }
    if (token.type === 'string') {
      const quote = content[0];
      if (!(quote === "'" || quote === '"') || content.length < 2 || content.at(-1) !== quote || content.includes('\n')) {
        say(offset, `the string ${JSON.stringify(content.slice(0, 40))} isn't closed on its line`);
      }
    }
    if (is.has('comment')) {
      const hashbang = token.type === 'hashbang' && offset === 0 && content.startsWith('#!');
      if (!content.startsWith('//') && !hashbang) say(offset, `the comment ${JSON.stringify(content.slice(0, 40))} doesn't start with //`);
    }
    // Only a template, an interpolation's code and a member's declaration
    // hold Skate tokens of their own; a string's or a namespace's insides
    // are its own.
    if (token.type === 'template-string') template(token, offset);
    else if (token.type === 'member-definition' || token.type === 'interpolation-content') {
      skate([].concat(token.content), offset);
    }
  }

  function template(token, offset) {
    const parts = token.content;
    const content = text(token);
    const ticks = parts.filter((part) => typeof part !== 'string' && part.type === 'template-punctuation');
    if (ticks.length !== 2 || !content.endsWith('`')) {
      say(offset, 'a template doesn\'t end at its closing backtick');
    }
    const label = typeof parts[0] !== 'string' && parts[0].type === 'template-label' ? text(parts[0]) : null;
    const embedded = parts.some((part) => typeof part !== 'string' && part.type === 'embedded');
    if (EMBEDDED.has(label) && !embedded) say(offset, `the \`${label}\` template isn't tokenized as its language`);
    if (!EMBEDDED.has(label) && embedded) say(offset, `the \`${label}\` template is tokenized as another language`);
    let at = offset;
    for (const part of parts) {
      if (typeof part !== 'string') {
        if (part.type === 'interpolation') checkInterpolation(part, at);
        else if (part.type === 'embedded') checkEmbeddedInterpolations(part.content, at);
      }
      at += text(part).length;
    }
  }

  function checkInterpolation(token, offset) {
    const content = text(token);
    if (!content.startsWith('{') || !content.endsWith('}')) say(offset, `the interpolation ${JSON.stringify(content.slice(0, 40))} isn't braced`);
    const parts = [].concat(token.content);
    let at = offset;
    for (const part of parts) {
      if (typeof part !== 'string' && part.type === 'interpolation-punctuation') {
        at += text(part).length;
        continue;
      }
      skate([part], at);
      at += text(part).length;
    }
  }

  // Another language's tokens: a Skate interpolation may be anywhere
  // among them. A JavaScript template's `${…}` is JavaScript's own.
  function checkEmbeddedInterpolations(tokens, offset) {
    for (const token of [].concat(tokens)) {
      const content = text(token);
      if (typeof token === 'string') {
        if (/___SKATE/.test(token)) say(offset, 'an interpolation was left as its marker');
      } else if (token.type === 'interpolation' && content.startsWith('{')) {
        checkInterpolation(token, offset);
      } else if (token.type === 'placeholder' || token.type === 'escape') {
        // Skate's own, put back whole.
      } else {
        checkEmbeddedInterpolations(token.content, offset);
      }
      offset += content.length;
    }
  }

  const tokens = tokenize(code);
  if (text(tokens) !== code) problems.push('1:1: the tokens don\'t spell the file');
  skate(tokens, 0);
  return problems;
}

// The grammar's words are the lexer's: each, alone, is a keyword (or a
// boolean), and nothing else is.
const wordProblems = [];
for (const word of lexed) {
  const [token] = tokenize(word);
  const expected = word === 'true' || word === 'false' ? 'boolean' : 'keyword';
  if (typeof token === 'string' || !types(token).has(expected) || text(token) !== word) {
    wordProblems.push(`\`${word}\` is ${typeof token === 'string' ? 'text' : `a ${kind(token)}`}, not a ${expected}`);
  }
}

const all = files();
let checked = 0;
let skippedCount = 0;
const failures = [];
for (const path of all) {
  const code = readFileSync(path, 'utf8');
  if (skipped(path, code)) {
    skippedCount += 1;
    continue;
  }
  checked += 1;
  for (const problem of check(code)) failures.push(`${relative(root, path)}:${problem}`);
}

console.log(
  `${checked} files checked, ${skippedCount} syntax-error cases skipped, ` +
    `${keywords.length} keywords and ${reserved.length} reserved words from the lexer`,
);
if (wordProblems.length) {
  console.log(`\n${wordProblems.length} of the lexer's words aren't keywords here:`);
  for (const line of wordProblems) console.log(`  ${line}`);
}
if (failures.length) {
  console.log(`\n${failures.length} problems:`);
  for (const line of failures.slice(0, 60)) console.log(`  ${line}`);
  if (failures.length > 60) console.log(`  … and ${failures.length - 60} more`);
}
if (wordProblems.length || failures.length) process.exit(1);
console.log('every file tokenizes cleanly');
