// Slice 3's engines: the Text Lab's transforms, the terminal, themes, and the
// environment mask.
//
// The Text Lab is held the way its registry promises: every transform in the
// catalogue is run on a sample, so one that was listed and never wired cannot
// pass by being listed. The transforms with an inverse are run there and back.
// The terminal is run against a scratch folder, because its whole point is a
// confinement — a folder it may not leave — and a confinement is only worth
// what a test that pushes on it is worth.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { textlabCatalog, getTextlabOp, applyTextlabOp, runTextlabPipeline, generateFromPattern, MORSE } from '../server/lib/textlab.mjs';
import { Terminal, parseCd } from '../server/lib/terminal.mjs';
import { THEME_VARS, BUILTIN_THEMES, parseThemeCss, varsToCss } from '../server/lib/themes.mjs';
import { isSensitiveKey, maskEnv } from '../server/lib/env.mjs';
import { sandbox } from './helpers.mjs';

/** A seeded stand-in for Math.random, so a shuffle can be checked exactly. */
function seeded(seed = 42) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

const SAMPLE = 'the quick brown fox\njumps over the lazy dog\nthe dog was not amused';

// -------------------------------------------------------------- the registry
test('the catalogue is complete: groups, names, and a parameter list per transform', () => {
  const cat = textlabCatalog();
  assert.ok(cat.length >= 60, `expected at least 60 transforms, got ${cat.length}`);
  const ids = new Set();
  for (const entry of cat) {
    assert.ok(!ids.has(entry.id), `duplicate id ${entry.id}`);
    ids.add(entry.id);
    assert.ok(entry.group && entry.name && entry.blurb, `${entry.id} is missing its words`);
    for (const p of entry.params) {
      assert.ok(['text', 'number', 'select', 'longtext'].includes(p.type), `${entry.id}.${p.key} has type ${p.type}`);
      assert.ok(p.def !== undefined, `${entry.id}.${p.key} has no default`);
      if (p.type === 'select') assert.ok(p.options.includes(p.def), `${entry.id}.${p.key} defaults to a value it does not offer`);
    }
  }
  for (const group of ['Split & join', 'Sort & order', 'Pad, trim & align', 'Slice', 'Case', 'Escape & encode', 'Cleanup & extract', 'Analysis', 'Novelty & generators']) {
    assert.ok(cat.some((e) => e.group === group), `no transform in ${group}`);
  }
});

test('every transform in the registry runs on a sample and returns text', () => {
  for (const entry of textlabCatalog()) {
    const out = applyTextlabOp(entry.id, entry.sample ?? SAMPLE, {}, { random: seeded() });
    assert.equal(typeof out, 'string', `${entry.id} did not return text`);
  }
});

test('an unknown transform is refused by name', () => {
  assert.throws(() => applyTextlabOp('no-such-thing', 'x'), /no transform called no-such-thing/);
  assert.equal(getTextlabOp('no-such-thing'), null);
});

// ------------------------------------------------------------- split & order
test('split and join are inverse, and split by length keeps every character', () => {
  const split = applyTextlabOp('split-delimiter', 'a,b,c', { delimiter: ',' });
  assert.equal(split, 'a\nb\nc');
  assert.equal(applyTextlabOp('join-lines', split, { delimiter: ',' }), 'a,b,c');
  const pieces = applyTextlabOp('split-length', 'abcdefghij', { length: 4 });
  assert.equal(pieces, 'abcd\nefgh\nij');
  assert.equal(pieces.replace(/\n/g, ''), 'abcdefghij');
  assert.equal(applyTextlabOp('split-pieces', 'abcdefghij', { pieces: 2 }), 'abcde\nfghij');
});

test('sorting: alphabetical, natural, by date, and duplicates', () => {
  assert.equal(applyTextlabOp('sort-alpha', 'pear\nApple\nbanana'), 'Apple\nbanana\npear');
  assert.equal(applyTextlabOp('sort-natural', 'file10\nfile2\nfile1'), 'file1\nfile2\nfile10');
  assert.equal(applyTextlabOp('sort-date', '2026-03-01\nnot a date\n2025-01-15'), '2025-01-15\n2026-03-01\nnot a date');
  assert.equal(applyTextlabOp('dedupe-lines', 'a\nb\na\nc\nb'), 'a\nb\nc');
  assert.equal(applyTextlabOp('dedupe-lines', 'a\nb\na', { keep: 'Last occurrence' }), 'b\na');
  assert.equal(applyTextlabOp('reverse-lines', 'one\ntwo\nthree'), 'three\ntwo\none');
  assert.equal(applyTextlabOp('reverse-words', 'the quick fox'), 'fox quick the');
  assert.equal(applyTextlabOp('reverse-chars', 'abc'), 'cba');
});

