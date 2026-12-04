// Two folders compared, a plan to make them agree, and the sync itself:
// what would be replaced or removed goes to the recycle area first, and the
// whole sync can be undone.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';
import { compareFolders, planSync } from '../server/lib/foldercompare.mjs';

function write(base, rel, body, mtime) {
  const p = path.join(base, ...rel.split('/'));
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, body);
  if (mtime) fs.utimesSync(p, mtime / 1000, mtime / 1000);
}
const OLD = Date.UTC(2024, 0, 1);
const NEW = Date.UTC(2025, 0, 1);

function pair() {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-sync-'));
  const L = path.join(base, 'L');
  const R = path.join(base, 'R');
  write(L, 'same.txt', 'same', OLD);
  write(R, 'same.txt', 'same', OLD);
  write(L, 'changed.txt', 'new words', NEW);
  write(R, 'changed.txt', 'old', OLD);
  write(L, 'only-left.txt', 'L', OLD);
  write(R, 'only-right.txt', 'R', OLD);
  write(L, 'dir/deep/a.txt', 'a', OLD);
  write(R, 'clash', 'a file here', OLD);
  write(L, 'clash/inner.txt', 'a folder there', OLD);
  return { base, L, R };
}

test('a compare says what is where, and which side is newer', async (t) => {
  const { base, L, R } = pair();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  const cmp = await compareFolders(L, R);
  const by = Object.fromEntries(cmp.rows.map((r) => [r.rel, r]));
  assert.equal(by['same.txt'].status, 'same');
  assert.equal(by['changed.txt'].status, 'different');
  assert.equal(by['changed.txt'].newer, 'left');
  assert.equal(by['only-left.txt'].status, 'left');
  assert.equal(by['only-right.txt'].status, 'right');
  assert.equal(by['dir'].status, 'left');
  assert.equal(by['dir/deep/a.txt'].status, 'left');
  assert.equal(by['clash'].status, 'type');
  // Same size and date, different bytes: only a hash compare can tell.
  write(L, 'twin.txt', 'abcd', OLD);
  write(R, 'twin.txt', 'wxyz', OLD);
  assert.equal((await compareFolders(L, R)).rows.find((r) => r.rel === 'twin.txt').status, 'same');
  assert.equal((await compareFolders(L, R, { content: 'hash' })).rows.find((r) => r.rel === 'twin.txt').status, 'different');
});

test('the plan copies what is missing, replaces what differs, and leaves clashes to a person', async (t) => {
  const { base, L, R } = pair();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  const cmp = await compareFolders(L, R);
  const one = planSync(cmp, { direction: 'to-right' });
  const acts = Object.fromEntries(one.steps.map((s) => [s.rel, s.action]));
  assert.deepEqual(acts, { 'changed.txt': 'replace', dir: 'copy', 'only-left.txt': 'copy' });
  assert.ok(!('dir/deep/a.txt' in acts), 'a folder copied whole takes what is in it');
  assert.ok(one.skipped.some((s) => s.rel === 'clash'));
  assert.ok(one.skipped.some((s) => s.rel === 'only-right.txt'), 'extras stay unless asked');
  const strict = planSync(cmp, { direction: 'to-right', removeExtra: true });
  assert.equal(strict.steps.find((s) => s.rel === 'only-right.txt').action, 'recycle');
  const both = planSync(cmp, { direction: 'both' });
  assert.equal(both.steps.find((s) => s.rel === 'only-right.txt').from, 'right');
  assert.equal(both.steps.find((s) => s.rel === 'changed.txt').from, 'left', 'the newer wins');
  const ticked = planSync(cmp, { direction: 'to-right', only: ['only-left.txt'] });
  assert.deepEqual(ticked.steps.map((s) => s.rel), ['only-left.txt']);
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
const post = (url, body = {}) => call('POST', url, body);

before(async () => {
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-syncr-'));
  root = path.join(base, 'root');
  await fsp.mkdir(root, { recursive: true });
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

test('a sync replaces through the recycle area, and undo puts both sides back', async () => {
  const L = path.join(root, 'L');
  const R = path.join(root, 'R');
  write(L, 'changed.txt', 'new words', NEW);
  write(R, 'changed.txt', 'old', OLD);
  write(L, 'only-left.txt', 'L', OLD);
  write(R, 'only-right.txt', 'R', OLD);
  write(L, 'dir/deep/a.txt', 'a', OLD);
  const cmp = await post('/api/compare-folders', { left: '/L', right: '/R' });
  assert.equal(cmp.status, 200, cmp.text);
  assert.equal(cmp.json.counts.different, 1);
  const plan = await post('/api/sync/plan', { left: '/L', right: '/R', direction: 'to-right', remove_extra: true });
  assert.equal(plan.json.steps.length, 4);
  const run = await post('/api/sync', { left: '/L', right: '/R', direction: 'to-right', remove_extra: true });
  assert.equal(run.status, 200, run.text);
  assert.equal(run.json.op.status, 'done', run.json.op.error);
  assert.equal(fs.readFileSync(path.join(R, 'changed.txt'), 'utf8'), 'new words');
  assert.ok(fs.existsSync(path.join(R, 'dir/deep/a.txt')));
  assert.ok(!fs.existsSync(path.join(R, 'only-right.txt')), 'the extra went to the recycle area');
  const trash = await call('GET', '/api/trash');
  assert.equal(trash.json.files, 2, 'the recycle area counts what the sync sent it: the extra, and the replaced file');
  const again = await post('/api/compare-folders', { left: '/L', right: '/R' });
  assert.deepEqual([again.json.counts.left, again.json.counts.right, again.json.counts.different], [0, 0, 0], 'the folders agree');
  const undo = await post(`/api/undo/${run.json.op.id}`);
  assert.equal(undo.status, 200, undo.text);
  assert.equal(fs.readFileSync(path.join(R, 'changed.txt'), 'utf8'), 'old', 'the replaced file came back');
  assert.ok(fs.existsSync(path.join(R, 'only-right.txt')), 'the recycled file came back');
  assert.ok(!fs.existsSync(path.join(R, 'dir')), 'the copied folder went');
});

test('folders inside each other, and nothing to do, are said', async () => {
  write(path.join(root, 'A'), 'x.txt', 'x', OLD);
  fs.mkdirSync(path.join(root, 'A', 'sub'), { recursive: true });
  assert.equal((await post('/api/compare-folders', { left: '/A', right: '/A/sub' })).status, 400);
  write(path.join(root, 'B'), 'x.txt', 'x', OLD);
  const r = await post('/api/sync', { left: '/A', right: '/B', direction: 'to-right', only: ['x.txt'] });
  assert.equal(r.json.accepted, false);
});
