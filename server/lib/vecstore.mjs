// sqlite-vec, when it is installed: nearest neighbours by cosine in SQLite
// itself, in place of reading every vector into JavaScript.
//
// An optional add-on, as onnxruntime-node is: `npm install sqlite-vec`. Without
// it, search scans the `vec` table as it always has, and gives the same
// answers more slowly on a large index.
//
// The KNN table (`vec_knn`, a vec0 virtual table) is a cache of `vec`, which
// stays the record: the indexer brings it into step after it writes, and
// search uses it only while the two hold the same number of rows. A KNN table
// out of step is never asked; the scan answers instead, so a stale index can
// make search slower, never wrong.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
let mod;
let modTried = false;

/** The sqlite-vec package, or null when it is not installed. */
function sqliteVec() {
  if (!modTried) {
    modTried = true;
    try {
      mod = require('sqlite-vec');
    } catch {
      mod = null;
    }
  }
  return mod;
}

/** Whether sqlite-vec is installed. Quick: only a resolve. */
export function vecAvailable() {
  try {
    require.resolve('sqlite-vec');
    return true;
  } catch {
    return false;
  }
}

/**
 * Load sqlite-vec into a connection opened with { allowExtension: true }, then
 * close the door: nothing else may load an extension after it. Returns
 * whether it is loaded; marks the connection with `siftVec`.
 */
export function loadVec(db) {
  const sv = sqliteVec();
  let ok = false;
  if (sv) {
    try {
      if (typeof sv.load === 'function') sv.load(db);
      else db.loadExtension(sv.getLoadablePath());
      db.prepare('SELECT vec_version() v').get();
      ok = true;
    } catch {
      ok = false;
    }
  }
  try {
    db.enableLoadExtension(false);
  } catch {
    /* it was never allowed */
  }
  db.siftVec = ok;
  return ok;
}

/** The KNN table, made when sqlite-vec is loaded; `dim` is the vectors' width. */
export function ensureKnn(db, dim) {
  if (!db.siftVec) return false;
  db.exec(`CREATE VIRTUAL TABLE IF NOT EXISTS vec_knn USING vec0(embedding float[${Number(dim) | 0}] distance_metric=cosine)`);
  return true;
}

/**
 * Bring the KNN table into step with `vec`: rows it lacks are added, rows
 * whose chunk is gone are removed, and a table of the wrong width is made
 * again. Returns what it did.
 */
export function syncKnn(db) {
  if (!db.siftVec) return { synced: false };
  const dimRow = db.prepare('SELECT dim FROM vec LIMIT 1').get();
  if (!dimRow) {
    try {
      db.exec('DELETE FROM vec_knn');
    } catch {
      /* not made yet */
    }
    return { synced: true, added: 0, removed: 0 };
  }
  const dim = Number(dimRow.dim);
  // A table made for another width (another encoder) is made again.
  const made = db.prepare("SELECT sql FROM sqlite_master WHERE name='vec_knn'").get();
  if (made && !made.sql.includes(`float[${dim}]`)) db.exec('DROP TABLE vec_knn');
  ensureKnn(db, dim);
  db.exec('BEGIN IMMEDIATE');
  try {
    const removed = db.prepare('DELETE FROM vec_knn WHERE rowid NOT IN (SELECT chunk_id FROM vec)').run().changes;
    const added = db
      .prepare('INSERT INTO vec_knn(rowid, embedding) SELECT chunk_id, data FROM vec WHERE dim = ? AND chunk_id NOT IN (SELECT rowid FROM vec_knn)')
      .run(dim).changes;
    db.exec('COMMIT');
    return { synced: true, added: Number(added), removed: Number(removed) };
  } catch (e) {
    try {
      db.exec('ROLLBACK');
    } catch {
      /* already */
    }
    throw e;
  }
}

/** Whether the KNN table holds exactly what `vec` does, so it may be asked. */
export function knnReady(db) {
  if (!db.siftVec) return false;
  try {
    const a = db.prepare('SELECT COUNT(*) n FROM vec').get().n;
    const b = db.prepare('SELECT COUNT(*) n FROM vec_knn').get().n;
    return a > 0 && a === b;
  } catch {
    return false;
  }
}

/** The `k` nearest chunks to `qv` (a Float32Array): [{ id, cos }], nearest first. */
export function knn(db, qv, k) {
  const rows = db
    .prepare('SELECT rowid AS id, distance FROM vec_knn WHERE embedding MATCH ? AND k = ? ORDER BY distance')
    .all(Buffer.from(qv.buffer, qv.byteOffset, qv.byteLength), Math.max(1, Math.min(4096, k | 0)));
  return rows.map((r) => ({ id: Number(r.id), cos: 1 - Number(r.distance) }));
}
