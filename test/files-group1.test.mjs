// Duplicate in place, a named archive, dates and read-only, and what a file
// is from its first bytes: the engine's pieces, and the routes over a socket.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';
import { splitName, freeCopyName, checkNewName } from '../server/lib/names.mjs';
import { detectType } from '../server/lib/filetype.mjs';

// ------------------------------------------------------------------- names

test('a name splits where a number goes, double extensions included', () => {
  assert.deepEqual(splitName('report.md'), ['report', '.md']);
  assert.deepEqual(splitName('backup.tar.gz'), ['backup', '.tar.gz']);
  assert.deepEqual(splitName('.env'), ['.env', '']);
  assert.deepEqual(splitName('Makefile'), ['Makefile', '']);
  assert.deepEqual(splitName('v1.2', { isDir: true }), ['v1.2', '']);
});

test('a copy takes the first free name, and two copies never share one', () => {
  const taken = new Set(['report.md', 'report (2).md'].map((n) => path.join('/d', n)));
  const exists = (p) => taken.has(p);
  assert.equal(freeCopyName('/d', 'report.md', { exists }), 'report (3).md');
  assert.equal(freeCopyName('/d', 'report (2).md', { exists }), 'report (3).md', 'counts on from a number it has');
  const reserved = new Set();
  assert.equal(freeCopyName('/d', 'a.txt', { exists: () => false, reserved }), 'a (2).txt');
  assert.equal(freeCopyName('/d', 'a.txt', { exists: () => false, reserved }), 'a (3).txt', 'the second copy in one operation');
  assert.equal(freeCopyName('/d', 'Folder.v2', { isDir: true, exists: () => false }), 'Folder.v2 (2)');
});

test('a new name is one name, and one Windows allows', () => {
  assert.equal(checkNewName('notes').ok, true);
  for (const bad of ['', '  ', '..', 'a/b', 'a\\b', 'what?', 'end.']) assert.equal(checkNewName(bad).ok, false, JSON.stringify(bad));
  assert.equal(checkNewName('  spaced  ').name, 'spaced', 'spaces around a name are taken off, not refused');
});

// --------------------------------------------------------------- file type

const B = (...xs) => Buffer.from(xs);
test('the first bytes say what a file is', () => {
  assert.equal(detectType(B(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a), 'a.png').id, 'png');
  assert.equal(detectType(Buffer.from('%PDF-1.7\n'), 'a.pdf').id, 'pdf');
  assert.equal(detectType(Buffer.from('MZ\x90\x00'), 'setup.exe').id, 'exe');
  assert.equal(detectType(Buffer.from('GIF89a....'), 'x.gif').agrees, true);
  const docx = Buffer.concat([Buffer.from('PK\x03\x04'), Buffer.alloc(26), Buffer.from('[Content_Types].xml...word/document.xml')]);
  assert.equal(detectType(docx, 'letter.docx').id, 'docx');
  assert.equal(detectType(docx, 'letter.zip').agrees, true, 'an Office file is a ZIP, and may be called one');
  const tar = Buffer.alloc(512);
  tar.write('ustar', 257, 'latin1');
  assert.equal(detectType(tar, 'a.tar').id, 'tar');
  assert.equal(detectType(B(0x1f, 0x8b, 8), 'a.tar.gz').agrees, true);
});

test('a name that does not agree is said, with the extension it should have', () => {
  const r = detectType(B(0xff, 0xd8, 0xff, 0xe0), 'holiday.png');
  assert.equal(r.id, 'jpeg');
  assert.equal(r.agrees, false);
  assert.equal(r.suggest, 'jpg');
  const prog = detectType(Buffer.from('MZ'), 'invoice.pdf');
  assert.equal(prog.agrees, false, 'a program called a PDF is the case that matters most');
});

test('text and the unknown are not judged', () => {
  assert.equal(detectType(Buffer.from('hello\nworld\n'), 'notes.md').agrees, null);
  assert.equal(detectType(Buffer.from('<!doctype html><html>'), 'page.html').agrees, true);
  assert.equal(detectType(Buffer.alloc(0), 'empty.bin').id, 'empty');
  assert.equal(detectType(B(0x00, 0x13, 0x37, 0x00, 0xff), 'blob.dat').id, 'unknown');
});

// ------------------------------------------------------------------ routes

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
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-g1-'));
  root = path.join(base, 'root');
  await fsp.mkdir(path.join(root, 'docs/sub'), { recursive: true });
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
  // A file left read-only by a failed test must not stop the clean-up.
  for (const f of ['docs/locked.txt']) await fsp.chmod(path.join(root, f), 0o666).catch(() => {});
  await fsp.rm(base, { recursive: true, force: true });
});

