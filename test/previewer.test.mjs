// The previewer's operations: chunked text reads, hex pages, line diffs,
// highlighting, and the guards on saving an edit or an image copy.
//
// These call the engine (server/lib/previewops.mjs) the way the routes do.
// The route wiring itself is exercised by the smoke test in the slice's
// notes; what is guarded here is the behaviour a route cannot fix if the
// operation gets it wrong — above all, that a refused edit writes nothing.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
  readTextChunk, readHexPage, diffLines, compareFiles, highlightCode,
  checkEditable, saveTextFile, saveImageCopy, TEXT_CHUNK, EDIT_MAX,
} from '../server/lib/previewops.mjs';

async function dir() {
  return fsp.mkdtemp(path.join(os.tmpdir(), 'sift-previewer-'));
}
async function put(d, name, body) {
  const p = path.join(d, name);
  await fsp.writeFile(p, body);
  return p;
}

test('a text chunk reads a page and says where the next one starts', async () => {
  const d = await dir();
  const p = await put(d, 'big.txt', 'x'.repeat(TEXT_CHUNK * 2 + 10));
  const c1 = await readTextChunk(p, { length: 1000 });
  assert.equal(c1.text.length, 1000);
  assert.equal(c1.next_offset, 1000);
  assert.equal(c1.eof, false);
  assert.equal(c1.binary, false);
  const last = await readTextChunk(p, { offset: TEXT_CHUNK * 2, length: 1000 });
  assert.equal(last.text.length, 10);
  assert.equal(last.eof, true);
  await fsp.rm(d, { recursive: true, force: true });
});

test('chunks join back into the whole file, multi-byte characters intact', async () => {
  const d = await dir();
  const body = 'café — naïve — '.repeat(500); // multi-byte throughout
  const p = await put(d, 'uni.txt', body);
  let out = '';
  let off = 0;
  for (let guard = 0; guard < 1000; guard++) {
    const c = await readTextChunk(p, { offset: off, length: 97 });
    out += c.text;
    off = c.next_offset;
    if (c.eof) break;
  }
  assert.equal(out, body);
  await fsp.rm(d, { recursive: true, force: true });
});

test('a chunk of a binary file says so', async () => {
  const d = await dir();
  const p = await put(d, 'b.bin', Buffer.from([1, 0, 2, 0, 3]));
  const c = await readTextChunk(p, {});
  assert.equal(c.binary, true);
  await fsp.rm(d, { recursive: true, force: true });
});

test('a hex page carries offsets, bytes and printable ASCII', async () => {
  const d = await dir();
  const p = await put(d, 'h.bin', Buffer.concat([Buffer.from('Hello, world!\n', 'utf8'), Buffer.from([0x00, 0xff])]));
  const page = await readHexPage(p, { rows: 1 });
  assert.equal(page.rows.length, 1);
  assert.equal(page.rows[0].offset, 0);
  assert.equal(page.rows[0].bytes[0], 0x48); // 'H'
  assert.equal(page.rows[0].ascii.startsWith('Hello, world!'), true);
  assert.equal(page.rows[0].ascii.includes('·'), true); // the NUL and \n are not printable
  const p2 = await readHexPage(p, { offset: page.next_offset, rows: 1 });
  assert.equal(p2.eof, true);
  await fsp.rm(d, { recursive: true, force: true });
});

test('a hex page past the end is empty, not an error', async () => {
  const d = await dir();
  const p = await put(d, 's.bin', Buffer.from([1, 2, 3]));
  const page = await readHexPage(p, { offset: 4096 });
  assert.deepEqual(page.rows, []);
  assert.equal(page.eof, true);
  await fsp.rm(d, { recursive: true, force: true });
});

test('a diff names added, removed and kept lines with their numbers', () => {
  const r = diffLines('one\ntwo\nthree', 'one\nTWO\nthree\nfour');
  assert.equal(r.too_large, undefined);
  assert.deepEqual(
    r.rows.map((x) => x.type),
    ['same', 'del', 'add', 'same', 'add'],
  );
  assert.equal(r.rows[1].a, 2);
  assert.equal(r.rows[1].b, null);
  assert.equal(r.rows[2].b, 2);
  assert.equal(r.changed, 3);
});

test('identical texts diff to all-same, and a huge diff is refused in words', () => {
  const same = diffLines('a\nb', 'a\nb');
  assert.equal(same.changed, 0);
  const big = diffLines('x\n'.repeat(5000), 'y');
  assert.equal(big.too_large, true);
});

