// The preview's colouring, find and marks: text comes back exactly, escaped
// once, and no file can make the scanner slow.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { tokenize, renderTokens, findInText, languageFor, LANGUAGES, MAX_CHARS } from '../public/js/highlight.js';

const join = (tokens) => tokens.map((t) => t.t).join('');
const cls = (tokens, c) => tokens.filter((t) => t.c === c).map((t) => t.t);

test('every language gives back the text it was given, exactly', () => {
  const samples = [
    'const a = "x\\"y"; // done\n/* block */ let n = 0x1F + 2.5e3;\n',
    'def f(x):\n    """doc\nstring"""\n    return None  # c\n',
    '<div class="a" id=\'b\'><!-- c --> &amp; text</div>',
    '# Title\n- item with `code` and [link](http://x)\n```\nfenced\n```\n',
    '[section]\nkey = "value" ; c\n# also a comment\n',
    'unterminated "string\nnext line',
    '/* never closed',
    '',
  ];
  for (const lang of LANGUAGES) for (const s of samples) assert.equal(join(tokenize(s, lang)), s, `${lang}: ${JSON.stringify(s)}`);
});

test('code is coloured where a reader expects it', () => {
  const t = tokenize('const a = "s"; // note\nreturn f(1);', 'js');
  assert.deepEqual(cls(t, 'kw'), ['const', 'return']);
  assert.deepEqual(cls(t, 'str'), ['"s"']);
  assert.deepEqual(cls(t, 'cm'), ['// note']);
  assert.deepEqual(cls(t, 'fn'), ['f']);
  assert.deepEqual(cls(t, 'num'), ['1']);
  assert.deepEqual(cls(tokenize('{"name": "x", "n": 2}', 'json'), 'key'), ['"name"', '"n"']);
  assert.deepEqual(cls(tokenize('SELECT * FROM t', 'sql'), 'kw'), ['SELECT', 'FROM'], 'SQL keywords in any case');
  assert.deepEqual(cls(tokenize('x1 = 2', 'py'), 'num'), ['2'], 'a digit inside a name is not a number');
});

test('the language follows the file name', () => {
  assert.equal(languageFor('a.MJS'), 'js');
  assert.equal(languageFor('Cargo.toml'), 'toml');
  assert.equal(languageFor('notes.md'), 'md');
  assert.equal(languageFor('Makefile'), 'sh');
  assert.equal(languageFor('photo.png'), 'text');
});

test('what a file says is escaped, whatever it says', () => {
  const evil = '<img src=x onerror=alert(1)> "\' &';
  for (const lang of ['text', 'html', 'js', 'md']) {
    const html = renderTokens(tokenize(evil, lang));
    assert.ok(!/<img/i.test(html), `${lang} leaves no tag`);
    assert.ok(html.includes('&lt;img'), lang);
  }
});

test('found text is marked across token boundaries, and the current one is marked as such', () => {
  const text = 'let abc = "abcd";';
  const tokens = tokenize(text, 'js');
  const { ranges } = findInText(text, 'ABC');
  assert.deepEqual(ranges, [[4, 7], [11, 14]]);
  const html = renderTokens(tokens, ranges, 1);
  assert.equal((html.match(/<mark/g) || []).length, 2);
  assert.match(html, /<mark data-m="1" class="cur">abc<\/mark>/);
  // A match that spans a keyword and the space after it is split, not lost.
  const span = findInText(text, 't a').ranges;
  const h2 = renderTokens(tokens, span);
  assert.equal(h2.replace(/<[^>]+>/g, ''), text.replace(/&/g, '&amp;').replace(/"/g, '&quot;'));
  assert.equal((h2.match(/data-m="0"/g) || []).length, 2, 'one mark in each token it crosses');
});

test('find: case, regular expressions, empty matches and bad patterns', () => {
  assert.equal(findInText('Aa aa', 'aa', { caseSensitive: true }).ranges.length, 1);
  assert.deepEqual(findInText('a1 b22', String.raw`\d+`, { regex: true }).ranges, [[1, 2], [4, 6]]);
  assert.deepEqual(findInText('abc', 'x*', { regex: true }).ranges, [], 'empty matches are skipped, not looped on');
  assert.ok(findInText('abc', '(', { regex: true }).error);
  assert.equal(findInText('aaaa', 'a', { limit: 2 }).more, true);
});

test('a very large file costs time in proportion to its size, and only the start is coloured', () => {
  const big = 'const x = "y"; // z\n'.repeat(40000);
  const t0 = performance.now();
  const tokens = tokenize(big, 'js');
  const ms = performance.now() - t0;
  assert.equal(join(tokens), big);
  assert.ok(ms < 3000, `${Math.round(ms)} ms for ${big.length} characters`);
  assert.equal(tokens[tokens.length - 1].c, '', 'past the limit it is plain');
  assert.ok(big.length > MAX_CHARS);
});
