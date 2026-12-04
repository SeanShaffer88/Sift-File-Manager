import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { openDb } from '../server/lib/db.mjs';
import { saveSession, getSession, listSessions, deleteSession, parsePorcelain, gitStatusForFolder, folderSize, diskUsage } from '../server/lib/browse.mjs';

function tempDb() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-browse-'));
  return { dir, db: openDb(path.join(dir, 't.db')) };
}

test('sessions save, list, restore and delete', () => {
  const { dir, db } = tempDb();
  const state = { tabs: [{ path: '/A' }, { path: '/B' }], dual: { active: true, other: '/C' } };
  saveSession(db, 'morning', state);
  assert.equal(listSessions(db).length, 1);
  assert.equal(listSessions(db)[0].tabs, 2);
  const got = getSession(db, 'morning');
  assert.deepEqual(got.tabs, state.tabs);
  assert.equal(got.dual.other, '/C');
  deleteSession(db, 'morning');
  assert.equal(getSession(db, 'morning'), null);
  db.close();
  fs.rmSync(dir, { recursive: true, force: true });
});

test('porcelain parsing maps paths to codes, renames keep the new path', () => {
  const m = parsePorcelain(' M src/a.js\n?? new.txt\nR  old.txt -> renamed.txt\n');
  assert.equal(m.get('src/a.js'), ' M');
  assert.equal(m.get('new.txt'), '??');
  assert.equal(m.get('renamed.txt'), 'R ');
});

test('git status reports changed entries and ignores non-repos', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-git-'));
  const notRepo = await gitStatusForFolder(dir);
  assert.equal(notRepo.repo, null);
  execFileSync('git', ['init', '-q'], { cwd: dir });
  execFileSync('git', ['config', 'user.email', 't@t'], { cwd: dir });
  execFileSync('git', ['config', 'user.name', 't'], { cwd: dir });
  fs.writeFileSync(path.join(dir, 'tracked.txt'), 'one');
  fs.mkdirSync(path.join(dir, 'sub'));
  fs.writeFileSync(path.join(dir, 'sub', 'inner.txt'), 'one');
  execFileSync('git', ['add', '.'], { cwd: dir });
  execFileSync('git', ['commit', '-qm', 'init'], { cwd: dir });
  fs.writeFileSync(path.join(dir, 'tracked.txt'), 'two');
  fs.writeFileSync(path.join(dir, 'sub', 'inner.txt'), 'two');
  // os.tmpdir() is a short 8.3 name on many Windows machines, and git answers
  // with the long one: the folder is found in the repository all the same.
  const out = await gitStatusForFolder(dir, { ttlMs: 0 });
  assert.ok(out.repo);
  assert.equal(out.entries['tracked.txt'], ' M');
  assert.equal(out.entries.sub, ' M', 'a folder with a change inside is dirty');
  const inner = await gitStatusForFolder(path.join(dir, 'sub'), { ttlMs: 0 });
  assert.equal(inner.entries['inner.txt'], ' M', 'and so is a file in a folder below the top');
  fs.rmSync(dir, { recursive: true, force: true });
});

test('folder size measures, caches, and disk usage ranks children', async () => {
  const { dir, db } = tempDb();
  const root = path.join(dir, 'tree');
  fs.mkdirSync(path.join(root, 'big'), { recursive: true });
  fs.mkdirSync(path.join(root, 'small'), { recursive: true });
  fs.writeFileSync(path.join(root, 'big', 'a.bin'), Buffer.alloc(3000));
  fs.writeFileSync(path.join(root, 'small', 'b.bin'), Buffer.alloc(100));
  const first = await folderSize(db, root);
  assert.equal(first.size, 3100);
  assert.equal(first.cached, false);
  const second = await folderSize(db, root);
  assert.equal(second.cached, true);
  const usage = await diskUsage(root);
  assert.equal(usage.total, 3100);
  assert.equal(usage.children[0].name, 'big');
  db.close();
  fs.rmSync(dir, { recursive: true, force: true });
});
