// Copy engine upgrades: verification, speed cap, parallel tree copies, redo.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { OperationEngine, verifyFileCopy, hashFileSha256 } from '../server/lib/ops.mjs';

async function engineFor(name) {
  const box = await sandbox(name);
  const ops = new OperationEngine({ db: box.db, root: box.root, dataDir: box.data });
  await ops.init();
  return { box, ops };
}

test('copy with verify:true lands a byte-equal copy', async () => {
  const { box, ops } = await engineFor('verify-ok');
  const body = Buffer.alloc(2 * 1024 * 1024, 11);
  await box.write('a/data.bin', body);
  await fsp.mkdir(path.join(box.root, 'b'));
  const op = await ops.submit({
    kind: 'copy',
    sources: [path.join(box.root, 'a/data.bin')],
    dest: path.join(box.root, 'b'),
    options: { verify: true },
  });
  assert.equal(op.status, 'done');
  assert.deepEqual(await fsp.readFile(path.join(box.root, 'b/data.bin')), body);
  await box.cleanup();
});

test('verify helper catches a corrupted copy', async () => {
  const { box } = await engineFor('verify-bad');
  const src = await box.write('a/data.bin', Buffer.alloc(4096, 3));
  const target = path.join(box.root, 'b/data.bin');
  await fsp.mkdir(path.dirname(target), { recursive: true });
  await fsp.copyFile(src, target);
  assert.equal(await verifyFileCopy(src, target), true, 'an intact copy verifies');
  // Corrupt the copy the way a bad disk / truncated write would.
  const corrupted = await fsp.readFile(target);
  corrupted[100] ^= 0xff;
  await fsp.writeFile(target, corrupted);
  await assert.rejects(verifyFileCopy(src, target), /verification failed.*sha256/);
  assert.notEqual(await hashFileSha256(src), await hashFileSha256(target));
  await box.cleanup();
});

test('speed cap measurably slows a multi-MB copy but it completes byte-equal', async () => {
  const { box, ops } = await engineFor('speedcap');
  const body = Buffer.alloc(3 * 1024 * 1024, 5);
  await box.write('a/big.bin', body);
  await fsp.mkdir(path.join(box.root, 'b'));
  const t0 = Date.now();
  const op = await ops.submit({
    kind: 'copy',
    sources: [path.join(box.root, 'a/big.bin')],
    dest: path.join(box.root, 'b'),
    options: { speedCapBytes: 1024 * 1024 },
  });
  const elapsed = Date.now() - t0;
  assert.equal(op.status, 'done');
  assert.ok(elapsed >= 1500, `capped copy should take well over a second, took ${elapsed}ms`);
  assert.deepEqual(await fsp.readFile(path.join(box.root, 'b/big.bin')), body);
  await box.cleanup();
});

test('parallel copy of a tree of many small files lands byte-equal', async () => {
  const { box, ops } = await engineFor('parallel');
  const files = [];
  for (let i = 0; i < 40; i++) {
    const rel = `tree/sub${i % 4}/file-${i}.txt`;
    await box.write(rel, `content-${i}-` + 'x'.repeat(i * 13));
    files.push(rel);
  }
  await fsp.mkdir(path.join(box.root, 'out'));
  const op = await ops.submit({
    kind: 'copy',
    sources: [path.join(box.root, 'tree')],
    dest: path.join(box.root, 'out'),
    options: { verify: true },
  });
  assert.equal(op.status, 'done');
  assert.equal(op.items, 40);
  for (const rel of files) {
    const copied = rel.replace(/^tree\//, 'out/tree/');
    assert.equal(await fsp.readFile(path.join(box.root, copied), 'utf8'), await fsp.readFile(path.join(box.root, rel), 'utf8'));
  }
  await box.cleanup();
});

test('redo re-applies an undone move as a new operation', async () => {
  const { box, ops } = await engineFor('redo-move');
  await box.write('src/notes.md', 'body');
  await fsp.mkdir(path.join(box.root, 'dst'));
  const op = await ops.submit({ kind: 'move', sources: [path.join(box.root, 'src/notes.md')], dest: path.join(box.root, 'dst') });
  assert.equal(op.status, 'done');
  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.equal(ops.getOp(op.id).status, 'undone');

  const redone = await ops.redo(op.id);
  assert.notEqual(redone.id, op.id, 'redo is a new ledger entry, not a resurrection');
  assert.equal(redone.status, 'done');
  assert.equal(await fsp.readFile(path.join(box.root, 'dst/notes.md'), 'utf8'), 'body');
  await assert.rejects(fsp.access(path.join(box.root, 'src/notes.md')));
  // And the redo itself is undoable.
  const undo2 = await ops.undo(redone.id);
  assert.equal(undo2.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'src/notes.md'), 'utf8'), 'body');
  await box.cleanup();
});

test('redo refuses when a precondition no longer holds, and for non-undone ops', async () => {
  const { box, ops } = await engineFor('redo-refuse');
  await box.write('src/a.md', 'a');
  await fsp.mkdir(path.join(box.root, 'dst'));
  const op = await ops.submit({ kind: 'move', sources: [path.join(box.root, 'src/a.md')], dest: path.join(box.root, 'dst') });
  // Not undone yet: redo must refuse outright.
  await assert.rejects(ops.redo(op.id), /only undone operations can be redone/);
  await ops.undo(op.id);
  // Occupy the destination the redo would need.
  await box.write('dst/a.md', 'someone else got here first');
  await assert.rejects(ops.redo(op.id), /destination already exists/);
  assert.equal(await fsp.readFile(path.join(box.root, 'dst/a.md'), 'utf8'), 'someone else got here first');
  assert.equal(await fsp.readFile(path.join(box.root, 'src/a.md'), 'utf8'), 'a', 'source untouched by refused redo');
  await box.cleanup();
});

test('redo of an undone delete deletes again, and redo of an undone mkdir recreates', async () => {
  const { box, ops } = await engineFor('redo-kinds');
  await box.write('d/gone.md', 'x');
  const del = await ops.submit({ kind: 'delete', sources: [path.join(box.root, 'd/gone.md')] });
  await ops.undo(del.id);
  assert.equal(await fsp.readFile(path.join(box.root, 'd/gone.md'), 'utf8'), 'x');
  const redone = await ops.redo(del.id);
  assert.equal(redone.status, 'done');
  await assert.rejects(fsp.access(path.join(box.root, 'd/gone.md')));

  const target = path.join(box.root, 'made');
  const mk = await ops.submit({ kind: 'mkdir', sources: [target], dest: target });
  await ops.undo(mk.id);
  await assert.rejects(fsp.access(target));
  const mkRedone = await ops.redo(mk.id);
  assert.equal(mkRedone.status, 'done');
  assert.ok((await fsp.stat(target)).isDirectory());
  await box.cleanup();
});
