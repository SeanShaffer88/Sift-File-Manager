// Search worker: runs queries off the UI thread against a read-only handle.
//
// The vector scan is the expensive part of a hybrid query, so it must not share
// a thread with the frame loop. Read-only connections also mean a search can
// never block the indexer's writes.
import { parentPort, workerData } from 'node:worker_threads';
import { DatabaseSync } from 'node:sqlite';
import { SearchEngine } from '../lib/search.mjs';

const { dbFile } = workerData || {};
let engine = null;

function get() {
  if (!engine) {
    const db = new DatabaseSync(dbFile, { readOnly: true });
    db.exec('PRAGMA busy_timeout = 4000');
    engine = new SearchEngine({ db });
  }
  return engine;
}

parentPort.on('message', async (msg) => {
  const { __job: id, type, payload = {} } = msg;
  try {
    const e = get();
    let result;
    // search() awaits the encoder; awaiting a plain value is free, so one
    // form serves both the hashed encoder and an async model-backed one.
    if (type === 'search') result = await e.search(payload.q, payload.opts || {});
    else if (type === 'similar') result = await e.similar(payload.chunkId, payload.limit);
    else throw new Error(`unknown search job ${type}`);
    parentPort.postMessage({ __job: id, result });
  } catch (err) {
    parentPort.postMessage({ __job: id, error: { message: String(err?.message || err), stack: err?.stack } });
  }
});
