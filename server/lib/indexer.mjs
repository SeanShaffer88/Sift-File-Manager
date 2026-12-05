// Background indexer: owns its own SQLite connection inside a worker thread.
//
// Contract with the rest of the app: it never runs on the UI thread, it
// reports progress in batches, and a crash inside extraction is caught per-file
// so one malformed PDF cannot take the index down.
import fs from 'node:fs';
import path from 'node:path';
import { openDb, normKey } from './db.mjs';
import { extract, canExtract } from './extract.mjs';
import { chunkText, toBlob } from './chunk.mjs';
import { activeEncoder } from './embed.mjs';
import { extOf, isInside } from './util.mjs';

const SKIP_DIRS = new Set(['node_modules', '.git', '.sift-trash', '.cache', 'dist', 'build', 'target', '.next', 'vendor']);

export class Indexer {
  constructor({ dbFile, root, msg }) {
    this.db = openDb(dbFile);
    this.root = root;
    this.msg = msg || (() => {});
    this.paused = false;
    this.cancelled = false;
    this.running = false;
    this.stats = { scanned: 0, indexed: 0, skipped: 0, failed: 0, chunks: 0, bytes: 0, ms: 0 };
    this.skippedDirs = [];
  }

  /** Let go of the database. On Windows its file cannot be deleted until then. */
  close() {
    try {
      this.db.close();
    } catch {
      /* already closed */
    }
  }

  excluded() {
    return new Set(this.db.prepare('SELECT path_key FROM excluded').all().map((r) => r.path_key));
  }

  isExcluded(p, ex) {
    const k = normKey(p);
    for (const e of ex) if (k === e || k.startsWith(e + path.sep) || k.startsWith(e + '/')) return true;
    return false;
  }

  async walk(dir, ex, onFile, depth = 0, opts = {}) {
    if (depth > 24) return;
    let entries;
    try {
      entries = await fs.promises.readdir(dir, { withFileTypes: true });
    } catch {
      return;
    }
    // Bulk folders (thousands of tiny files) are noise in a semantic index and
    // would consume the whole budget before reaching real documents. Skip them
    // unless explicitly asked, and say so in the log rather than silently.
    if (opts.bulkLimit && entries.length > opts.bulkLimit) {
      this.skippedDirs.push({ dir, entries: entries.length });
      this.msg({ type: 'index-skip-bulk', dir, entries: entries.length });
      return;
    }
    for (const e of entries) {
      if (this.cancelled) return;
      const full = path.join(dir, e.name);
      if (e.isDirectory()) {
        if (SKIP_DIRS.has(e.name) || e.name.startsWith('.')) continue;
        if (this.isExcluded(full, ex)) continue;
        await this.walk(full, ex, onFile, depth + 1, opts);
      } else if (e.isFile()) {
        onFile(full);
      }
    }
  }

  /** Full pass. `force` re-extracts files whose mtime changed; default is incremental. */
  async build({ force = false, max = 20000, folder = null, bulkLimit = 2000 } = {}) {
    if (this.running) return { skipped: true };
    this.running = true;
    this.cancelled = false;
    const t0 = performance.now();
    const ex = this.excluded();
    const queued = [];
    const startDir = folder || this.root;
    this.skippedDirs = [];
    await this.walk(
      startDir,
      ex,
      (f) => {
        if (queued.length < max && canExtract(f)) queued.push(f);
      },
      0,
      { bulkLimit }
    );
    this.msg({ type: 'index-start', total: queued.length });
    let done = 0;
    for (const file of queued) {
      if (this.cancelled) break;
      while (this.paused && !this.cancelled) await new Promise((r) => setTimeout(r, 120));
      if (this.cancelled) break;
      try {
        await this.indexFile(file, { force });
      } catch (e) {
        this.stats.failed++;
        this.msg({ type: 'index-error', file, error: String(e?.message || e) });
      }
      done++;
      this.stats.scanned++;
      if (done % 8 === 0 || done === queued.length) {
        this.msg({
          type: 'index-progress',
          done,
          total: queued.length,
          stats: { ...this.stats },
          elapsed_ms: Math.round(performance.now() - t0),
        });
      }
    }
    this.stats.ms = Math.round(performance.now() - t0);
    this.running = false;
    const out = {
      ...this.stats,
      total: queued.length,
      cancelled: this.cancelled,
      skipped_bulk_dirs: this.skippedDirs.slice(0, 12),
    };
    this.msg({ type: 'index-done', ...out });
    return out;
  }

