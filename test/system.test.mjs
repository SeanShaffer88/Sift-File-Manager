// The machine, its drives, and disk cleanup: read from Node itself, and
// cleanup only finds, inside the folder it is given.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { machine, cpuUse, drives, space, findCleanup } from '../server/lib/system.mjs';

test('the machine is described, and processor use needs two samples', async () => {
  const m = machine();
  assert.ok(m.cpu.count >= 1);
  assert.ok(m.memory.total > m.memory.free && m.memory.free >= 0);
  // Busy for a moment, then asked again: a number between 0 and 1.
  const until = Date.now() + 120;
  while (Date.now() < until) Math.sqrt(Math.random());
  const u = cpuUse();
  assert.ok(u === null || (u >= 0 && u <= 1), String(u));
});

test('the drives answer with their size and free space', async () => {
  const list = await drives({ root: os.tmpdir() });
  assert.ok(list.length >= 1);
  for (const d of list) assert.ok(d.total > 0 && d.free >= 0 && d.free <= d.total, d.name);
  assert.ok(list.some((d) => d.holds_root) || process.platform !== 'win32', 'the drive with the root is marked');
  const s = await space(os.tmpdir());
  assert.ok(s.total > 0);
});

test('cleanup finds leftovers, empty folders and large old files, and removes nothing', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-clean-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const w = (rel, body = 'x') => {
    fs.mkdirSync(path.dirname(path.join(root, rel)), { recursive: true });
    fs.writeFileSync(path.join(root, rel), body);
  };
  w('docs/report.docx');
  w('docs/~$report.docx');
  w('docs/cache.tmp');
  w('pics/Thumbs.db');
  w('pics/desktop.ini', '[.ShellClassInfo]');
  w('dl/movie.mp4.crdownload');
  w('old/archive.bin', Buffer.alloc(2048));
  fs.utimesSync(path.join(root, 'old/archive.bin'), new Date('2020-01-01'), new Date('2020-01-01'));
  w('new/fresh.bin', Buffer.alloc(2048));
  fs.mkdirSync(path.join(root, 'empty/inner/deeper'), { recursive: true });
  w('.git/objects/x.tmp');
  const r = await findCleanup(root, { largeBytes: 1024, olderThanMs: 365 * 86400e3 });
  const got = Object.fromEntries(r.items.map((i) => [path.relative(root, i.path).split(path.sep).join('/'), i.kind]));
  assert.deepEqual(got, {
    'docs/~$report.docx': 'leftover',
    'docs/cache.tmp': 'leftover',
    'pics/Thumbs.db': 'leftover',
    'dl/movie.mp4.crdownload': 'leftover',
    'old/archive.bin': 'large-old',
    empty: 'empty-folder',
  });
  assert.ok(fs.existsSync(path.join(root, 'docs/cache.tmp')), 'nothing was removed');
});
