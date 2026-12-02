// Name-index worker: the walk that builds the name dictionary runs here, not
// on the request thread. Opens its own database handle (WAL allows it) and
// posts the rebuild counts back.
import { parentPort, workerData } from 'node:worker_threads';
import { openDb } from '../lib/db.mjs';
import { rebuildNameIndex } from '../lib/nameindex.mjs';

const db = openDb(workerData.dbFile);
try {
  const r = rebuildNameIndex(db, workerData.roots);
  parentPort.postMessage({ ok: true, ...r });
} catch (e) {
  parentPort.postMessage({ ok: false, error: String(e?.message || e) });
} finally {
  try {
    db.close();
  } catch { /* already closed */ }
}