  async indexFile(file, { force = false } = {}) {
    const st = fs.statSync(file);
    const key = normKey(file);
    const name = path.basename(file);
    const ext = extOf(name);
    const existing = this.db.prepare('SELECT id, mtime, size FROM file_index WHERE path_key=?').get(key);
    if (existing && !force && existing.mtime === Math.round(st.mtimeMs) && existing.size === st.size) {
      this.stats.skipped++;
      return { skipped: true };
    }
    const ex = extract(file, ext);
    this.stats.bytes += st.size;
    if (!ex.ok || !ex.text.trim()) {
      this.stats.skipped++;
      this.db
        .prepare(
          `INSERT INTO file_index(path_key,path,name,ext,size,mtime,chunks,chars,extractor,status,indexed_at)
           VALUES(?,?,?,?,?,?,0,0,?,?,?)
           ON CONFLICT(path_key) DO UPDATE SET mtime=excluded.mtime,size=excluded.size,status=excluded.status,
             extractor=excluded.extractor,indexed_at=excluded.indexed_at`
        )
        .run(key, file, name, ext, st.size, Math.round(st.mtimeMs), ex.extractor || null, ex.reason || 'empty', Date.now());
      return { ok: false, reason: ex.reason };
    }

    const chunks = chunkText(ex.text, { name, ext });
    // Every vector is made before the database is asked to write. A model
    // encoder takes tens of milliseconds a chunk; made inside the transaction,
    // a long file held the write lock for seconds, and everything else Sift
    // writes (a tag, a setting, an operation's record) waited behind it.
    const encoder = await activeEncoder();
    const vectors = [];
    for (const c of chunks) vectors.push(await encoder.encode(`${c.heading || ''}\n${c.text}`));
    const now = Date.now();
    this.db.exec('BEGIN IMMEDIATE');
    try {
      if (existing) {
        const rows = this.db.prepare('SELECT id, heading, text FROM chunk WHERE file_id=?').all(existing.id);
        // External-content FTS5 requires this form to retract a row; plain
        // DELETE leaves the old tokens matchable.
        const del = this.db.prepare("INSERT INTO chunk_fts(chunk_fts, rowid, heading, text) VALUES('delete',?,?,?)");
        for (const r of rows) del.run(r.id, r.heading, r.text);
        this.db.prepare('DELETE FROM vec WHERE file_id=?').run(existing.id);
        this.db.prepare('DELETE FROM chunk WHERE file_id=?').run(existing.id);
        this.db
          .prepare(
            `UPDATE file_index SET path=?,name=?,ext=?,size=?,mtime=?,chunks=?,chars=?,extractor=?,status='ok',indexed_at=?
              WHERE id=?`
          )
          .run(file, name, ext, st.size, Math.round(st.mtimeMs), chunks.length, ex.text.length, ex.extractor, now, existing.id);
      } else {
        this.db
          .prepare(
            `INSERT INTO file_index(path_key,path,name,ext,size,mtime,chunks,chars,extractor,status,indexed_at)
             VALUES(?,?,?,?,?,?,?,?,?,'ok',?)`
          )
          .run(key, file, name, ext, st.size, Math.round(st.mtimeMs), chunks.length, ex.text.length, ex.extractor, now);
      }
      const fileId = this.db.prepare('SELECT id FROM file_index WHERE path_key=?').get(key).id;
      const insChunk = this.db.prepare('INSERT INTO chunk(file_id,ord,heading,text) VALUES(?,?,?,?)');
      const insFts = this.db.prepare('INSERT INTO chunk_fts(rowid,heading,text) VALUES(?,?,?)');
      const insVec = this.db.prepare('INSERT INTO vec(chunk_id,file_id,dim,data) VALUES(?,?,?,?)');
      for (const [i, c] of chunks.entries()) {
        const res = insChunk.run(fileId, i, c.heading || '', c.text);
        const cid = Number(res.lastInsertRowid);
        insFts.run(cid, c.heading || '', c.text);
        insVec.run(cid, fileId, vectors[i].length, toBlob(vectors[i]));
        this.stats.chunks++;
      }
      this.db.exec('COMMIT');
      this.stats.indexed++;
      return { ok: true, chunks: chunks.length };
    } catch (e) {
      try {
        this.db.exec('ROLLBACK');
      } catch {
        /* already rolled back */
      }
      throw e;
    }
  }

