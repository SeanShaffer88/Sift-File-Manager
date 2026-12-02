// Cancelling a copy: that it stops, how soon, and what it leaves.
//
// The README says a cancel is immediate "rather than after this 4 GB file",
// because the copy loop looks at a flag between 1 MB chunks. Until 1.6.1 the
// one test of it cancelled an operation that did not exist and accepted "done"
// as an answer. The first test to cancel a real copy found that the engine
// called it "failed" and left the first part of the file behind, under the
// file's own name.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { OperationEngine } from '../server/lib/ops.mjs';

const MB = 1024 * 1024;

/** How long a cancel may take: the README's "immediate", as a number. */
const CANCEL_BUDGET_MS = 50;
/** One chunk can be in hand when the flag is raised, and one more read ahead of it. */
const CHUNKS_AFTER_CANCEL = 2;

async function engineFor(name) {
  const box = await sandbox(name);
  const ops = new OperationEngine({ db: box.db, root: box.root, dataDir: box.data });
  await ops.init();
  return { box, ops };
}

/** A file of `bytes` zeros that costs no time to make. */
async function hollow(file, bytes) {
  await fsp.mkdir(path.dirname(file), { recursive: true });
  const fh = await fsp.open(file, 'w');
  await fh.truncate(bytes);
  await fh.close();
}

/**
 * Copy `src` into `dest` and cancel once `after` bytes have gone.
 * Returns the operation, how long the cancel took, and how much was copied
 * between asking and stopping.
 */
async function copyAndCancel(ops, src, dest, after) {
  let asked = null;
  let bytesWhenAsked = 0;
  const onProgress = (live) => {
    if (asked !== null || (live.done_bytes || 0) < after) return;
    bytesWhenAsked = live.done_bytes;
    asked = performance.now();
    ops.cancel(live.id);
  };
  ops.on('progress', onProgress);
  const op = await ops.submit({ kind: 'copy', sources: [src], dest });
  const ended = performance.now();
  ops.off('progress', onProgress);
  assert.notEqual(asked, null, 'the copy ended before the cancel could be asked for: make the file larger');
  return { op, latencyMs: ended - asked, bytesAfter: op.bytes - bytesWhenAsked };
}

test('a cancel in the middle of a large file stops the copy, at once, and leaves no part of it', async () => {
  const { box, ops } = await engineFor('cancel-mid');
  try {
    const src = path.join(box.root, 'big/huge.bin');
    await hollow(src, 512 * MB);
    const dest = path.join(box.root, 'out');
    await fsp.mkdir(dest);
    const target = path.join(dest, 'huge.bin');

    // Three times, because the claim is about the engine and one run is also
    // about what else the machine was doing in those milliseconds. Every run
    // must stop and clean up. The quickest must be inside the budget.
    const runs = [];
    for (let i = 0; i < 3; i++) {
      const r = await copyAndCancel(ops, src, dest, 8 * MB);
      assert.equal(r.op.status, 'cancelled', `run ${i}: a cancelled copy is "cancelled", not "${r.op.status}" (${r.op.error})`);
      assert.equal(r.op.error, null);
      assert.equal(fs.existsSync(target), false, `run ${i}: the first part of the file was left behind`);
      assert.ok(
        r.bytesAfter <= CHUNKS_AFTER_CANCEL * MB,
        `run ${i}: ${(r.bytesAfter / MB).toFixed(1)} MB were copied after the cancel`
      );
      assert.ok(r.op.bytes < 512 * MB, `run ${i}: the whole file was copied`);
      assert.ok(r.latencyMs < 2000, `run ${i}: the cancel took ${r.latencyMs.toFixed(0)} ms`);
      runs.push(r.latencyMs);
    }
    const quickest = Math.min(...runs);
    assert.ok(
      quickest < CANCEL_BUDGET_MS,
      `a cancel took ${runs.map((n) => n.toFixed(1)).join(', ')} ms; the quickest should be under ${CANCEL_BUDGET_MS}`
    );

    // Nothing of a cancelled copy is in the undo history as something to take back.
    const steps = box.db.prepare('SELECT COUNT(*) n FROM undo_step').get().n;
    assert.equal(steps, 0);
    // The original is as it was.
    assert.equal((await fsp.stat(src)).size, 512 * MB);
  } finally {
    await box.cleanup();
  }
});

test('a cancel before the first byte copies nothing', async () => {
  const { box, ops } = await engineFor('cancel-early');
  try {
    const src = path.join(box.root, 'a/file.bin');
    await hollow(src, 64 * MB);
    const dest = path.join(box.root, 'out');
    await fsp.mkdir(dest);
    const r = await copyAndCancel(ops, src, dest, 0);
    assert.equal(r.op.status, 'cancelled');
    assert.equal(r.op.bytes, 0);
    assert.deepEqual(await fsp.readdir(dest), []);
  } finally {
    await box.cleanup();
  }
});

test('a cancel in the middle of a folder leaves whole files only, and says it was cancelled', async () => {
  const { box, ops } = await engineFor('cancel-tree');
  try {
    const count = 48;
    const each = 8 * MB;
    for (let i = 0; i < count; i++) await hollow(path.join(box.root, 'tree', `f${String(i).padStart(2, '0')}.bin`), each);
    const dest = path.join(box.root, 'out');
    await fsp.mkdir(dest);

    // Four files are copied at a time. This is asked for part-way through the
    // second four, so that files are open and half-written when it lands.
    const r = await copyAndCancel(ops, path.join(box.root, 'tree'), dest, 4 * each + 3 * MB);
    assert.equal(r.op.status, 'cancelled', `not "${r.op.status}" (${r.op.error})`);

    const landed = await fsp.readdir(path.join(dest, 'tree'));
    assert.ok(landed.length < count, 'the whole folder was copied');
    for (const name of landed) {
      const size = (await fsp.stat(path.join(dest, 'tree', name))).size;
      assert.equal(size, each, `${name} is ${size} bytes of ${each}: a part of a file was left`);
    }
    // What a cancelled folder leaves is not in the undo history: the step
    // that would remove it is written when the whole folder has landed.
    assert.equal(box.db.prepare('SELECT COUNT(*) n FROM undo_step').get().n, 0);
  } finally {
    await box.cleanup();
  }
});
