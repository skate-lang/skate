// The grammar as a second witness over the compiler's feature corpus.
//
// The compiler's parser and this grammar read the same language from two
// independent descriptions of it, so each is a check on the other. The
// cases live in `corpus/features`, where the compiler's own four stages
// read them, and this adds two demands:
//
//   1. every case parses with no ERROR and no MISSING node, except a
//      reject whose expected error is the parser's own (`E01…`);
//   2. every leaf of every case is highlighted by the queries;
//   3. every query file still matches the grammar, Zed's variants
//      included, and every template label in the corpus is injected.
//
// The last two are what keep a new feature from being invisible in an
// editor: add a keyword to the language and, until a query names it, it
// renders as plain text; rename a node and a query that mentions it
// stops matching, silently. Deliberate gaps go in `test/unhighlighted.txt`
// (a leaf kind that should stay plain) and `test/uninjected.txt` (a
// template label with no embedded language), one per line with a reason
// after a `#`. Neither file exists, because nothing is waived.

import { execFileSync } from 'node:child_process';
import { lstatSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const grammar = join(here, '..');
const root = join(grammar, '../..');
const cli = join(grammar, 'node_modules/.bin/tree-sitter');

function cases() {
  const features = join(root, 'corpus/features');
  const found = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir)) {
      const path = join(dir, entry);
      // lstat, not stat: the corpus holds a dangling link on purpose
      // (file_details), which stat would throw on.
      if (lstatSync(path).isDirectory()) walk(path);
      else if (entry === 'index.sk8') found.push(path);
    }
  };
  walk(features);
  return found.sort();
}