  /**
   * Incremental sync: walk the tree, diff against file_index by (mtime, size),
   * re-index what changed and drop what vanished. Used by the watcher's polling
   * fallback, and by "refresh index" when native events are unavailable.
   */
  async sync({ max = 4000 } = {}) {
    const t0 = performance.now();
    const ex = this.excluded();
    const seen = new Set();
    const changed = [];
    const getRow = this.db.prepare('SELECT id, mtime, size FROM file_index WHERE path_key=?');
    await this.walk(
      this.root,
      ex,
      (f) => {
        const key = normKey(f);
        seen.add(key);
        let st;
        try {
          st = fs.statSync(f);
        } catch {
          return;
        }
        const row = getRow.get(key);
        if (!row || row.mtime !== Math.round(st.mtimeMs) || row.size !== st.size) changed.push(f);
      },
      0,
      { bulkLimit: 2000 }
    );
    const removed = [];
    for (const r of this.db.prepare('SELECT path_key FROM file_index').all()) {
      if (seen.has(r.path_key)) continue;
      // Only drop rows whose file is genuinely gone: skipped directories (bulk,
      // dotfolders) are simply not walked.
      if (!fs.existsSync(r.path_key)) removed.push(r.path_key);
    }
    let indexed = 0;
    for (const f of changed.slice(0, max)) {
      try {
        await this.indexFile(f, { force: true });
        indexed++;
      } catch {
        this.stats.failed++;
      }
    }
    for (const key of removed) this.removeFile(key);
    return {
      scanned: seen.size,
      changed: changed.length,
      removed: removed.length,
      indexed,
      ms: Math.round(performance.now() - t0),
    };
  }

  removeFile(file) {
    const key = normKey(file);
    const row = this.db.prepare('SELECT id FROM file_index WHERE path_key=?').get(key);
    if (!row) return { removed: 0 };
    this.db.exec('BEGIN IMMEDIATE');
    try {
      const rows = this.db.prepare('SELECT id, heading, text FROM chunk WHERE file_id=?').all(row.id);
      const del = this.db.prepare("INSERT INTO chunk_fts(chunk_fts, rowid, heading, text) VALUES('delete',?,?,?)");
      for (const r of rows) del.run(r.id, r.heading, r.text);
      this.db.prepare('DELETE FROM vec WHERE file_id=?').run(row.id);
      this.db.prepare('DELETE FROM chunk WHERE file_id=?').run(row.id);
      this.db.prepare('DELETE FROM file_index WHERE id=?').run(row.id);
      this.db.exec('COMMIT');
    } catch {
      this.db.exec('ROLLBACK');
    }
    return { removed: 1 };
  }

  status() {
    return {
      files: this.db.prepare('SELECT COUNT(*) n FROM file_index').get().n,
      chunks: this.db.prepare('SELECT COUNT(*) n FROM chunk').get().n,
      vectors: this.db.prepare('SELECT COUNT(*) n FROM vec').get().n,
      failed: this.db.prepare("SELECT COUNT(*) n FROM file_index WHERE status!='ok'").get().n,
      excluded: this.db.prepare('SELECT path_key FROM excluded').all().map((r) => r.path_key),
      running: this.running,
      stats: { ...this.stats },
      skipped_bulk_dirs: this.skippedDirs,
    };
  }

  clear() {
    this.db.exec('BEGIN IMMEDIATE');
    try {
      this.db.exec('DELETE FROM chunk_fts');
      this.db.exec('DELETE FROM vec');
      this.db.exec('DELETE FROM chunk');
      this.db.exec('DELETE FROM file_index');
      this.db.exec('COMMIT');
    } catch {
      this.db.exec('ROLLBACK');
    }
    this.stats = { scanned: 0, indexed: 0, skipped: 0, failed: 0, chunks: 0, bytes: 0, ms: 0 };
    this.skippedDirs = [];
    return { cleared: true };
  }
}

export { isInside };