test('a shuffle with a seeded random keeps every line and can be repeated', () => {
  const a = applyTextlabOp('shuffle-lines', SAMPLE, {}, { random: seeded(7) });
  const b = applyTextlabOp('shuffle-lines', SAMPLE, {}, { random: seeded(7) });
  assert.equal(a, b);
  assert.deepEqual(a.split('\n').sort(), SAMPLE.split('\n').sort());
});

test('columns swap and transpose', () => {
  assert.equal(applyTextlabOp('swap-columns', 'a,1\nb,2', { first: 1, second: 2, delimiter: ',' }), '1,a\n2,b');
  assert.equal(applyTextlabOp('transpose', 'a,b\nc,d', { delimiter: ',' }), 'a,c\nb,d');
  assert.equal(applyTextlabOp('transpose', 'a,b,c\nd', { delimiter: ',' }), 'a,d\nb,\nc,');
});

// ------------------------------------------------------------ trim and slice
test('trim, pad and align measure the longest line', () => {
  assert.equal(applyTextlabOp('trim', '  a  \n b '), 'a\nb');
  assert.equal(applyTextlabOp('strip-empty-lines', 'a\n\n  \nb'), 'a\nb');
  assert.equal(applyTextlabOp('strip-all-whitespace', 'a b\nc\td'), 'abcd');
  assert.equal(applyTextlabOp('pad-left', 'ab', { width: 5, with: '0' }), '000ab');
  assert.equal(applyTextlabOp('align-right', 'a\nabc'), '  a\nabc');
  assert.equal(applyTextlabOp('align-center', 'a\nabc'), ' a \nabc');
  assert.equal(applyTextlabOp('indent', 'a\n\nb', { with: '> ' }), '> a\n\n> b');
  assert.equal(applyTextlabOp('unindent', '  a\n    b', { spaces: 2 }), 'a\n  b');
  const justified = applyTextlabOp('justify', 'one two three four five six seven', { width: 12 });
  for (const line of justified.split('\n').slice(0, -1)) assert.equal(line.length, 12, `line not justified: "${line}"`);
});

test('slicing counts characters and lines as it says', () => {
  assert.equal(applyTextlabOp('cut-length', 'abcdef', { length: 3 }), 'abc');
  assert.equal(applyTextlabOp('extract-slice', 'abcdef', { start: 1, end: 4 }), 'bcd');
  assert.equal(applyTextlabOp('head-lines', 'a\nb\nc', { count: 2 }), 'a\nb');
  assert.equal(applyTextlabOp('tail-lines', 'a\nb\nc', { count: 2 }), 'b\nc');
  assert.equal(applyTextlabOp('truncate-start', 'abcdef', { count: 2 }), 'cdef');
  assert.equal(applyTextlabOp('truncate-end', 'abcdef', { count: 2 }), 'abcd');
});

// --------------------------------------------------------------------- case
test('case transforms', () => {
  assert.equal(applyTextlabOp('case-title', 'the QUICK fox'), 'The Quick Fox');
  assert.equal(applyTextlabOp('case-invert', 'AbC'), 'aBc');
  assert.equal(applyTextlabOp('case-alternating', 'abcdef'), 'aBcDeF');
  const rnd = applyTextlabOp('case-random', 'abcdefgh', {}, { random: seeded(3) });
  assert.equal(rnd.toLowerCase(), 'abcdefgh');
});

// ------------------------------------------------------------- escape & code
test('morse goes there and back', () => {
  const coded = applyTextlabOp('morse-encode', 'SOS 123');
  assert.equal(coded, '... --- ... / .---- ..--- ...--');
  assert.equal(applyTextlabOp('morse-decode', coded), 'sos 123');
  assert.equal(MORSE.A, '.-');
  assert.throws(() => applyTextlabOp('morse-decode', '........'), /not Morse code/);
});

test('rot13 and rot47 undo themselves', () => {
  const text = 'Hello, World! 123 ~';
  assert.equal(applyTextlabOp('rot13', applyTextlabOp('rot13', text)), text);
  assert.equal(applyTextlabOp('rot47', applyTextlabOp('rot47', text)), text);
  assert.equal(applyTextlabOp('rot13', 'Hello'), 'Uryyb');
});

