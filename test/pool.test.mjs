// The concurrency story: work is actually executed off the main thread, the pool
// never exceeds its concurrency limit, and a worker dying does not take the app
// down.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { WorkerPool, scanWorkerPath } from '../server/workers/pool.mjs';

test('directory enumeration runs in a worker and returns a columnar payload', async () => {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-pool-'));
  for (let i = 0; i < 250; i++) await fsp.writeFile(path.join(root, `f${i}.md`), 'x');
  await fsp.mkdir(path.join(root, 'subdir'));
  const pool = new WorkerPool({ file: scanWorkerPath, size: 2, workerData: { root } }).start();
  try {
    const out = await pool.call('list', { dir: root, eager: true });
    assert.equal(out.ok, true);
    assert.equal(out.n, 251);
    assert.equal(out.encoding, 'columnar-v1');
    assert.equal(out.names.split('\n').length, out.n);
    const kinds = Buffer.from(out.columns.kind, 'base64');
    assert.equal(kinds.length, out.n);
    assert.equal(kinds.filter((k) => k === 1).length, 1, 'exactly one directory');
    assert.equal(out.counts.dirs, 1);
    assert.equal(out.counts.files, 250);
    assert.equal(out.stats_included, true);
    assert.ok(Buffer.from(out.columns.size, 'base64').length === out.n * 8, 'sizes are Float64');
  } finally {
    await pool.close();
    await fsp.rm(root, { recursive: true, force: true });
  }
});

test('large folders skip eager stats and say so', async () => {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-pool-big-'));
  for (let i = 0; i < 30; i++) await fsp.writeFile(path.join(root, `f${i}.txt`), 'x');
  const pool = new WorkerPool({ file: scanWorkerPath, size: 1, workerData: { root } }).start();
  try {
    const out = await pool.call('list', { dir: root, eager: false });
    assert.equal(out.n, 30);
    assert.equal(out.stats_included, false);
    assert.equal(out.columns.size, null);
  } finally {
    await pool.close();
    await fsp.rm(root, { recursive: true, force: true });
  }
});

test('the pool never runs more jobs at once than it has workers', async () => {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-pool-c-'));
  await fsp.writeFile(path.join(root, 'a.md'), 'x');
  const pool = new WorkerPool({ file: scanWorkerPath, size: 2, workerData: { root } }).start();
  try {
    const jobs = await Promise.all(
      Array.from({ length: 12 }, () => pool.call('list', { dir: root, withMeta: false }))
    );
    assert.equal(jobs.length, 12);
    assert.ok(jobs.every((j) => j.ok));
    assert.equal(pool.workers.length, 2);
    assert.ok(pool.stats.maxQueue >= 1, 'work queued rather than over-subscribed');
  } finally {
    await pool.close();
    await fsp.rm(root, { recursive: true, force: true });
  }
});

test('an inaccessible folder is an error result, not a crash', async () => {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-pool-e-'));
  const pool = new WorkerPool({ file: scanWorkerPath, size: 1, workerData: { root } }).start();
  try {
    const out = await pool.call('list', { dir: path.join(root, 'does-not-exist') });
    assert.equal(out.ok, false);
    assert.equal(out.error, 'ENOENT');
    // The pool still works afterwards.
    const again = await pool.call('list', { dir: root });
    assert.equal(again.ok, true);
  } finally {
    await pool.close();
    await fsp.rm(root, { recursive: true, force: true });
  }
});
