// The server, over a real socket, on what it does to files.
//
// The other tests of file operations call the engine. These go the way the
// page goes, through the routes, because two of the faults found at 1.7.0 were
// in a route and no test of the engine could have seen them: a rename that
// moved the file to the top folder, and a root that a link led out of.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';
import { Listing } from '../public/js/decode.js';

let server, port, root, base, outsideDir, db, mod;

function call(method, url, body) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path: url, method, headers: { host: `localhost:${port}`, 'content-type': 'application/json' } }, (res) => {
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
const names = (r) => (r.json.names ? r.json.names.split('\n') : []);
const there = (rel) => fs.existsSync(path.join(root, rel));
/** The rows of a listing as the page decodes them. */
function rows(r) {
  const L = new Listing(r.json);
  return Array.from({ length: L.n }, (_, i) => L.get(i));
}

before(async () => {
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-files-'));
  root = path.join(base, 'root');
  outsideDir = path.join(base, 'outside');
  await fsp.mkdir(path.join(root, 'docs/deep'), { recursive: true });
  await fsp.mkdir(outsideDir, { recursive: true });
  await fsp.writeFile(path.join(outsideDir, 'secret.txt'), 'not yours');
  process.env.SIFT_ROOT = root;
  process.env.SIFT_DATA = path.join(base, 'data');
  process.env.PORT = '0';
  // The pass that reads tags back runs when asked, so that a test knows when.
  process.env.SIFT_TAG_SYNC_MS = '0';
  delete process.env.HOST;
  delete process.env.SIFT_ALLOWED_HOSTS;
  mod = await import('../server/index.mjs');
  db = mod.db;
  server = await mod.startServer();
  port = server.address().port;
});

after(async () => {
  await server?.shutdown?.();
  try {
    db?.close();
  } catch {
    /* already closed */
  }
  await fsp.rm(base, { recursive: true, force: true });
});

// ------------------------------------------------------ malformed addresses

test('a malformed address is refused, and the server keeps running', async () => {
  // Until 1.8.0 one of these ended the process, and the Host check let it in
  // from any web page: an <img src="http://localhost:5173/%E0"> was enough.
  const page = await get('/%E0%A4%A');
  assert.equal(page.status, 400);
  const api = await get('/api/sessions/%E0%A4%A');
  assert.equal(api.status, 400);
  const still = await get('/');
  assert.equal(still.status, 200, 'still answering');
});

// ------------------------------------------------------------------ rename

test('a rename keeps the file in its folder', async () => {
  await fsp.writeFile(path.join(root, 'docs/deep/draft.md'), 'x');
  // Exactly what the page sends: the path, and the new name as typed.
  const r = await post('/api/ops', { kind: 'rename', sources: ['/docs/deep/draft.md'], dest: 'final.md' });
  assert.equal(r.status, 200);
  assert.equal(r.json.op.status, 'done');
  assert.ok(there('docs/deep/final.md'), 'renamed where it was');
  assert.ok(!there('final.md'), 'until 1.7.0 it landed here, in the top folder');
  assert.ok(!there('docs/deep/draft.md'));
});

test('a new name is a name', async () => {
  await fsp.writeFile(path.join(root, 'docs/a.md'), 'x');
  for (const dest of ['../a.md', 'deep/a.md', '/a.md', '..', '.', '', 'back\\slash']) {
    const r = await post('/api/ops', { kind: 'rename', sources: ['/docs/a.md'], dest });
    assert.equal(r.status, 400, `"${dest}" is refused as a name`);
  }
  assert.ok(there('docs/a.md'), 'and nothing moved');
});

// ---------------------------------------------------------- tags follow

test('a tagged file renamed through the page shows its tags under the new name', async () => {
  await fsp.writeFile(path.join(root, 'docs/tagged.md'), 'x');
  const made = await post('/api/tags', { path: 'Clients/Acme', color: '#cc3300' });
  const id = made.json.id;
  const a = await post('/api/tags/assign', { path: '/docs/tagged.md', tag_id: id });
  assert.equal(a.status, 200);

  const before = rows(await get(`/api/list?path=${q('/docs')}`)).find((x) => x.name === 'tagged.md');
  assert.deepEqual(before.tags, [id]);

  const r = await post('/api/ops', { kind: 'rename', sources: ['/docs/tagged.md'], dest: 'renamed.md' });
  assert.equal(r.json.op.status, 'done');
  const listing = rows(await get(`/api/list?path=${q('/docs')}`));
  assert.deepEqual(listing.find((x) => x.name === 'renamed.md').tags, [id], 'the row under the new name carries the tag');

  // Moved to another folder, and then deleted and brought back.
  const m = await post('/api/ops', { kind: 'move', sources: ['/docs/renamed.md'], dest: '/docs/deep' });
  assert.equal(m.json.op.status, 'done');
  assert.deepEqual(rows(await get(`/api/list?path=${q('/docs/deep')}`)).find((x) => x.name === 'renamed.md').tags, [id]);
  const d = await post('/api/ops', { kind: 'delete', sources: ['/docs/deep/renamed.md'] });
  assert.equal(d.json.op.status, 'done');
  const listed = await get('/api/tags/assignments');
  assert.equal(listed.json.assignments.some((x) => x.tag_path === 'Clients/Acme'), false, 'a file in the recycle area is not in the list of tagged files');
  const u = await post(`/api/undo/${d.json.op.id}`);
  assert.equal(u.json.fully_undone, true);
  assert.deepEqual(rows(await get(`/api/list?path=${q('/docs/deep')}`)).find((x) => x.name === 'renamed.md').tags, [id], 'restored with its tag');
  assert.deepEqual((await get('/api/tags/assignments')).json.assignments.map((x) => x.path), ['/docs/deep/renamed.md']);
});

test('a file another program moved has its tags once they are read back, and a deleted tag stays deleted', async (t) => {
  await fsp.writeFile(path.join(root, 'docs/foreign.md'), 'x');
  const id = (await post('/api/tags', { path: 'Moved/By hand' })).json.id;
  const a = await post('/api/tags/assign', { path: '/docs/foreign.md', tag_id: id });
  if (!a.json.portable) return t.skip(`this volume will not hold the copy in the file: ${a.json.portable_note}`);
  await fsp.rename(path.join(root, 'docs/foreign.md'), path.join(root, 'elsewhere.md'));

  const r = await post('/api/tags/reconcile', {});
  assert.equal(r.status, 200);
  assert.equal(r.json.adopted, 1);
  assert.equal(r.json.missing, 1);
  assert.deepEqual(rows(await get(`/api/list?path=${q('/')}`)).find((x) => x.name === 'elsewhere.md').tags, [id]);
  assert.equal((await post('/api/tags/reconcile', { forget: true })).json.forgotten, 1);

  const del = await call('DELETE', `/api/tags/${id}`);
  assert.equal(del.json.files, 1);
  const again = await post('/api/tags/reconcile', {});
  assert.equal(again.json.adopted, 0, 'the file no longer names the tag');
  assert.equal(again.json.tags.some((x) => x.path === 'Moved/By hand'), false);
  const last = (await get('/api/tags/sync')).json.last;
  assert.equal(last.trigger, 'asked');
  assert.equal(last.reason, null, 'and nothing stopped the files being read');
});

test('taking the last tag off a file that cannot be written to is not undone by the file', async (t) => {
  await fsp.writeFile(path.join(root, 'docs/locked.md'), 'x');
  const id = (await post('/api/tags', { path: 'Locked' })).json.id;
  const a = await post('/api/tags/assign', { path: '/docs/locked.md', tag_id: id });
  if (!a.json.portable) return t.skip('this volume will not hold the copy in the file');
  await fsp.chmod(path.join(root, 'docs/locked.md'), 0o444);
  const r = await post('/api/tags/assign', { path: '/docs/locked.md', tag_id: id, remove: true });
  await fsp.chmod(path.join(root, 'docs/locked.md'), 0o644);
  if (r.json.portable) return t.skip('nothing stops this user writing to a read-only file');
  assert.deepEqual(r.json.tags, [], 'the tag is off, in the database');

  const pass = await post('/api/tags/reconcile', {});
  assert.equal(pass.json.adopted, 0, 'the copy the file still carries is not read back');
  assert.deepEqual(rows(await get(`/api/list?path=${q('/docs')}`)).find((x) => x.name === 'locked.md').tags, null);
  assert.equal(pass.json.repaired, 1, 'and now that the file can be written, its copy is put right');
});

test('with the pass left on, a file moved by hand in the folder on screen shows its tags unasked', async (t) => {
  // Its own server, in its own process: this one was started with the pass off.
  const { spawn } = await import('node:child_process');
  const own = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-bg-'));
  const ownRoot = path.join(own, 'root');
  await fsp.mkdir(path.join(ownRoot, 'in'), { recursive: true });
  await fsp.writeFile(path.join(ownRoot, 'in/a.md'), 'x');
  const env = { ...process.env, SIFT_ROOT: ownRoot, SIFT_DATA: path.join(own, 'data'), PORT: '0' };
  delete env.SIFT_TAG_SYNC_MS;
  const child = spawn(process.execPath, ['--no-warnings=ExperimentalWarning', path.resolve('server/index.mjs')], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  try {
    const at = await new Promise((resolve, reject) => {
      let out = '';
      child.stdout.on('data', (d) => {
        out += d;
        const m = /listening on (http:\/\/[^\s]+)/.exec(out);
        if (m) resolve(m[1]);
      });
      child.on('exit', (code) => reject(new Error(`the server stopped (${code}): ${out}`)));
      setTimeout(() => reject(new Error(`the server did not start: ${out}`)), 15000).unref();
    });
    const api = async (method, url, body) =>
      (await fetch(at + url, { method, headers: { 'content-type': 'application/json' }, body: body ? JSON.stringify(body) : undefined })).json();
    const id = (await api('POST', '/api/tags', { path: 'Unasked' })).id;
    const a = await api('POST', '/api/tags/assign', { path: '/in/a.md', tag_id: id });
    if (!a.portable) return t.skip('this volume will not hold the copy in the file');
    const first = await api('GET', `/api/list?path=${q('/in')}`); // the folder on screen is the one watched
    if (!first.watch?.watching) return t.skip('this folder cannot be watched here');
    const before = (await api('GET', '/api/health')).tags_rev;

    await fsp.rename(path.join(ownRoot, 'in/a.md'), path.join(ownRoot, 'in/b.md'));

    const deadline = Date.now() + 12000;
    let rev = before;
    while (rev === before && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 150));
      rev = (await api('GET', '/api/health')).tags_rev;
    }
    assert.notEqual(rev, before, 'the page is told the tags changed, without having asked for a pass');
    const sync = await api('GET', '/api/tags/sync');
    assert.equal(sync.last.trigger, 'folder changed');
    assert.equal(sync.last.adopted, 1);
    const listing = rows({ json: await api('GET', `/api/list?path=${q('/in')}`) });
    assert.deepEqual(listing.find((x) => x.name === 'b.md').tags, [id]);
  } finally {
    child.kill();
    await new Promise((resolve) => child.once('exit', resolve));
    await fsp.rm(own, { recursive: true, force: true });
  }
});