test('url, html and slash escapes go there and back', () => {
  assert.equal(applyTextlabOp('url-decode', applyTextlabOp('url-encode', 'a b&c=d')), 'a b&c=d');
  assert.throws(() => applyTextlabOp('url-decode', '%zz'), /does not decode/);
  const html = applyTextlabOp('html-encode', '<a & "b">');
  assert.equal(html, '&lt;a &amp; &quot;b&quot;&gt;');
  assert.equal(applyTextlabOp('html-decode', html), '<a & "b">');
  assert.equal(applyTextlabOp('html-strip-tags', '<p>one <b>two</b></p>'), 'one two');
  assert.equal(applyTextlabOp('slash-unescape', applyTextlabOp('slash-escape', 'a\nb\t"c"')), 'a\nb\t"c"');
});

test('unicode code points go there and back, accents come off', () => {
  assert.equal(applyTextlabOp('unicode-encode', 'Aé', { style: '\\u escapes' }), '\\u0041\\u00E9');
  assert.equal(applyTextlabOp('unicode-decode', '\\u0041\\u00E9'), 'Aé');
  assert.equal(applyTextlabOp('unicode-decode', 'U+0041, U+00E9'), 'A, é'); // the text between escapes is left as it is
  assert.equal(applyTextlabOp('remove-diacritics', 'café ü'), 'cafe u');
  assert.equal(applyTextlabOp('remove-punctuation', 'one, two! three?'), 'one two three');
});

// ---------------------------------------------------------- cleanup & extract
test('grep, find and replace, and extraction', () => {
  assert.equal(applyTextlabOp('grep-lines', 'alpha\nbeta\nalphabet', { pattern: 'alpha', mode: 'Plain text', keep: 'Matches' }), 'alpha\nalphabet');
  assert.equal(applyTextlabOp('grep-lines', 'a1\nbb\nc2', { pattern: '\\d', mode: 'Regular expression', keep: 'Non-matches' }), 'bb');
  assert.equal(applyTextlabOp('find-replace', 'a-b-a', { find: 'a', replace: 'x', mode: 'Plain text' }), 'x-b-x');
  assert.equal(applyTextlabOp('find-replace', 'a1b22', { find: '\\d+', replace: '#', mode: 'Regular expression' }), 'a#b#');
  assert.throws(() => applyTextlabOp('find-replace', 'x', { find: '(', replace: '', mode: 'Regular expression' }), /does not parse/);
  assert.equal(applyTextlabOp('extract-regex', 'a1 b22 c333', { pattern: '\\d+' }), '1\n22\n333');
  assert.equal(applyTextlabOp('extract-emails', 'write to a@b.co or c.d@e-f.org please'), 'a@b.co\nc.d@e-f.org');
  assert.equal(applyTextlabOp('extract-urls', 'see https://x.example/a and www.y.example'), 'https://x.example/a\nwww.y.example');
  assert.equal(applyTextlabOp('extract-numbers', 'a -3 b 4.5 c'), '-3\n4.5');
});

// ------------------------------------------------------------------ analysis
test('counts, frequency, n-grams, palindrome and entropy answer about the text', () => {
  const counts = applyTextlabOp('counts', 'one two two\n\nthree three three');
  assert.match(counts, /words: 6/);
  assert.match(counts, /paragraphs: 2/);
  assert.match(counts, /reading time/);
  assert.equal(applyTextlabOp('word-frequency', 'b a b c a b', { limit: 2 }), 'b — 3\na — 2');
  assert.equal(applyTextlabOp('ngrams', 'a b a b a', { n: '2', limit: 1 }), 'a b — 2');
  assert.equal(applyTextlabOp('ngrams', 'a b a', { n: '1', limit: 2 }), 'a — 2\nb — 1');
  const pal = applyTextlabOp('palindrome', 'level madam test');
  assert.match(pal, /words that are: level, madam/);
  assert.match(applyTextlabOp('palindrome', 'Never odd or even'), /the whole text: a palindrome/);
  const ent = applyTextlabOp('entropy', 'aaaa');
  assert.match(ent, /entropy: 0\.000 bits/);
  assert.match(applyTextlabOp('entropy', 'ab'), /entropy: 1\.000 bits/);
});