test('duplicate makes "name (2)" beside the original, then (3), and undo takes it away', async () => {
  await fsp.writeFile(path.join(root, 'docs/plan.md'), 'v1');
  await fsp.mkdir(path.join(root, 'docs/sub/inner'), { recursive: true });
  await fsp.writeFile(path.join(root, 'docs/sub/inner/x.txt'), 'x');
  let r = await post('/api/duplicate', { paths: ['/docs/plan.md', '/docs/sub'] });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.op.status, 'done');
  assert.deepEqual(r.json.targets, ['/docs/plan (2).md', '/docs/sub (2)']);
  assert.equal(await fsp.readFile(path.join(root, 'docs/plan (2).md'), 'utf8'), 'v1');
  assert.ok(there('docs/sub (2)/inner/x.txt'), 'a folder is copied whole');
  r = await post('/api/duplicate', { paths: ['/docs/plan.md'] });
  assert.deepEqual(r.json.targets, ['/docs/plan (3).md']);
  const undo = await post(`/api/undo/${r.json.op.id}`);
  assert.equal(undo.status, 200, undo.text);
  assert.ok(!there('docs/plan (3).md'));
  assert.ok(there('docs/plan.md') && there('docs/plan (2).md'), 'the original and the earlier copy stay');
});

test('a named archive is made where asked, and never written over another file', async () => {
  await fsp.writeFile(path.join(root, 'docs/a.txt'), 'aaa');
  let r = await post('/api/archive/create', { sources: ['/docs/a.txt'], folder: '/docs', name: 'bundle' });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.path, '/docs/bundle.zip');
  assert.ok(there('docs/bundle.zip'));
  const before = await fsp.readFile(path.join(root, 'docs/bundle.zip'));
  r = await post('/api/archive/create', { sources: ['/docs/plan.md'], folder: '/docs', name: 'bundle.zip' });
  assert.equal(r.status, 409, 'the same name again is refused');
  assert.deepEqual(await fsp.readFile(path.join(root, 'docs/bundle.zip')), before, 'and the first archive is untouched');
  r = await post('/api/archive/create', { sources: ['/docs/a.txt'], folder: '/docs', name: '../escape' });
  assert.equal(r.status, 400);
});

test('dates and read-only are set, read back, and undone', async () => {
  const f = path.join(root, 'docs/locked.txt');
  await fsp.writeFile(f, 'keep');
  const was = await get(`/api/attrs?path=${q('/docs/locked.txt')}`);
  assert.equal(was.json.readonly, false);
  const when = Date.UTC(2001, 8, 9, 12, 0, 0);
  let r = await post('/api/attrs', { paths: ['/docs/locked.txt'], mtime: when, readonly: true });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.op.status, 'done', r.json.op.error);
  const now = await get(`/api/attrs?path=${q('/docs/locked.txt')}`);
  assert.equal(now.json.readonly, true);
  assert.ok(Math.abs(now.json.mtime - when) < 2000, `modified is ${new Date(now.json.mtime).toISOString()}`);
  // Read-only, and its dates changed again: Windows refuses that unless the
  // flag is lifted first, which the engine does and puts back.
  r = await post('/api/attrs', { paths: ['/docs/locked.txt'], mtime: when + 86400000 });
  assert.equal(r.json.op.status, 'done', r.json.op.error);
  assert.equal((await get(`/api/attrs?path=${q('/docs/locked.txt')}`)).json.readonly, true, 'still read-only after');
  const undo2 = await post(`/api/undo/${r.json.op.id}`);
  assert.equal(undo2.status, 200, undo2.text);
  const undo1 = await post(`/api/undo/${(await get('/api/ops/history?limit=5')).json.history.find((o) => o.kind === 'attrs' && o.status === 'done' && o.id !== r.json.op.id).id}`);
  assert.equal(undo1.status, 200, undo1.text);
  const back = await get(`/api/attrs?path=${q('/docs/locked.txt')}`);
  assert.equal(back.json.readonly, false, 'writable again');
  assert.ok(Math.abs(back.json.mtime - was.json.mtime) < 2000, 'and its old date back');
  assert.equal(await fsp.readFile(f, 'utf8'), 'keep', 'the content was never touched');
});

test('dates outside what file systems hold, and empty changes, are refused', async () => {
  let r = await post('/api/attrs', { paths: ['/docs/a.txt'], mtime: Date.UTC(1900, 0, 1) });
  assert.equal(r.status, 400);
  r = await post('/api/attrs', { paths: ['/docs/a.txt'] });
  assert.equal(r.status, 400);
});

test('the file-type route reads the first bytes of a file under the root', async () => {
  await fsp.writeFile(path.join(root, 'docs/photo.png'), Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0, 0x10]));
  const r = await get(`/api/filetype?path=${q('/docs/photo.png')}`);
  assert.equal(r.status, 200);
  assert.equal(r.json.id, 'jpeg');
  assert.equal(r.json.agrees, false);
  assert.equal(r.json.suggest, 'jpg');
});

// ------------------------------------------------------- size and date words