/// The CLI, with its output captured rather than inherited: it warns on
/// every call that no parser directories are configured, which is true
/// and irrelevant here, because the grammar being checked is the one in
/// this directory. A real failure comes back on the error's `stderr`.
function run(args) {
  return execFileSync(cli, args, {
    cwd: grammar,
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

const plain = (text) => text.replace(/\u001b\[[0-9;]*m/g, '');

/// Why the CLI refused, with its unconfigured-parser-directories notice
/// and the lines belonging to it dropped.
function reason(error) {
  const lines = plain(String(error.stderr ?? error.message)).split('\n');
  const start = lines.findIndex((line) => /^(Warning|error|Query error)/i.test(line));
  const kept = lines
    .slice(start === -1 ? 0 : start)
    .filter((line) => line.trim() && !/parser directories|tree-sitter init-config|configuration file|language grammars|^Please run/.test(line));
  return kept.slice(0, 3).join(' ').trim() || 'the CLI refused it';
}

/// Every node of a case, anonymous tokens included, as the CST printer
/// gives them: `row:col - row:col  <indent>name`.
function nodes(file) {
  const lines = plain(run(['parse', '-c', file])).split('\n').filter((line) => line.trim());
  let column = null;
  const parsed = [];
  for (const line of lines) {
    const match = /^(\d+):(\d+)\s+-\s+(\d+):(\d+)(\s+)(\S.*)$/.exec(line);
    if (!match) continue;
    const at = line.length - match[6].length;
    column ??= at;
    let rest = match[6];
    const field = /^([a-z_]+):\s+/.exec(rest);
    if (field) rest = rest.slice(field[0].length);
    const name = /^"(.*)"$/.exec(rest)?.[1] ?? rest.split(' ')[0];
    parsed.push({
      depth: (at - column) / 2,
      name,
      field: field?.[1],
      text: /`(.*)`$/.exec(rest)?.[1],
      start: [Number(match[1]), Number(match[2])],
      end: [Number(match[3]), Number(match[4])],
    });
  }
  return parsed;
}

/// The ranges the highlight queries capture.
function captured(queries, file) {
  const out = plain(run(['query', queries, file]));
  const ranges = [];
  for (const line of out.split('\n')) {
    const match = /start: \((\d+), (\d+)\), end: \((\d+), (\d+)\)/.exec(line);
    if (match) {
      ranges.push([
        [Number(match[1]), Number(match[2])],
        [Number(match[3]), Number(match[4])],
      ]);
    }
  }
  return ranges;
}

const before = (a, b) => a[0] < b[0] || (a[0] === b[0] && a[1] <= b[1]);
const within = (node, [start, end]) => before(start, node.start) && before(node.end, end);

/// A node with no children: what the reader actually sees coloured.
function leaves(all) {
  return all.filter((node, i) => !(all[i + 1] && all[i + 1].depth > node.depth));
}

/// The languages the injection queries name, by query file.
function injected(queries) {
  const text = readFileSync(join(grammar, queries), 'utf8');
  return new Set([...text.matchAll(/#eq\? @_label "([^"]+)"/g)].map((m) => m[1]));
}

/// Every query file is run over one case, so a query that no longer
/// matches the grammar is a failure here rather than a surprise in an
/// editor. Zed's variants are checked the same way as the shared ones.
function queryFiles() {
  const found = [];
  const walk = (dir) => {
    for (const entry of readdirSync(join(grammar, dir))) {
      const path = join(dir, entry);
      if (statSync(join(grammar, path)).isDirectory()) walk(path);
      else if (entry.endsWith('.scm')) found.push(path);
    }
  };
  walk('queries');
  return found.sort();
}

function waived(name) {
  const path = join(here, name);
  const names = new Set();
  let text = '';
  try {
    text = readFileSync(path, 'utf8');
  } catch {
    return names;
  }
  for (const line of text.split('\n')) {
    const name = line.split('#')[0].trim();
    if (name) names.add(name);
  }
  return names;
}

const files = cases();
if (files.length === 0) throw new Error('no cases in corpus/features');
const allowed = waived('unhighlighted.txt');
const notInjected = waived('uninjected.txt');
const broken = [];
const uncovered = new Map();
const labels = new Map();
let leafCount = 0;

// A query that doesn't match the grammar any more.
const queries = queryFiles();
const brokenQueries = [];
for (const query of queries) {
  try {
    run(['query', query, files[0], '--quiet']);
  } catch (error) {
    brokenQueries.push(`${query}: ${reason(error)}`);
  }
}

/// A reject case whose expected error is the lexer's or the parser's own
/// (`E00…` or `E01…`) is a syntax error on purpose: `\d{4}` in a `regex`
/// template, or a hidden direction control in code, which the compiler
/// refuses with a fix. No grammar can parse it cleanly, and what an
/// editor shows inside an ERROR node isn't a highlighting gap. Every
/// other case, rejects included, still has to parse.
function syntaxReject(file) {
  return /^\/\/ expect: error E0[01]\d\d\b/m.test(readFileSync(file, 'utf8'));
}

for (const file of files) {
  if (syntaxReject(file)) continue;
  const short = relative(root, file);
  const all = nodes(file);
  for (const node of all) {
    if (node.name === 'ERROR' || node.name === 'MISSING') {
      broken.push(`${short}: ${node.name} at ${node.start.join(':')}`);
    }
  }
  for (const node of all) {
    if (node.field === 'label' && node.text) {
      if (!labels.has(node.text)) labels.set(node.text, `${short}:${node.start[0] + 1}`);
    }
  }
  const ranges = captured(join('queries', 'highlights.scm'), file);
  for (const leaf of leaves(all)) {
    leafCount += 1;
    if (allowed.has(leaf.name)) continue;
    if (!ranges.some((range) => within(leaf, range))) {
      if (!uncovered.has(leaf.name)) uncovered.set(leaf.name, []);
      uncovered.get(leaf.name).push(`${short}:${leaf.start[0] + 1}:${leaf.start[1] + 1}`);
    }
  }
}

// A template label with no injection and no reason recorded: the
// embedded language would be plain text in every editor.
const injections = new Map(
  queries
    .filter((query) => query.endsWith('injections.scm'))
    .map((query) => [query, injected(query)]),
);
const missing = [];
for (const [label, where] of labels) {
  if (notInjected.has(label)) continue;
  for (const [query, languages] of injections) {
    if (!languages.has(label)) missing.push(`${label} (${where}) isn't in ${query}`);
  }
}

console.log(
  `${files.length} cases, ${leafCount} leaves, ${queries.length} query files, ` +
    `${labels.size} template labels`,
);
if (brokenQueries.length) {
  console.log(`\n${brokenQueries.length} query files don't match the grammar:`);
  for (const line of brokenQueries) console.log(`  ${line}`);
}
if (missing.length) {
  console.log(`\n${missing.length} template labels nothing injects:`);
  for (const line of missing) console.log(`  ${line}`);
}
if (broken.length) {
  console.log(`\nthe grammar couldn't parse ${broken.length}:`);
  for (const line of broken.slice(0, 40)) console.log(`  ${line}`);
}
if (uncovered.size) {
  console.log(`\n${uncovered.size} kinds of leaf no highlight query reaches:`);
  for (const [name, where] of [...uncovered].sort((a, b) => b[1].length - a[1].length)) {
    console.log(`  ${JSON.stringify(name)} (${where.length}) e.g. ${where[0]}`);
  }
}
if (broken.length || uncovered.size || brokenQueries.length || missing.length) {
  process.exit(1);
}
console.log(
  'every case parses, every leaf is highlighted, every query matches the grammar',
);