test('diff marks what only one side holds', () => {
  const out = applyTextlabOp('diff', 'a\nb\nc', { other: 'a\nx\nc\nd' });
  const ls = out.split('\n');
  assert.match(ls[0], /2 line\(s\) only in the other text, 1 only in this one, 2 in both/);
  assert.ok(ls.includes('- b') && ls.includes('+ x') && ls.includes('+ d') && ls.includes('  a'));
});

// ------------------------------------------------------------------ pipeline
test('a pipeline runs its steps in order, each on the last one\u2019s output', () => {
  const r = runTextlabPipeline('b, a\nb, a', [
    { id: 'split-delimiter', params: { delimiter: ', ' } },
    { id: 'dedupe-lines' },
    { id: 'sort-alpha' },
    { id: 'case-upper' },
  ]);
  assert.equal(r.ok, true);
  assert.equal(r.text, 'A\nB');
  assert.equal(r.steps, 4);
});

test('a pipeline stops at the step that fails and names it', () => {
  const r = runTextlabPipeline('abc', [
    { id: 'case-upper' },
    { id: 'find-replace', params: { find: '(', replace: '', mode: 'Regular expression' } },
    { id: 'case-lower' },
  ]);
  assert.equal(r.ok, false);
  assert.equal(r.step, 1);
  assert.equal(r.done, 1);
  assert.match(r.error, /does not parse/);
  assert.equal(r.text, 'ABC');
});

// --------------------------------------------------------------- generators
test('the pattern generator makes text the pattern would match', () => {
  const pin = generateFromPattern('\\d{4}', seeded(1));
  assert.match(pin, /^\d{4}$/);
  assert.match(generateFromPattern('[a-z]{3}', seeded(2)), /^[a-z]{3}$/);
  assert.match(generateFromPattern('(cat|dog)-\\d', seeded(3)), /^(cat|dog)-\d$/);
  assert.match(generateFromPattern('AB?C', seeded(4)), /^AB?C$/);
  assert.match(generateFromPattern('x{2,3}', seeded(5)), /^xx{1}$|^xxx$/);
  assert.throws(() => generateFromPattern('(a(b))', seeded()), /plain text and \| choices only/);
  assert.throws(() => generateFromPattern('\\1', seeded()), /back-reference/);
  assert.throws(() => generateFromPattern('[a-', seeded()), /not closed/);
});

test('novelty transforms change the text and keep its letters', () => {
  assert.equal(applyTextlabOp('leetspeak', 'leet'), '1337');
  assert.equal(applyTextlabOp('upside-down', 'ab'), 'qɐ');
  const zalgo = applyTextlabOp('zalgo', 'hi', { amount: 'A little' }, { random: seeded(9) });
  assert.ok(zalgo.length > 2 && zalgo.includes('h') && zalgo.includes('i'));
  const words = applyTextlabOp('random-text', 'ignored', { words: 12 }, { random: seeded(11) });
  assert.equal(words.split(/\s+/).length, 12);
});

// ----------------------------------------------------------------- terminal
test('parseCd reads a cd line and nothing else', () => {
  assert.equal(parseCd('cd'), '');
  assert.equal(parseCd('cd sub folder'), 'sub folder');
  assert.equal(parseCd('cd "a b"'), 'a b');
  assert.equal(parseCd('ls -la'), null);
  assert.equal(parseCd('cdx'), null);
});

test('the terminal runs a command in the root and reads its output back', async (t) => {
  const box = await sandbox('term');
  t.after(() => box.cleanup());
  const term = new Terminal({ root: box.root });
  let out = '';
  const r = await term.exec(`"${process.execPath}" -e "console.log('hello from inside')"`, (kind, text) => {
    if (kind === 'out') out += text;
  });
  assert.equal(r.code, 0);
  assert.match(out, /hello from inside/);
  assert.equal(r.cwd, box.root);
});

