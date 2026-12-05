// Checksums, split and join, and merging text files: the engine, and the
// routes over a socket. Every one makes new files and changes none.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';
import { createHash } from 'node:crypto';
import { readExpectedSum, algorithmForLength, partName, partCount, splitFile, joinParts, findParts, mergeFiles, hashFile } from '../server/lib/pieces.mjs';

const sha256 = (buf) => createHash('sha256').update(buf).digest('hex');
const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'sift-g2-'));

// ---------------------------------------------------------------- checksums

test('a pasted sum is read bare, from a SHA256SUMS list, or BSD style', () => {
  const hex = 'a'.repeat(64);
  assert.deepEqual(readExpectedSum(`  ${hex.toUpperCase()}  `, 'x.iso'), { hex, algo: 'sha256' });
  assert.deepEqual(readExpectedSum(`${'b'.repeat(64)}  other.iso\n${hex} *x.iso\n`, 'x.iso'), { hex, algo: 'sha256' });
  assert.deepEqual(readExpectedSum(`SHA256 (x.iso) = ${hex}`, 'X.ISO'), { hex, algo: 'sha256' });
  assert.match(readExpectedSum(`${hex}  other.iso`, 'x.iso').error, /no line for x\.iso/);
  assert.match(readExpectedSum('abc', 'x').error, /not the length/);
  assert.equal(algorithmForLength('0'.repeat(32)), 'md5');
  assert.equal(algorithmForLength('0'.repeat(40)), 'sha1');
  assert.equal(algorithmForLength('0'.repeat(128)), 'sha512');
});

test('a file is hashed as the hash itself would', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const body = Buffer.from('the quick brown fox\n');
  fs.writeFileSync(path.join(dir, 'f.txt'), body);
  assert.equal(await hashFile(path.join(dir, 'f.txt')), sha256(body));
  assert.equal(await hashFile(path.join(dir, 'f.txt'), 'md5'), createHash('md5').update(body).digest('hex'));
  await assert.rejects(hashFile(path.join(dir, 'f.txt'), 'crc99'), (e) => e.status === 400);
});

// ------------------------------------------------------------ split and join

test('parts are named as other tools read them', () => {
  assert.equal(partName('a.zip', 1, 5), 'a.zip.001');
  assert.equal(partName('a.zip', 12, 1200), 'a.zip.0012');
  assert.equal(partCount(10, 4), 3);
  assert.equal(partCount(0, 4), 1, 'an empty file is one empty part');
  assert.throws(() => partCount(10, 0));
});

test('a split joins back to the same bytes, proved by its sum', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const body = Buffer.from(Array.from({ length: 10_000 }, (_, i) => (i * 7) & 0xff));
  const src = path.join(dir, 'data.bin');
  fs.writeFileSync(src, body);
  const s = await splitFile(src, 4096, { destDir: path.join(dir) });
  assert.equal(s.count, 3);
  assert.deepEqual(s.parts.map((p) => path.basename(p)), ['data.bin.001', 'data.bin.002', 'data.bin.003']);
  assert.equal(fs.statSync(s.parts[2]).size, 10_000 - 8192);
  assert.equal(fs.readFileSync(s.sumFile, 'utf8'), `${sha256(body)}  data.bin\n`);
  // The original is still there: a split takes nothing away.
  assert.ok(fs.existsSync(src));
  // Joined into another folder, from any part.
  const out = path.join(dir, 'out');
  fs.mkdirSync(out);
  const j = await joinParts(s.parts[1], { destDir: out });
  assert.equal(j.verified, true);
  assert.deepEqual(fs.readFileSync(path.join(out, 'data.bin')), body);
  assert.ok(!fs.readdirSync(out).some((n) => n.includes('joining')), 'no temporary file is left');
});

test('a damaged part is caught by the sum, and nothing is kept', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const src = path.join(dir, 'doc.pdf');
  fs.writeFileSync(src, Buffer.alloc(5000, 1));
  const s = await splitFile(src, 2048);
  fs.unlinkSync(src);
  const p2 = s.parts[1];
  const bytes = fs.readFileSync(p2);
  bytes[10] ^= 0xff;
  fs.writeFileSync(p2, bytes);
  await assert.rejects(joinParts(s.parts[0]), (e) => e.status === 409 && /does not match/.test(e.message));
  assert.deepEqual(fs.readdirSync(dir).sort(), ['doc.pdf.001', 'doc.pdf.002', 'doc.pdf.003', 'doc.pdf.sha256']);
});

