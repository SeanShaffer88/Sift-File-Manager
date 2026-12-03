// Compare and the hex view: the smallest change is found, the rows read as a
// person reads a change, and bytes are shown as they are.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { splitLines, diffLines, sideBySide, diffStats, changedSpan, changeStarts, hexRows, hexOffset, parseOffset } from '../public/js/diff.js';

// Applying an edit script to `a` must give `b`: the property every diff has.
function apply(a, b, ops) {
  const out = [];
  for (const o of ops) {
    if (o.op === 'eq') for (let j = 0; j < o.n; j++) out.push(a[o.a + j]);
    if (o.op === 'add') for (let j = 0; j < o.n; j++) out.push(b[o.b + j]);
  }
  return out;
}
const editCount = (ops) => ops.filter((o) => o.op !== 'eq').reduce((s, o) => s + o.n, 0);

test('lines are split without their endings, whatever the endings are', () => {
  assert.deepEqual(splitLines('a\r\nb\nc\rd\n'), ['a', 'b', 'c', 'd']);
  assert.deepEqual(splitLines(''), []);
  assert.deepEqual(splitLines('\n'), ['']);
});

test('the edit script turns one text into the other, with the fewest edits', () => {
  const cases = [
    [[], []],
    [['a'], []],
    [[], ['a']],
    [['a', 'b', 'c'], ['a', 'b', 'c']],
    [['a', 'b', 'c', 'a', 'b', 'b', 'a'], ['c', 'b', 'a', 'b', 'a', 'c']],
    [['x', 'a', 'b'], ['a', 'b', 'y']],
  ];
  for (const [a, b] of cases) {
    const r = diffLines(a, b);
    assert.deepEqual(apply(a, b, r.ops), b, JSON.stringify([a, b]));
  }
  // The classic example: five edits, no more.
  assert.equal(editCount(diffLines(['a', 'b', 'c', 'a', 'b', 'b', 'a'], ['c', 'b', 'a', 'b', 'a', 'c']).ops), 5);
});

test('random texts round-trip', () => {
  let seed = 7;
  const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
  for (let t = 0; t < 200; t++) {
    const a = Array.from({ length: Math.floor(rnd() * 30) }, () => 'abcde'[Math.floor(rnd() * 5)]);
    const b = Array.from({ length: Math.floor(rnd() * 30) }, () => 'abcde'[Math.floor(rnd() * 5)]);
    assert.deepEqual(apply(a, b, diffLines(a, b).ops), b);
  }
});

test('side by side pairs a deleted line with the line added in its place', () => {
  const a = ['one', 'two', 'three'];
  const b = ['one', 'TWO', 'three', 'four'];
  const rows = sideBySide(a, b, diffLines(a, b));
  assert.deepEqual(rows.map((r) => r.kind), ['eq', 'chg', 'eq', 'add']);
  assert.deepEqual(rows[1].left, { n: 2, text: 'two' });
  assert.deepEqual(rows[1].right, { n: 2, text: 'TWO' });
  assert.deepEqual(diffStats(rows), { same: 2, changed: 1, added: 1, deleted: 0 });
  assert.deepEqual(changeStarts(rows), [1, 3]);
  assert.deepEqual(changedSpan('let a = 1;', 'let a = 22;'), [8, 1]);
});

test('texts too different to align are said to be, quickly, and still shown', () => {
  const a = Array.from({ length: 5000 }, (_, i) => `a${i}`);
  const b = Array.from({ length: 5000 }, (_, i) => `b${i}`);
  const t0 = performance.now();
  const r = diffLines(a, b, { maxEdits: 500 });
  assert.equal(r.tooDifferent, true);
  assert.ok(performance.now() - t0 < 2000);
  assert.equal(sideBySide(a, b, r).length, 5000);
});

test('a large file with a small change is quick', () => {
  const a = Array.from({ length: 40000 }, (_, i) => `line ${i}`);
  const b = a.slice();
  b[20000] = 'changed';
  b.splice(30000, 0, 'inserted');
  const t0 = performance.now();
  const r = diffLines(a, b);
  assert.ok(performance.now() - t0 < 1500);
  assert.equal(editCount(r.ops), 3);
  assert.deepEqual(apply(a, b, r.ops), b);
});

test('hex rows show offsets, bytes and printable text', () => {
  const bytes = Uint8Array.from([0x48, 0x69, 0x00, 0x7f, 0x41, ...Array(14).fill(0x2e)]);
  const rows = hexRows(bytes, 0x100);
  assert.equal(rows.length, 2);
  assert.equal(rows[0].offset, 0x100);
  assert.deepEqual(rows[0].hex.slice(0, 5), ['48', '69', '00', '7f', '41']);
  assert.equal(rows[0].ascii.slice(0, 5), 'Hi..A');
  assert.equal(rows[1].hex.length, 3);
  assert.equal(hexOffset(26), '0000001a');
  assert.equal(parseOffset('0x1F'), 31);
  assert.equal(parseOffset('1f h'), 31);
  assert.equal(parseOffset('31'), 31);
  assert.equal(parseOffset('ff'), 255);
  assert.equal(parseOffset(''), null);
  assert.ok(Number.isNaN(parseOffset('zz')));
});