test('size and date words come out of a filter, and the rest is the name', async () => {
  const { parseConditions, meets, parseSize, parseAge, parseDay } = await import('../server/lib/conditions.mjs');
  const now = Date.UTC(2026, 11, 3);
  const p = parseConditions('invoice larger:1mb newer:30d', { now });
  assert.equal(p.name, 'invoice');
  assert.deepEqual(p.conds.map((c) => c.kind), ['larger', 'newer']);
  assert.equal(p.conds[0].value, 1024 * 1024);
  assert.equal(p.conds[1].value, now - 30 * 86400e3);
  assert.equal(parseSize('1.5 g'), Math.round(1.5 * 1024 ** 3));
  assert.ok(Number.isNaN(parseSize('lots')));
  assert.equal(parseAge('2w'), 14 * 86400e3);
  assert.ok(Number.isNaN(parseDay('2026-13-01')), 'no thirteenth month');
  const bad = parseConditions('larger:lots older:', { now });
  assert.equal(bad.conds.length, 0);
  assert.equal(bad.errors.length, 2);
  assert.match(bad.errors[0], /try larger:10mb/);
  // Every condition must hold; a folder has no size.
  const big = { kind: 'larger', value: 100 };
  assert.equal(meets([big], { size: 101, mtime: now }), true);
  assert.equal(meets([big], { size: null, mtime: now }), false);
  assert.equal(meets([{ kind: 'before', value: now }], { size: 1, mtime: now - 1 }), true);
  assert.equal(meets([{ kind: 'after', value: now }, big], { size: 1, mtime: now }), false);
  assert.equal(parseConditions('Larger:1KB', { now }).conds.length, 1, 'the words are read in any case');
});

test('the filter route keeps what meets the words, and says what does not read', async () => {
  await fsp.writeFile(path.join(root, 'docs/big.log'), Buffer.alloc(5000));
  await fsp.writeFile(path.join(root, 'docs/small.log'), 'x');
  const old = path.join(root, 'docs/old.log');
  await fsp.writeFile(old, 'old');
  await fsp.utimes(old, new Date('2020-01-01'), new Date('2020-01-01'));
  await post('/api/names/rebuild', {});
  const names = async (qText) => {
    const r = await post('/api/filter', { q: qText, scope: 'subfolders', folder: '/docs' });
    assert.equal(r.status, 200, r.text);
    return r.json;
  };
  assert.deepEqual((await names('.log larger:1kb')).hits.map((h) => h.name), ['big.log']);
  assert.deepEqual((await names('.log before:2021-01-01')).hits.map((h) => h.name), ['old.log']);
  assert.deepEqual((await names('larger:1kb smaller:10kb')).hits.map((h) => h.name).filter((n) => n.endsWith('.log')), ['big.log'], 'words alone, no name');
  const bad = await names('.log newer:soon');
  assert.equal(bad.ok, false);
  assert.match(bad.error, /not an age/);
});

test('a name that claims a format the bytes do not start with is said too', () => {
  const r = detectType(Buffer.from('not really a pdf'), 'fake.pdf');
  assert.equal(r.agrees, false);
  assert.equal(r.expected, 'PDF document');
  assert.equal(detectType(Buffer.from('hello'), 'notes.txt').agrees, null, 'text named as text is not judged');
  assert.equal(detectType(Buffer.from([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]), 'Thumbs.db').agrees, true, 'Thumbs.db is an OLE file, and .db fits it');
  assert.equal(detectType(Buffer.from('SQLite format 3\x00'), 'app.db').agrees, true, 'and fits SQLite');
  assert.equal(detectType(Buffer.from('plain'), 'cache.db').agrees, null, '.db claims neither, so plain bytes are not judged');
  assert.equal(detectType(Buffer.from('PK\x03\x04............'), 'bundle.zip').agrees, true);
  assert.equal(detectType(Buffer.from('PK\x03\x04....word/...'), 'x.docx').agrees, true);
});

test('a filter pattern that runs away is stopped, and the server answers meanwhile', async () => {
  // Exponential on this name: (a+)+ tries every way of splitting the a's.
  await fsp.writeFile(path.join(root, 'docs', `${'a'.repeat(40)}!`), '');
  await post('/api/names/rebuild', {});
  const t0 = Date.now();
  const slow = post('/api/filter', { q: '^(a+)+$', mode: 'regex', scope: 'subfolders', folder: '/docs' });
  // Asked while the pattern runs: before the fix this waited for it.
  await new Promise((r) => setTimeout(r, 200));
  const t1 = Date.now();
  const health = await get('/api/health');
  assert.equal(health.status, 200);
  assert.ok(Date.now() - t1 < 1000, `another request was answered in ${Date.now() - t1} ms`);
  const r = await slow;
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.ok, false);
  assert.match(r.json.error, /was stopped/);
  // The deadline is 1.5 s; unstopped, this pattern runs for days. A busy CI
  // runner took 5.4 s for the whole request, so the bound only has to tell
  // the two apart.
  assert.ok(Date.now() - t0 < 15000, `stopped at its deadline, in ${Date.now() - t0} ms`);
  // An ordinary pattern still works through the worker.
  const ok = await post('/api/filter', { q: 'lo.$', mode: 'regex', scope: 'subfolders', folder: '/docs' });
  assert.equal(ok.json.ok, true);
  assert.ok(ok.json.hits.some((h) => h.name === 'big.log'));
});