// ------------------------------------------------------------------- links

test('a link that leads out of the root is an entry and not a door', async (t) => {
  try {
    await fsp.symlink(outsideDir, path.join(root, 'way-out'));
    await fsp.symlink(path.join(outsideDir, 'secret.txt'), path.join(root, 'secret-link.txt'));
    await fsp.symlink(path.join(root, 'docs'), path.join(root, 'docs-link'));
    await fsp.symlink(path.join(base, 'nowhere'), path.join(root, 'dangling'));
  } catch (e) {
    return t.skip(`links cannot be made here: ${e.code}`);
  }
  // It is listed, as a link.
  const top = rows(await get(`/api/list?path=${q('/')}`));
  for (const n of ['way-out', 'secret-link.txt', 'docs-link', 'dangling']) {
    assert.equal(top.find((x) => x.name === n)?.link, true, `${n} is shown as a link`);
  }

  // Nothing is read, listed or written through it.
  for (const url of [
    `/api/list?path=${q('/way-out')}`,
    `/api/file?path=${q('/way-out/secret.txt')}`,
    `/api/file?path=${q('/secret-link.txt')}`,
    `/api/tree?path=${q('/way-out')}`,
  ]) {
    const r = await get(url);
    assert.equal(r.status, 403, url);
    assert.doesNotMatch(r.text, /not yours/);
  }
  assert.equal((await post('/api/mkdir', { parent: '/way-out', name: 'made' })).status, 403);
  assert.ok(!fs.existsSync(path.join(outsideDir, 'made')));
  await fsp.writeFile(path.join(root, 'docs/mine.md'), 'mine');
  assert.equal((await post('/api/ops', { kind: 'copy', sources: ['/docs/mine.md'], dest: '/way-out' })).status, 403);
  assert.equal((await post('/api/ops', { kind: 'move', sources: ['/docs/mine.md'], dest: '/way-out' })).status, 403);
  assert.deepEqual(fs.readdirSync(outsideDir), ['secret.txt'], 'nothing arrived outside');
  assert.equal((await post('/api/ops', { kind: 'delete', sources: ['/way-out/secret.txt'] })).status, 403);
  assert.ok(fs.existsSync(path.join(outsideDir, 'secret.txt')), 'and nothing left it');
  assert.equal((await post('/api/tags/assign', { path: '/secret-link.txt', tag_id: 1 })).status, 403);
  assert.equal((await post('/api/mkdir', { parent: '/dangling', name: 'x' })).status, 403, 'a link to nowhere is not written through');

  // A folder that holds a link is zipped without it: followed, the archive
  // would hold what the link points at.
  await fsp.mkdir(path.join(root, 'zipme'));
  await fsp.writeFile(path.join(root, 'zipme/inside.txt'), 'inside');
  await fsp.symlink(path.join(outsideDir, 'secret.txt'), path.join(root, 'zipme/leak.txt'));
  await fsp.symlink(outsideDir, path.join(root, 'zipme/leakdir'));
  const z = await post('/api/archive/create', { sources: ['/zipme'], dest: '/zipped.zip' });
  assert.equal(z.status, 200, z.text);
  const zipped = fs.readFileSync(path.join(root, 'zipped.zip')).toString('latin1');
  assert.match(zipped, /zipme\/inside\.txt/);
  assert.doesNotMatch(zipped, /leak/, 'neither link is in the archive');
  await fsp.rm(path.join(root, 'zipme'), { recursive: true });
  await fsp.rm(path.join(root, 'zipped.zip'));

  // A link to somewhere inside the root is followed: that is all inside.
  assert.equal((await get(`/api/list?path=${q('/docs-link')}`)).status, 200);

  // The link itself can be renamed and deleted, and what it points at is untouched.
  const rn = await post('/api/ops', { kind: 'rename', sources: ['/way-out'], dest: 'exit' });
  assert.equal(rn.json?.op?.status, 'done');
  assert.ok(fs.lstatSync(path.join(root, 'exit')).isSymbolicLink());
  const rm = await post('/api/ops', { kind: 'delete', sources: ['/exit'] });
  assert.equal(rm.json?.op?.status, 'done');
  assert.ok(!fs.existsSync(path.join(root, 'exit')));
  assert.equal(fs.readFileSync(path.join(outsideDir, 'secret.txt'), 'utf8'), 'not yours');
  for (const n of ['secret-link.txt', 'docs-link', 'dangling']) await fsp.rm(path.join(root, n));
});

