// Encryption with a password: a round trip gives back the same bytes, a
// wrong password or a changed byte keeps nothing, and the password is not
// kept anywhere.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';
import { encryptFile, decryptFile, decryptedName, isSiftEncrypted, checkPassword } from '../server/lib/crypt.mjs';

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'sift-crypt-'));
const PW = 'correct horse battery';

test('encrypted and decrypted, the bytes come back the same', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const body = Buffer.from(Array.from({ length: 3_000_000 }, (_, i) => (i * 31) & 0xff));
  const src = path.join(dir, 'secret.bin');
  fs.writeFileSync(src, body);
  const e = await encryptFile(src, path.join(dir, 'secret.bin.enc'), PW);
  const enc = fs.readFileSync(e.target);
  assert.ok(isSiftEncrypted(enc));
  assert.equal(enc.length, body.length + 8 + 4 + 16 + 12 + 16);
  assert.ok(!enc.includes(body.subarray(1000, 1064)), 'none of the original shows through');
  assert.deepEqual(fs.readFileSync(src), body, 'the original is untouched');
  const d = await decryptFile(e.target, path.join(dir, 'back.bin'), PW);
  assert.deepEqual(fs.readFileSync(d.target), body);
  // The same file encrypted twice is two different files: a new salt and nonce.
  const e2 = await encryptFile(src, path.join(dir, 'again.enc'), PW);
  assert.notDeepEqual(fs.readFileSync(e2.target).subarray(0, 64), enc.subarray(0, 64));
});

test('a wrong password, or a changed byte anywhere, keeps nothing', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const src = path.join(dir, 'a.txt');
  fs.writeFileSync(src, 'the words');
  const { target } = await encryptFile(src, path.join(dir, 'a.txt.enc'), PW);
  await assert.rejects(decryptFile(target, path.join(dir, 'out.txt'), 'not the password'), (e) => e.badPassword === true);
  const bytes = fs.readFileSync(target);
  for (const at of [9 /* the scrypt cost in the header */, 20 /* the salt */, bytes.length - 20 /* the text */, bytes.length - 1 /* the tag */]) {
    const bad = Buffer.from(bytes);
    bad[at] ^= 0x01;
    const p = path.join(dir, `bad-${at}.enc`);
    fs.writeFileSync(p, bad);
    await assert.rejects(decryptFile(p, path.join(dir, `out-${at}.txt`), PW), `a byte changed at ${at}`);
  }
  assert.deepEqual(fs.readdirSync(dir).filter((n) => n.startsWith('out') || n.includes('decrypting')), [], 'no output, and no temporary file');
});

test('what is not Sift\'s, a name that is taken, and a short password are refused', async (t) => {
  const dir = tmp();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const src = path.join(dir, 'a.txt');
  fs.writeFileSync(src, 'x'.repeat(100));
  await assert.rejects(decryptFile(src, path.join(dir, 'o'), PW), /not a file Sift encrypted/);
  fs.writeFileSync(path.join(dir, 'taken.enc'), 'mine');
  await assert.rejects(encryptFile(src, path.join(dir, 'taken.enc'), PW), (e) => e.status === 409);
  assert.equal(fs.readFileSync(path.join(dir, 'taken.enc'), 'utf8'), 'mine');
  assert.equal(checkPassword('short').ok, false);
  assert.equal(decryptedName('report.pdf.enc'), 'report.pdf');
  assert.equal(decryptedName('blob'), 'blob.decrypted');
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

before(async () => {
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-cryptr-'));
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

test('through the queue: encrypt, decrypt, undo, and the password kept nowhere', async () => {
  const PASS = 'a password nobody should find 7f3a';
  await fsp.writeFile(path.join(root, 'docs/plan.md'), 'quarterly plan');
  const e = await post('/api/encrypt', { path: '/docs/plan.md', password: PASS });
  assert.equal(e.status, 200, e.text);
  assert.equal(e.json.op.status, 'done', e.json.op.error);
  assert.deepEqual(e.json.made, ['/docs/plan.md.enc']);
  assert.equal((await post('/api/encrypt', { path: '/docs/plan.md', password: 'short' })).status, 400);
  assert.equal((await post('/api/encrypt', { path: '/docs/plan.md', password: PASS })).status, 409, 'plan.md.enc is taken now');
  const wrong = await post('/api/decrypt', { path: '/docs/plan.md.enc', password: 'wrong password!', name: 'plan-back.md' });
  assert.equal(wrong.json.op.status, 'failed');
  assert.match(wrong.json.op.error, /password is wrong/);
  assert.ok(!fs.existsSync(path.join(root, 'docs/plan-back.md')));
  const d = await post('/api/decrypt', { path: '/docs/plan.md.enc', password: PASS, name: 'plan-back.md' });
  assert.equal(d.json.op.status, 'done', d.json.op.error);
  assert.equal(await fsp.readFile(path.join(root, 'docs/plan-back.md'), 'utf8'), 'quarterly plan');
  // Nowhere a person or a program could read it back: not in the history,
  // not in the live list, not in the database file.
  const hist = await get('/api/ops/history?limit=20');
  assert.ok(!hist.text.includes(PASS), 'not in the operation history');
  assert.ok(!(await get('/api/ops/live')).text.includes(PASS), 'not in the live list');
  const dbBytes = fs.readFileSync(path.join(base, 'data', 'sift.db'));
  const wal = fs.existsSync(path.join(base, 'data', 'sift.db-wal')) ? fs.readFileSync(path.join(base, 'data', 'sift.db-wal')) : Buffer.alloc(0);
  assert.ok(!dbBytes.includes(PASS) && !wal.includes(PASS), 'not in the database');
  await post(`/api/undo/${d.json.op.id}`);
  assert.ok(!fs.existsSync(path.join(root, 'docs/plan-back.md')));
  assert.ok(fs.existsSync(path.join(root, 'docs/plan.md')), 'the original was never touched');
});
