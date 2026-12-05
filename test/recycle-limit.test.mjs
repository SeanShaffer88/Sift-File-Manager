// The recycle area's limit: off unless set; then the oldest deletions go
// first until what is left fits, and those deletions can no longer be undone.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';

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
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-rlim-'));
  root = path.join(base, 'root');
  await fsp.mkdir(root, { recursive: true });
  process.env.SIFT_ROOT = root;
  process.env.SIFT_DATA = path.join(base, 'data');
  process.env.PORT = '0';
  process.env.SIFT_TAG_SYNC_MS = '0';
  process.env.SIFT_TOKEN = 'a-token-for-the-tests-only';
  delete process.env.HOST;
  delete process.env.SIFT_ALLOWED_HOSTS;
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

/** Delete a new file of `size` bytes, as a person would; returns the op. */
async function deleteOne(name, size) {
  await fsp.writeFile(path.join(root, name), Buffer.alloc(size, 1));
  const r = await post('/api/ops', { kind: 'delete', sources: [`/${name}`] });
  assert.equal(r.json.op.status, 'done', r.text);
  return r.json.op;
}

test('with no limit nothing is removed; with one, the oldest go first until the rest fits', async () => {
  const first = await deleteOne('old.bin', 600_000);
  await new Promise((r) => setTimeout(r, 30));
  await deleteOne('mid.bin', 600_000);
  await new Promise((r) => setTimeout(r, 30));
  await deleteOne('new.bin', 600_000);
  assert.equal((await get('/api/trash')).json.deletions, 3);
  assert.equal((await mod.ops.trimTrash({})).removed, 0, 'no limit, nothing done');
  // 1.3 MB: the newest two fit, the oldest does not.
  const set = await post('/api/trash/limit', { days: 0, gb: 1.3 / 1024 });
  assert.equal(set.status, 200, set.text);
  assert.equal(set.json.applied.removed, 1);
  const t = (await get('/api/trash')).json;
  assert.equal(t.deletions, 2);
  // The deletion that went cannot be undone any more, and says why.
  const undo = await post(`/api/undo/${first.id}`);
  assert.equal(undo.json.applied?.length ?? 0, 0);
  assert.ok(!fs.existsSync(path.join(root, 'old.bin')));
  await post('/api/trash/limit', { days: 0, gb: 0 });
});

test('by age: deletions older than the limit go, newer ones stay', async () => {
  const before = (await get('/api/trash')).json.deletions;
  await deleteOne('recent.bin', 10);
  const r = await mod.ops.trimTrash({ maxAgeMs: 86400e3, now: Date.now() + 2 * 86400e3 });
  assert.equal(r.removed, before + 1, 'seen from two days on, all of them are past a day');
  assert.equal((await mod.ops.trimTrash({ maxAgeMs: 86400e3 })).removed, 0, 'and from now, nothing is');
});

test('a limit out of range is refused', async () => {
  assert.equal((await post('/api/trash/limit', { days: -1, gb: 0 })).status, 400);
  assert.equal((await post('/api/trash/limit', { days: 99999, gb: 0 })).status, 400);
  assert.deepEqual((await get('/api/trash/limit')).json, { days: 0, gb: 0 });
});