test('the terminal moves only inside the root, and says no at the fence', async (t) => {
  const box = await sandbox('termcd');
  t.after(() => box.cleanup());
  await fsp.mkdir(path.join(box.root, 'inner', 'deep'), { recursive: true });
  const term = new Terminal({ root: box.root });
  const r = await term.exec('cd inner');
  assert.equal(r.cd, true);
  assert.equal(term.cwd, path.join(box.root, 'inner'));
  await term.exec('cd deep');
  assert.equal(term.cwd, path.join(box.root, 'inner', 'deep'));
  await term.exec('cd ../..');
  assert.equal(term.cwd, box.root);
  assert.throws(() => term.cdTo('..'), /stays inside/);
  assert.throws(() => term.cdTo(path.resolve(box.root, '..')), /stays inside/);
  assert.throws(() => term.cdTo('no-such-folder'), /no folder there/);
  // A link that leads out is a way out, and is refused as one.
  try {
    await fsp.symlink(box.base, path.join(box.root, 'escape'));
    assert.throws(() => term.cdTo('escape'), /stays inside/);
  } catch (e) {
    if (e.code !== 'EPERM' && e.code !== 'EACCES') throw e; // a machine that will not make links
  }
});

test('the terminal refuses a second command and stop ends the first', async (t) => {
  const box = await sandbox('termkill');
  t.after(() => box.cleanup());
  const term = new Terminal({ root: box.root });
  const running = term.exec(`"${process.execPath}" -e "setTimeout(() => {}, 30000)"`);
  await new Promise((r) => setTimeout(r, 250));
  assert.equal(term.running, true);
  await assert.rejects(term.exec('echo second'), /already running/);
  assert.equal(term.kill(), true);
  const r = await running;
  assert.notEqual(r.code, 0);
  assert.equal(term.running, false);
  assert.equal(term.kill(), false);
  void fs;
});

// ------------------------------------------------------------------- themes
test('a theme paste is read as variables, and only the variables there are', () => {
  const r = parseThemeCss(':root { --accent: #ff0000; --text-1: rgb(1, 2, 3); }');
  assert.equal(r.ok, true);
  assert.deepEqual(r.vars, { '--accent': '#ff0000', '--text-1': 'rgb(1, 2, 3)' });
  assert.equal(varsToCss(r.vars), ':root { --accent: #ff0000; --text-1: rgb(1, 2, 3); }');
});

test('a theme paste that is not only colours is refused whole, by name', () => {
  const unknown = parseThemeCss('--nope: red;');
  assert.equal(unknown.ok, false);
  assert.match(unknown.error, /--nope is not a variable/);
  const url = parseThemeCss('--accent: url(https://example.com/x);');
  assert.equal(url.ok, false);
  assert.match(url.error, /not a plain colour/);
  const empty = parseThemeCss('body { color: red; }');
  assert.equal(empty.ok, false);
  // And nothing of a refused paste can reach the page: the CSS is rebuilt.
  assert.equal(varsToCss({ '--accent': 'red', '--evil': 'x' }), ':root { --accent: red; }');
});

test('the built-in themes set only variables a theme may set', () => {
  assert.ok(BUILTIN_THEMES.length >= 2);
  const known = new Set(THEME_VARS.map((v) => v.name));
  for (const theme of BUILTIN_THEMES) {
    assert.ok(theme.id && theme.name && (theme.base === 'dark' || theme.base === 'light'));
    const r = parseThemeCss(varsToCss(theme.vars));
    assert.equal(r.ok, true, `${theme.id}: ${r.error}`);
    for (const name of Object.keys(theme.vars)) assert.ok(known.has(name), `${theme.id} sets ${name}`);
  }
});

// ----------------------------------------------------------------------- env
test('the environment mask hides a secret\u2019s value and shows the rest', () => {
  const env = { PATH: '/usr/bin', EDITOR: 'vi', MY_API_KEY: 'sk-live-123', DB_PASSWORD: 'hunter2', SESSION_TOKEN: 'abc', PLAIN_SECRET: 'shh', lowercase_key: 'k' };
  const masked = maskEnv(env);
  const byName = Object.fromEntries(masked.map((e) => [e.name, e]));
  assert.equal(byName.PATH.value, '/usr/bin');
  assert.equal(byName.EDITOR.hidden, false);
  for (const name of ['MY_API_KEY', 'DB_PASSWORD', 'SESSION_TOKEN', 'PLAIN_SECRET', 'lowercase_key']) {
    assert.equal(byName[name].hidden, true, `${name} was not hidden`);
    assert.equal(byName[name].value, null);
  }
  const answer = JSON.stringify(masked);
  for (const secret of ['sk-live-123', 'hunter2', 'shh']) assert.ok(!answer.includes(secret), `the value of a secret reached the answer`);
  assert.equal(isSensitiveKey('SOME_TOKEN'), true);
  assert.equal(isSensitiveKey('HOME'), false);
  assert.deepEqual(masked.map((e) => e.name), [...Object.keys(env)].sort());
});