test('a split or a join never writes over a file that is there', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const src = path.join(dir, 'a.txt');
  fs.writeFileSync(src, 'x'.repeat(3000));
  fs.writeFileSync(path.join(dir, 'a.txt.002'), 'mine');
  await assert.rejects(splitFile(src, 1024), (e) => e.status === 409);
  assert.equal(fs.readFileSync(path.join(dir, 'a.txt.002'), 'utf8'), 'mine');
  assert.ok(!fs.existsSync(path.join(dir, 'a.txt.001')), 'and nothing was started');
  fs.unlinkSync(path.join(dir, 'a.txt.002'));
  const s = await splitFile(src, 1024);
  await assert.rejects(joinParts(s.parts[0]), (e) => e.status === 409 && /already there/.test(e.message), 'a.txt is still there');
  await assert.rejects(findParts(path.join(dir, 'a.txt')), (e) => e.status === 400);
});

// -------------------------------------------------------------------- merge

test('text files merge in the order given, with the separator chosen', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const a = path.join(dir, 'a.txt');
  const b = path.join(dir, 'b.txt');
  fs.writeFileSync(a, 'one\n');
  fs.writeFileSync(b, 'two');
  await mergeFiles([a, b], path.join(dir, 'm1.txt'), { separator: 'newline' });
  assert.equal(fs.readFileSync(path.join(dir, 'm1.txt'), 'utf8'), 'one\ntwo\n');
  await mergeFiles([b, a], path.join(dir, 'm2.txt'), { separator: 'header' });
  assert.equal(fs.readFileSync(path.join(dir, 'm2.txt'), 'utf8'), '===== b.txt =====\n\ntwo\n\n===== a.txt =====\n\none\n');
  await mergeFiles([a, b], path.join(dir, 'm3.txt'), { separator: 'none' });
  assert.equal(fs.readFileSync(path.join(dir, 'm3.txt'), 'utf8'), 'one\ntwo', 'nothing added at all');
  await assert.rejects(mergeFiles([a, b], path.join(dir, 'm1.txt')), (e) => e.status === 409, 'a name that is taken');
  fs.writeFileSync(path.join(dir, 'bin.dat'), Buffer.from([1, 0, 2]));
  await assert.rejects(mergeFiles([a, path.join(dir, 'bin.dat')], path.join(dir, 'm4.txt')), /not text/);
  assert.ok(!fs.existsSync(path.join(dir, 'm4.txt')), 'a merge that fails leaves no file');
});

// ------------------------------------------------------------------- routes

let server, port, root, base, mod;
function call(method, url, body) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path: url, method, headers: { host: `localhost:${port}`, 'content-type': 'application/json', 'x-sift-token': process.env.SIFT_TOKEN } }, (res) => {
      let text = '';
      res.on('data', (d) => (text += d));
      res.on('end', () => {
        let json = null;
        try {
          json = JSON.parse(text);
        } catch {
          /* not JSON */
        }
        resolve({ status: res.statusCode, json, text });
      });
    });
    req.on('error', reject);
    req.end(body === undefined ? undefined : JSON.stringify(body));
  });
}
const get = (url) => call('GET', url);
const post = (url, body = {}) => call('POST', url, body);
const q = (p) => encodeURIComponent(p);
const there = (rel) => fs.existsSync(path.join(root, rel));

before(async () => {
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-g2r-'));
  root = path.join(base, 'root');
  await fsp.mkdir(path.join(root, 'docs'), { recursive: true });
  process.env.SIFT_ROOT = root;
  process.env.SIFT_DATA = path.join(base, 'data');
  process.env.PORT = '0';
  process.env.SIFT_TAG_SYNC_MS = '0';
  delete process.env.HOST;
  delete process.env.SIFT_ALLOWED_HOSTS;
  // Every request to the API carries the token (server/lib/auth.mjs).
  process.env.SIFT_TOKEN = 'a-token-for-the-tests-only';
  mod = await import('../server/index.mjs');
  server = await mod.startServer();
  port = server.address().port;
});

after(async () => {
  await server?.shutdown?.();
  try {
    mod?.db?.close();
  } catch {
    /* closed */
  }
  await fsp.rm(base, { recursive: true, force: true });
});

test('the routes hash, check a pasted sum, and refuse what is not a file', async () => {
  const body = Buffer.from('release contents');
  await fsp.writeFile(path.join(root, 'docs/rel.iso'), body);
  const h = await get(`/api/hash?path=${q('/docs/rel.iso')}&algo=sha256`);
  assert.equal(h.status, 200);
  assert.equal(h.json.hex, sha256(body));
  let c = await post('/api/hash/check', { path: '/docs/rel.iso', expected: `${sha256(body)}  rel.iso` });
  assert.equal(c.json.match, true);
  c = await post('/api/hash/check', { path: '/docs/rel.iso', expected: '0'.repeat(64) });
  assert.equal(c.json.match, false);
  assert.equal((await get(`/api/hash?path=${q('/docs')}`)).status, 400);
});