// ------------------------------------------------------------------ hidden

test('names that begin with a dot are left out until asked for', async () => {
  await fsp.mkdir(path.join(root, 'h/.config'), { recursive: true });
  await fsp.writeFile(path.join(root, 'h/.env'), 'x');
  await fsp.writeFile(path.join(root, 'h/seen.md'), 'x');
  await fsp.writeFile(path.join(root, 'h/not.hidden'), 'x');

  let r = await get(`/api/list?path=${q('/h')}`);
  assert.deepEqual(names(r).sort(), ['not.hidden', 'seen.md']);
  assert.equal(r.json.counts.hidden, 2, 'and the listing says how many it left out');
  assert.equal(r.json.counts.entries, 2);
  assert.deepEqual((await get(`/api/tree?path=${q('/h')}`)).json.children.map((c) => c.name), []);

  assert.deepEqual(names(await get(`/api/list?path=${q('/h')}&hidden=1`)).sort(), ['.config', '.env', 'not.hidden', 'seen.md'], 'this once');

  await post('/api/settings', { show_hidden: true });
  r = await get(`/api/list?path=${q('/h')}`);
  assert.deepEqual(names(r).sort(), ['.config', '.env', 'not.hidden', 'seen.md']);
  assert.equal(r.json.counts.hidden, 0);
  assert.deepEqual((await get(`/api/tree?path=${q('/h')}`)).json.children.map((c) => c.name), ['.config']);
  assert.equal((await get('/api/bootstrap')).json.settings.show_hidden, true);
  await post('/api/settings', { show_hidden: false });
  assert.deepEqual(names(await get(`/api/list?path=${q('/h')}`)).sort(), ['not.hidden', 'seen.md']);
});

