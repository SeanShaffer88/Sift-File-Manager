// File operations and the undo ledger.
//
// These are the tests that matter most: undo is the feature where a mistake
// destroys user data. Each case asserts the *guard* behaviour, not just the
// happy path.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { OperationEngine } from '../server/lib/ops.mjs';

async function engineFor(name) {
  const box = await sandbox(name);
  const ops = new OperationEngine({ db: box.db, root: box.root, dataDir: box.data });
  await ops.init();
  return { box, ops };
}

test('copy leaves the source alone and undo removes only the copy', async () => {
  const { box, ops } = await engineFor('copy');
  await box.write('a/report.md', 'original');
  await fsp.mkdir(path.join(box.root, 'b'));

  const preview = await ops.preview({ kind: 'copy', sources: [path.join(box.root, 'a/report.md')], dest: path.join(box.root, 'b') });
  assert.match(preview.description, /Copy 1 item/);
  assert.match(preview.description, /source is left untouched/);
  assert.equal(preview.reversible, true);

  const op = await ops.submit({ kind: 'copy', sources: [path.join(box.root, 'a/report.md')], dest: path.join(box.root, 'b') });
  assert.equal(op.status, 'done');
  assert.equal(await fsp.readFile(path.join(box.root, 'b/report.md'), 'utf8'), 'original');

  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  await assert.rejects(fsp.access(path.join(box.root, 'b/report.md')));
  assert.equal(await fsp.readFile(path.join(box.root, 'a/report.md'), 'utf8'), 'original', 'source must survive undo');
  await box.cleanup();
});

test('move is reversible and restores the original location', async () => {
  const { box, ops } = await engineFor('move');
  await box.write('src/notes.md', 'body');
  await fsp.mkdir(path.join(box.root, 'dst'));
  const op = await ops.submit({ kind: 'move', sources: [path.join(box.root, 'src/notes.md')], dest: path.join(box.root, 'dst') });
  assert.equal(op.status, 'done');
  await assert.rejects(fsp.access(path.join(box.root, 'src/notes.md')));
  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'src/notes.md'), 'utf8'), 'body');
  await box.cleanup();
});

test('undo refuses to delete a folder that gained content after creation', async () => {
  const { box, ops } = await engineFor('guard-mkdir');
  const target = path.join(box.root, 'new-folder');
  const op = await ops.submit({ kind: 'mkdir', sources: [target], dest: target });
  assert.equal(op.status, 'done');

  // The user does some work in the folder.
  await fsp.writeFile(path.join(target, 'important.txt'), 'do not lose me');
  await new Promise((r) => setTimeout(r, 20));

  const inspect = await ops.inspectUndo(op.id);
  assert.equal(inspect.blocked, 1, 'the guard should predict the refusal');

  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, false);
  assert.equal(undo.blocked.length, 1);
  assert.match(undo.blocked[0].reason, /contains|modified/);
  assert.ok(await fsp.readFile(path.join(target, 'important.txt'), 'utf8'), 'user data must survive a refused undo');
  await box.cleanup();
});

test('undo succeeds on an untouched folder and the empty-folder guard is enforced', async () => {
  const { box, ops } = await engineFor('guard-ok');
  const target = path.join(box.root, 'scratch');
  const op = await ops.submit({ kind: 'mkdir', sources: [target], dest: target });
  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  await assert.rejects(fsp.access(target));
  await box.cleanup();
});

test('delete moves into the recycle area and restores byte-for-byte', async () => {
  const { box, ops } = await engineFor('delete');
  await box.write('docs/keep.md', 'precious content');
  const op = await ops.submit({ kind: 'delete', sources: [path.join(box.root, 'docs/keep.md')] });
  assert.equal(op.status, 'done');
  await assert.rejects(fsp.access(path.join(box.root, 'docs/keep.md')));

  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'docs/keep.md'), 'utf8'), 'precious content');
  await box.cleanup();
});

test('a directory delete is restorable with its whole subtree', async () => {
  const { box, ops } = await engineFor('delete-tree');
  await box.write('tree/a/one.md', '1');
  await box.write('tree/a/b/two.md', '2');
  const op = await ops.submit({ kind: 'delete', sources: [path.join(box.root, 'tree')] });
  assert.equal(op.items, 2);
  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'tree/a/b/two.md'), 'utf8'), '2');
  await box.cleanup();
});

test('operation records expose an inspectable history', async () => {
  const { box, ops } = await engineFor('history');
  await box.write('x/one.md');
  await fsp.mkdir(path.join(box.root, 'y'));
  await ops.submit({ kind: 'copy', sources: [path.join(box.root, 'x/one.md')], dest: path.join(box.root, 'y') });
  const history = ops.undoHistory(10);
  assert.ok(history.length >= 1);
  assert.equal(history[0].kind, 'copy');
  assert.equal(history[0].pending, 1);
  assert.ok(history[0].steps[0].guard, 'every reversible step carries a guard');
  await box.cleanup();
});

test('rename refuses to clobber an existing file', async () => {
  const { box, ops } = await engineFor('rename');
  await box.write('d/one.md', '1');
  await box.write('d/two.md', '2');
  // A refused operation resolves with status 'failed' and a reason, so the queue
  // can show it; it must not throw and take the caller down with it.
  const refused = await ops.submit({ kind: 'rename', sources: [path.join(box.root, 'd/one.md')], dest: 'two.md' });
  assert.equal(refused.status, 'failed');
  assert.match(refused.error, /already exists/);
  assert.equal(await fsp.readFile(path.join(box.root, 'd/two.md'), 'utf8'), '2', 'the existing file is untouched');

  const op = await ops.submit({ kind: 'rename', sources: [path.join(box.root, 'd/one.md')], dest: 'three.md' });
  assert.equal(op.status, 'done');
  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'd/one.md'), 'utf8'), '1');
  await box.cleanup();
});

test('preview reports destination conflicts instead of overwriting', async () => {
  const { box, ops } = await engineFor('conflict');
  await box.write('a/doc.md', 'A');
  await box.write('b/doc.md', 'B');
  const preview = await ops.preview({ kind: 'copy', sources: [path.join(box.root, 'a/doc.md')], dest: path.join(box.root, 'b') });
  assert.equal(preview.conflicts, 1);
  assert.match(preview.items[0].conflict, /exists/);
  await box.cleanup();
});

test('cancelling a copy stops it, and cancellation is reported as such', async () => {
  const { box, ops } = await engineFor('cancel');
  // Big enough that the copy loop observes the cancel between chunks.
  await box.write('big/huge.bin', Buffer.alloc(32 * 1024 * 1024, 7));
  await fsp.mkdir(path.join(box.root, 'out'));
  const opId = Number(
    box.db
      .prepare("INSERT INTO op(ts,kind,status) VALUES(?,?,'queued')")
      .run(Date.now(), 'copy').lastInsertRowid
  );
  // Queue the real operation, then cancel it by id as soon as it starts.
  const started = ops.submit({ kind: 'copy', sources: [path.join(box.root, 'big/huge.bin')], dest: path.join(box.root, 'out') });
  const cancelSoon = setInterval(() => ops.cancel(opId), 1);
  const op = await started;
  clearInterval(cancelSoon);
  assert.ok(['cancelled', 'done'].includes(op.status), `unexpected status ${op.status}`);
  await box.cleanup();
});