test('split and join through the queue, and undo takes away what they made', async () => {
  const body = Buffer.alloc(5000, 7);
  await fsp.writeFile(path.join(root, 'docs/big.bin'), body);
  const s = await post('/api/split', { path: '/docs/big.bin', part_size: 2048 });
  assert.equal(s.status, 200, s.text);
  assert.equal(s.json.op.status, 'done', s.json.op.error);
  assert.deepEqual(s.json.made, ['/docs/big.bin.001', '/docs/big.bin.002', '/docs/big.bin.003', '/docs/big.bin.sha256']);
  assert.equal((await post('/api/split', { path: '/docs/big.bin', part_size: 10 })).status, 400, 'parts under 1 KB');
  await fsp.rename(path.join(root, 'docs/big.bin'), path.join(root, 'docs/big.orig'));
  const j = await post('/api/join', { path: '/docs/big.bin.003' });
  assert.equal(j.json.op.status, 'done', j.json.op.error);
  assert.deepEqual(j.json.made, ['/docs/big.bin']);
  assert.deepEqual(await fsp.readFile(path.join(root, 'docs/big.bin')), body);
  await post(`/api/undo/${j.json.op.id}`);
  assert.ok(!there('docs/big.bin'), 'undoing the join removes the joined file');
  await post(`/api/undo/${s.json.op.id}`);
  assert.ok(!there('docs/big.bin.001') && !there('docs/big.bin.sha256'), 'undoing the split removes the parts and the sum');
  assert.ok(there('docs/big.orig'));
});

test('merge through the queue, with a name that is refused when taken', async () => {
  await fsp.writeFile(path.join(root, 'docs/one.md'), '# One\n');
  await fsp.writeFile(path.join(root, 'docs/two.md'), '# Two\n');
  const m = await post('/api/merge', { paths: ['/docs/two.md', '/docs/one.md'], name: 'both.md', separator: 'blank' });
  assert.equal(m.json.op.status, 'done', m.json.op.error);
  assert.equal(await fsp.readFile(path.join(root, 'docs/both.md'), 'utf8'), '# Two\n\n# One\n');
  assert.equal((await post('/api/merge', { paths: ['/docs/two.md', '/docs/one.md'], name: 'both.md' })).status, 409);
  assert.equal((await post('/api/merge', { paths: ['/docs/two.md'], name: 'x.md' })).status, 400);
});

// ------------------------------------------------------------------- themes
// (Group 6: themes as files. Here because this file already runs a server.)
import { parseThemeFile, themeFileText, themeFileName } from '../server/lib/themes.mjs';

test('a theme file is checked as a paste is, and comes back the same', () => {
  const t = { name: 'Harbour', base: 'light', vars: { '--accent': '#0b74c4', '--surf-1': 'rgb(240, 244, 248)' }, density: 'compact', layout: 'dual', preview: false };
  const r = parseThemeFile(themeFileText(t));
  assert.equal(r.ok, true, r.error);
  assert.deepEqual(r.theme, t);
  assert.equal(themeFileName('a/b:c?'), 'a-b-c-.sift-theme.json');
  for (const [bad, why] of [
    ['not json', /not JSON/],
    [JSON.stringify({ name: 'x', base: 'dark', vars: {} }), /sift_theme/],
    [JSON.stringify({ sift_theme: 1, name: 'x', base: 'blue', vars: { '--accent': 'red' } }), /dark.*light/],
    [JSON.stringify({ sift_theme: 1, name: 'x', base: 'dark', vars: { '--accent': 'url(http://x)' } }), /not a plain colour/],
    [JSON.stringify({ sift_theme: 1, name: 'x', base: 'dark', vars: { '--evil': 'red' } }), /not a variable/],
    [JSON.stringify({ sift_theme: 1, name: 'x', base: 'dark', vars: { '--accent': 'red' }, layout: 'grid' }), /layout/],
  ]) {
    const v = parseThemeFile(bad);
    assert.equal(v.ok, false, bad);
    assert.match(v.error, why);
  }
});

test('themes are kept, shared as a file in a folder, and not written over another', async () => {
  const theme = { name: 'Harbour', base: 'light', vars: { '--accent': '#0b74c4' }, layout: 'list' };
  const saved = await post('/api/themes/saved', { theme });
  assert.equal(saved.status, 200, saved.text);
  assert.equal(saved.json.themes.length, 1);
  assert.equal((await post('/api/themes/saved', { text: '{"sift_theme":1}' })).status, 400);
  const out = await post('/api/themes/export', { name: 'Harbour', folder: '/docs' });
  assert.equal(out.json.path, '/docs/Harbour.sift-theme.json');
  assert.equal(parseThemeFile(await fsp.readFile(path.join(root, 'docs/Harbour.sift-theme.json'), 'utf8')).theme.name, 'Harbour');
  assert.equal((await post('/api/themes/export', { name: 'Harbour', folder: '/docs' })).status, 409);
  const gone = await call('DELETE', '/api/themes/saved/Harbour');
  assert.equal(gone.json.themes.length, 0);
});