// ------------------------------------------------------------ recycle area

test('the recycle area says what it holds, and is emptied only when asked', async () => {
  // Start from an empty one, whatever the tests above left.
  await post('/api/trash/empty', {});
  assert.equal((await get('/api/trash')).json.deletions, 0);

  await fsp.mkdir(path.join(root, 'bin/folder'), { recursive: true });
  await fsp.writeFile(path.join(root, 'bin/one.md'), '12345');
  await fsp.writeFile(path.join(root, 'bin/folder/two.md'), '1234567');
  await fsp.writeFile(path.join(root, 'bin/three.md'), '1');
  const id = (await post('/api/tags', { path: 'Binned' })).json.id;
  await post('/api/tags/assign', { path: '/bin/one.md', tag_id: id });

  const d1 = await post('/api/ops', { kind: 'delete', sources: ['/bin/one.md', '/bin/folder'] });
  const d2 = await post('/api/ops', { kind: 'delete', sources: ['/bin/three.md'] });
  assert.equal(d1.json.op.status, 'done');
  let info = (await get('/api/trash')).json;
  assert.equal(info.deletions, 2);
  assert.equal(info.files, 3);
  assert.equal(info.bytes, 13);
  assert.ok(info.dir.endsWith('.sift-trash'));

  // Nothing here is thirty days old.
  const old = (await post('/api/trash/empty', { older_than_days: 30 })).json;
  assert.equal(old.removed, 0);
  assert.equal(old.kept, 2);
  assert.equal((await get('/api/trash')).json.files, 3);

  const all = (await post('/api/trash/empty', {})).json;
  assert.equal(all.removed, 2);
  assert.equal(all.files, 3);
  assert.equal(all.bytes, 13);
  info = (await get('/api/trash')).json;
  assert.equal(info.deletions, 0);
  assert.deepEqual(fs.readdirSync(info.dir), [], 'the files are gone from the disk');
  assert.equal(db.prepare('SELECT COUNT(*) n FROM tag_assign WHERE tag_id = ?').get(id).n, 0, 'and so is what was recorded for them');

  // The deletions can no longer be undone, and say why.
  const undo = await post(`/api/undo/${d2.json.op.id}`);
  assert.ok(!there('bin/three.md'));
  assert.notEqual(undo.json.fully_undone, true);
  const steps = db.prepare("SELECT status, blocked_reason FROM undo_step WHERE op_id IN (?, ?)").all(d1.json.op.id, d2.json.op.id);
  assert.equal(steps.length, 3);
  for (const s of steps) {
    assert.equal(s.status, 'blocked');
    assert.match(s.blocked_reason, /recycle area was emptied/);
  }
});

// ------------------------------------------------------------------ bytes

test('bytes are read in windows, and never past the end or outside the root', async () => {
  const body = Buffer.from(Array.from({ length: 300 }, (_, i) => i & 0xff));
  await fsp.writeFile(path.join(root, 'docs/blob.bin'), body);
  const r = await get(`/api/bytes?path=${q('/docs/blob.bin')}&offset=250&length=100`);
  assert.equal(r.status, 200);
  assert.equal(r.json.size, 300);
  assert.equal(r.json.length, 50, 'cut at the end of the file');
  assert.deepEqual([...Buffer.from(r.json.data, 'base64')], [...body.subarray(250)]);
  const big = await get(`/api/bytes?path=${q('/docs/blob.bin')}&length=99999999`);
  assert.equal(big.json.length, 300, 'and at 64 KiB, which this file is under');
  const past = await get(`/api/bytes?path=${q('/docs/blob.bin')}&offset=1000`);
  assert.equal(past.json.length, 0);
  const out = await get(`/api/bytes?path=${q(path.join(outsideDir, 'secret.txt'))}`);
  assert.equal(out.status, 403);
  const dir = await get(`/api/bytes?path=${q('/docs')}`);
  assert.equal(dir.status, 400);
});
