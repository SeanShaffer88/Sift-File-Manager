// Bulk rename: planning tokens/collisions, execution through the engine.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { OperationEngine } from '../server/lib/ops.mjs';
import { planBulkRename, executeBulkRename } from '../server/lib/bulkrename.mjs';

async function engineFor(name) {
  const box = await sandbox(name);
  const ops = new OperationEngine({ db: box.db, root: box.root, dataDir: box.data });
  await ops.init();
  return { box, ops };
}

test('plan expands {name}, {ext} and a padded {n} counter with start', async () => {
  const { box } = await engineFor('bulk-tokens');
  const a = await box.write('d/photo one.jpg', '1');
  const b = await box.write('d/photo two.jpg', '2');
  const plan = planBulkRename([a, b], { template: 'img-{n}-{name}{ext}', start: 7, pad: 3 });
  assert.equal(path.basename(plan[0].to), 'img-007-photo one.jpg');
  assert.equal(path.basename(plan[1].to), 'img-008-photo two.jpg');
  assert.equal(path.dirname(plan[0].to), path.join(box.root, 'd'), 'rename stays in the same folder');
  await box.cleanup();
});

test('plan applies case transforms and find/replace to the stem', async () => {
  const { box } = await engineFor('bulk-case');
  const a = await box.write('d/My Report FINAL.md', 'x');
  const upper = planBulkRename([a], '{name}{ext}');
  assert.equal(path.basename(upper[0].to), 'My Report FINAL.md');
  const lowered = planBulkRename([a], { case: 'lower', find: 'FINAL', replace: 'draft' });
  assert.equal(path.basename(lowered[0].to), 'my report draft.md');
  const titled = planBulkRename([a], { case: 'title' });
  assert.equal(path.basename(titled[0].to), 'My Report Final.md');
  const uppered = planBulkRename([a], { case: 'upper' });
  assert.equal(path.basename(uppered[0].to), 'MY REPORT FINAL.md');
  await box.cleanup();
});

test('plan rejects two sources landing on the same target', async () => {
  const { box } = await engineFor('bulk-collide');
  const a = await box.write('d/one.txt', '1');
  const b = await box.write('d/two.txt', '2');
  assert.throws(() => planBulkRename([a, b], { template: 'same{ext}' }), /collision/);
  await box.cleanup();
});

test('plan rejects a target that already exists and is not being renamed', async () => {
  const { box } = await engineFor('bulk-exists');
  const a = await box.write('d/one.txt', '1');
  await box.write('d/taken.txt', 'keep me');
  assert.throws(() => planBulkRename([a], { template: 'taken{ext}' }), /collision: target already exists/);
  await box.cleanup();
});

test('execute runs each rename through the engine ledger and is undoable', async () => {
  const { box, ops } = await engineFor('bulk-exec');
  const a = await box.write('d/alpha.txt', 'A');
  const b = await box.write('d/beta.txt', 'B');
  const { plan, ops: ran } = await executeBulkRename(ops, [a, b], { template: 'doc-{n}{ext}', start: 1, pad: 2 });
  assert.equal(ran.length, 2);
  assert.ok(ran.every((o) => o.kind === 'rename' && o.status === 'done'), 'each rename is its own engine op');
  assert.equal(await fsp.readFile(path.join(box.root, 'd/doc-01.txt'), 'utf8'), 'A');
  assert.equal(await fsp.readFile(path.join(box.root, 'd/doc-02.txt'), 'utf8'), 'B');
  assert.equal(path.basename(plan[1].to), 'doc-02.txt');
  const undo = await ops.undo(ran[0].id);
  assert.equal(undo.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'd/alpha.txt'), 'utf8'), 'A');
  await box.cleanup();
});
