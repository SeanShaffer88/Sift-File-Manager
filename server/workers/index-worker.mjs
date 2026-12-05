// Indexer worker: owns the write side of the index database.
import { parentPort, workerData } from 'node:worker_threads';
import { Indexer } from '../lib/indexer.mjs';
import { syncKnn } from '../lib/vecstore.mjs';

// sqlite-vec's KNN table follows the vectors a moment after they are written:
// once after a build, not after every one of its files.
let knnTimer = null;
function knnSoon(db) {
  if (!db?.siftVec) return;
  clearTimeout(knnTimer);
  knnTimer = setTimeout(() => {
    try {
      syncKnn(db);
    } catch {
      /* search scans until the next sync */
    }
  }, 1500);
}

const { dbFile, root } = workerData || {};
let indexer = null;

function send(msg) {
  parentPort.postMessage(msg);
}

function get() {
  if (!indexer) indexer = new Indexer({ dbFile, root, msg: send });
  return indexer;
}

parentPort.on('message', async (msg) => {
  const { __job: id, type, payload = {} } = msg;
  try {
    const ix = get();
    let result;
    if (type === 'build') {
      ix.paused = false;
      ix.cancelled = false;
      result = await ix.build(payload);
    } else if (type === 'pause') {
      ix.paused = true;
      result = { paused: true };
    } else if (type === 'resume') {
      ix.paused = false;
      result = { paused: false };
    } else if (type === 'cancel') {
      ix.cancelled = true;
      result = { cancelled: true };
    } else if (type === 'status') {
      result = ix.status();
    } else if (type === 'clear') {
      result = ix.clear();
    } else if (type === 'sync') {
      result = await ix.sync(payload);
    } else if (type === 'indexFile') {
      result = await ix.indexFile(payload.path, payload);
    } else if (type === 'removeFile') {
      result = ix.removeFile(payload.path);
    } else if (type === 'exclude') {
      const { normKey } = await import('../lib/db.mjs');
      if (payload.remove) ix.db.prepare('DELETE FROM excluded WHERE path_key=?').run(normKey(payload.path));
      else ix.db.prepare('INSERT OR REPLACE INTO excluded(path_key,added_at) VALUES(?,?)').run(normKey(payload.path), Date.now());
      result = ix.status();
    } else {
      throw new Error(`unknown index job ${type}`);
    }
    if (['build', 'sync', 'indexFile', 'removeFile', 'clear'].includes(type)) knnSoon(ix.db);
    parentPort.postMessage({ __job: id, result });
  } catch (e) {
    parentPort.postMessage({ __job: id, error: { message: String(e?.message || e), stack: e?.stack } });
  }
});