test('compare: two text files get a diff; two binaries get an honest answer', async () => {
  const d = await dir();
  const a = await put(d, 'a.txt', 'same\nline\n');
  const b = await put(d, 'b.txt', 'same\nLINE\n');
  const r = await compareFiles(a, b);
  assert.equal(r.kind, 'text');
  assert.equal(r.identical, false);
  assert.equal(r.diff.changed, 2);

  const bin1 = await put(d, 'x.bin', Buffer.from([0, 1, 2, 3]));
  const bin2 = await put(d, 'y.bin', Buffer.from([0, 1, 2, 3]));
  const bin3 = await put(d, 'z.bin', Buffer.from([0, 1, 2, 4]));
  assert.equal((await compareFiles(bin1, bin2)).identical, true);
  const diffBin = await compareFiles(bin1, bin3);
  assert.equal(diffBin.kind, 'binary');
  assert.equal(diffBin.identical, false);
  assert.match(diffBin.note, /no line diff/);
  await fsp.rm(d, { recursive: true, force: true });
});

test('highlighting escapes the source and colours keywords and strings', () => {
  const r = highlightCode('const s = "<b>"; // hi\nreturn 42;', 'x.js');
  assert.equal(r.language, 'js');
  assert.match(r.html, /tok-kw">const</);
  assert.match(r.html, /tok-str">.*&lt;b&gt;/);
  assert.match(r.html, /tok-com">\/\/ hi/);
  assert.match(r.html, /tok-num">42</);
  assert.equal(r.html.includes('<b>'), false); // nothing unescaped survives
  const plain = highlightCode('just words', 'x.unknownext');
  assert.equal(plain.language, null);
  assert.equal(plain.html, 'just words');
});

test('the edit guards refuse binary, oversize and read-only files', async () => {
  const d = await dir();
  const bin = await put(d, 'b.bin', Buffer.from([0, 1]));
  assert.match(await checkEditable(bin), /binary/);
  const big = await put(d, 'big.txt', 'x'.repeat(EDIT_MAX + 1));
  assert.match(await checkEditable(big), /larger/);
  const ro = await put(d, 'ro.txt', 'keep me');
  await fsp.chmod(ro, 0o444);
  assert.match(await checkEditable(ro), /read-only/);
  const ok = await put(d, 'ok.txt', 'fine');
  assert.equal(await checkEditable(ok), null);
  await fsp.chmod(ro, 0o644);
  await fsp.rm(d, { recursive: true, force: true });
});

test('a save writes the new text and leaves no temporary file behind', async () => {
  const d = await dir();
  const p = await put(d, 'note.txt', 'before');
  const st = await fsp.stat(p);
  const r = await saveTextFile(p, 'after', { expectedMtime: Math.round(st.mtimeMs) });
  assert.equal(await fsp.readFile(p, 'utf8'), 'after');
  assert.equal(r.size, 5);
  assert.deepEqual(fs.readdirSync(d), ['note.txt']);
  await fsp.rm(d, { recursive: true, force: true });
});

test('a save over a file that changed since it was opened is refused', async () => {
  const d = await dir();
  const p = await put(d, 'note.txt', 'before');
  await assert.rejects(
    saveTextFile(p, 'after', { expectedMtime: 1 }),
    /changed on disk/,
  );
  assert.equal(await fsp.readFile(p, 'utf8'), 'before'); // nothing was written
  await fsp.rm(d, { recursive: true, force: true });
});

test('a refused save (read-only) writes nothing', async () => {
  const d = await dir();
  const p = await put(d, 'ro.txt', 'keep me');
  await fsp.chmod(p, 0o444);
  await assert.rejects(saveTextFile(p, 'changed', {}), /read-only/);
  assert.equal(await fsp.readFile(p, 'utf8'), 'keep me');
  await fsp.chmod(p, 0o644);
  await fsp.rm(d, { recursive: true, force: true });
});

test('an image copy is a new file; a taken name is refused, never overwritten', async () => {
  const d = await dir();
  await put(d, 'photo.png', Buffer.from([9, 9, 9]));
  const bytes = Buffer.from([1, 2, 3, 4]);
  const r = await saveImageCopy(d, 'photo-edited.png', bytes);
  assert.equal(r.name, 'photo-edited.png');
  assert.deepEqual(await fsp.readFile(path.join(d, 'photo-edited.png')), bytes);
  await assert.rejects(saveImageCopy(d, 'photo.png', bytes), /already exists/);
  assert.deepEqual(await fsp.readFile(path.join(d, 'photo.png')), Buffer.from([9, 9, 9]));
  await assert.rejects(saveImageCopy(d, 'x.gif', bytes), /PNG, JPEG or WebP/);
  await fsp.rm(d, { recursive: true, force: true });
});
