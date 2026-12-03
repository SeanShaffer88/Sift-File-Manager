import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { previewKind, previewInfo } from '../server/lib/preview.mjs';
import { planAddress, launchProgram, expandPlace } from '../server/lib/launch.mjs';
import { recordPick, suggestByFrecency, frecencyScore } from '../server/lib/frecency.mjs';
import { openDb } from '../server/lib/db.mjs';

test('preview kinds cover the DirectLook families', () => {
  assert.equal(previewKind('photo.JPG'), 'image');
  assert.equal(previewKind('clip.mp4'), 'video');
  assert.equal(previewKind('song.flac'), 'audio');
  assert.equal(previewKind('notes.md'), 'text');
  assert.equal(previewKind('code.rs'), 'text');
  assert.equal(previewKind('pack.zip'), 'archive');
  assert.equal(previewKind('pack.tar.gz'), 'archive');
  assert.equal(previewKind('mystery.bin'), 'other');
});

test('preview info stats the file and names its kind', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-preview-'));
  const f = path.join(dir, 'a.txt');
  fs.writeFileSync(f, 'hello');
  const info = await previewInfo(f);
  assert.equal(info.kind, 'text');
  assert.equal(info.size, 5);
  fs.rmSync(dir, { recursive: true, force: true });
});

test('address bar: an existing place wins over a program word', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-launch-'));
  fs.mkdirSync(path.join(dir, 'code'));
  const plan = await planAddress('code', { root: dir, cwd: dir, platform: 'linux' });
  assert.equal(plan.kind, 'place');
  fs.rmSync(dir, { recursive: true, force: true });
});

test('address bar: a known program plans with an argument array, no shell', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-launch-'));
  const plan = await planAddress('code .', { root: dir, cwd: dir, platform: 'linux' });
  assert.equal(plan.kind, 'program');
  assert.equal(plan.program, 'code');
  assert.deepEqual(plan.args, ['.']);
  let spawned = null;
  await launchProgram(plan, { platform: 'linux', spawnImpl: (prog, args, opts) => { spawned = { prog, args, opts }; return { unref() {} }; } });
  assert.equal(spawned.opts.shell, false);
  assert.deepEqual(spawned.args, ['.']);
  fs.rmSync(dir, { recursive: true, force: true });
});

test('address bar: a program that is not installed is an answer, not the end of the server', async () => {
  // Spawned for real: the 'error' it emits used to have no listener, and an
  // unheard 'error' ends the Node process.
  const plan = { kind: 'program', program: 'sift-no-such-program-x9', args: [], cwd: null };
  await assert.rejects(launchProgram(plan), (e) => e.status === 400 && /not installed/.test(e.message));
});

test('address bar: a batch file on Windows goes through cmd.exe, and only with plain arguments', async () => {
  const plan = { kind: 'program', program: 'code.cmd', args: ['.'], cwd: null };
  let spawned = null;
  const spawnImpl = (prog, args, opts) => { spawned = { prog, args, opts }; return { unref() {} }; };
  await launchProgram(plan, { platform: 'win32', spawnImpl });
  assert.equal(spawned.opts.shell, true, 'Node refuses a .cmd without a shell (EINVAL)');
  for (const bad of ['a&calc', 'x|y', '>out', '%PATH%', '"q', '^a', '!v!', '(x)']) {
    spawned = null;
    await assert.rejects(launchProgram({ ...plan, args: [bad] }, { platform: 'win32', spawnImpl }), (e) => e.status === 400, bad);
    assert.equal(spawned, null, `${bad} was not started`);
  }
  // Not a batch file: no shell, whatever the arguments.
  await launchProgram({ ...plan, program: 'pwsh.exe', args: ['a&b'] }, { platform: 'win32', spawnImpl });
  assert.equal(spawned.opts.shell, false);
});

test('address bar: %VAR% expands before the place check', () => {
  assert.equal(expandPlace('%HOME%\\x', { env: { HOME: 'C:\\Users\\a' } }), 'C:\\Users\\a\\x');
});

test('frecency ranks a repeat pick for the same prefix first', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-frec-'));
  const db = openDb(path.join(dir, 't.db'));
  const now = Date.now();
  recordPick(db, { item: '/Clients/Acme/invoice.md', query: 'inv', ts: now });
  recordPick(db, { item: '/Clients/Acme/invoice.md', query: 'inv', ts: now });
  recordPick(db, { item: '/Clients/Beta/inventory.md', query: 'inv', ts: now - 40 * 86400000 });
  const out = suggestByFrecency(db, 'inv', { now });
  assert.equal(out[0].item, '/Clients/Acme/invoice.md');
  assert.ok(frecencyScore(2, now, now) > frecencyScore(1, now - 40 * 86400000, now));
  db.close();
  fs.rmSync(dir, { recursive: true, force: true });
});
