// File operation engine.
//
// Every mutation goes through an operation record and produces a stack of
// *undo steps*, each carrying the fingerprint of the state it expects to find
// before it may be reversed. That is what makes undo safe: reversing a folder
// creation is only allowed while the folder is still empty and its mtime is
// unchanged, so undo can never silently delete work that appeared afterwards
// (the exact bug people report about Explorer's Ctrl+Z).
//
// Long running work is cooperative and cancellable: the copy loop checks a
// cancel flag between chunks, so "cancel" cancels rather than waits.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { createHash } from 'node:crypto';
import { Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { normKey } from './db.mjs';
import { rekeyPaths, copyPaths, dropPaths, restream } from './tagsync.mjs';
import { extractEntry, listArchive, createZip, createTar, archiveKindOf } from './archive.mjs';
import { splitFile, joinParts, mergeFiles } from './pieces.mjs';
import { encryptFile, decryptFile } from './crypt.mjs';

const TRASH_DIR = '.sift-trash';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Streamed sha256 of a file: never loads the whole file into memory. */
export function hashFileSha256(p) {
  return new Promise((resolve, reject) => {
    const h = createHash('sha256');
    const rs = fs.createReadStream(p);
    rs.on('data', (c) => h.update(c));
    rs.on('error', reject);
    rs.on('end', () => resolve(h.digest('hex')));
  });
}

/**
 * Verify a copy against its source. Resolves true on a match; throws with a
 * clear message on a mismatch, so a caller can fail the item honestly instead
 * of reporting a corrupt copy as done.
 */
export async function verifyFileCopy(src, target) {
  const [a, b] = await Promise.all([hashFileSha256(src), hashFileSha256(target)]);
  if (a !== b) {
    throw new Error(
      `verification failed for ${path.basename(src)}: copy does not match source (sha256 ${b} != ${a})`
    );
  }
  return true;
}

async function fingerprint(p) {
  try {
    const st = await fsp.lstat(p);
    return {
      exists: true,
      mtime: Math.round(st.mtimeMs),
      size: st.size,
      dir: st.isDirectory(),
      ino: st.ino,
    };
  } catch (e) {
    if (e.code === 'ENOENT') return { exists: false };
    throw e;
  }
}

/**
 * Set a path's dates and read-only flag. `before` is its stat. A field that
 * is null is left as it was; `mode` (from a stat) restores the mode whole and
 * wins over `readonly`.
 */
async function setAttrs(p, { atime, mtime, readonly, mode }, before) {
  const isDir = before.isDirectory();
  const wasReadonly = !isDir && (before.mode & 0o222) === 0;
  // Windows refuses to set the dates of a read-only file.
  if (wasReadonly && (atime != null || mtime != null)) await fsp.chmod(p, before.mode | 0o200);
  if (atime != null || mtime != null) {
    const a = atime != null ? atime : before.atimeMs;
    const m = mtime != null ? mtime : before.mtimeMs;
    await fsp.utimes(p, a / 1000, m / 1000);
  }
  if (!isDir) {
    if (mode != null) await fsp.chmod(p, mode & 0o7777);
    else if (readonly === true) await fsp.chmod(p, before.mode & ~0o222 & 0o7777);
    else if (readonly === false) await fsp.chmod(p, (before.mode | 0o200) & 0o7777);
    else if (wasReadonly && (atime != null || mtime != null)) await fsp.chmod(p, before.mode & 0o7777);
  }
}

function sameFingerprint(a, b) {
  if (!a || !b) return false;
  if (a.exists !== b.exists) return false;
  if (!a.exists) return true;
  return a.mtime === b.mtime && a.size === b.size && a.dir === b.dir;
}

export class OperationEngine extends EventEmitter {
  constructor({ db, root, dataDir }) {
    super();
    this.db = db;
    this.root = root;
    this.dataDir = dataDir;
    this.trashDir = path.join(dataDir, TRASH_DIR);
    this.current = null;
    this.paused = false;
    this.cancelled = new Set();
    this.live = []; // in-flight items for the UI
    this.finished = []; // recent finished ops for the UI strip
    this._queue = Promise.resolve();
    this._seq = 0;
  }

  async init() {
    await fsp.mkdir(this.trashDir, { recursive: true });
    // Anything left 'running' from a previous crash is not running now.
    this.db
      .prepare("UPDATE op SET status='failed', error='interrupted by restart' WHERE status IN ('queued','running')")
      .run();
  }

  // ---------------------------------------------------------------- preview
  /**
   * Describe what an operation *would* do without touching disk. The UI renders
   * this as a confirmation sheet: never perform a move when a copy was meant.
   */
  async preview({ kind, sources, dest }) {
    const show = (p) => (p ? '/' + path.relative(this.root, p).split(path.sep).join('/') : '');
    const items = [];
    for (const src of sources) {
      let st;
      try {
        st = await fsp.lstat(src);
      } catch {
        throw Object.assign(new Error(`source no longer exists: ${path.basename(src)}`), { status: 404 });
      }
      const target = dest ? path.join(dest, path.basename(src)) : dest;
      let conflict = null;
      if (target) {
        const t = await fingerprint(target);
        if (t.exists) conflict = 'destination exists';
        else {
          try {
            const parent = await fingerprint(path.dirname(target));
            if (!parent.exists) conflict = 'destination folder does not exist';
            else if (!parent.dir) conflict = 'destination parent is a file';
          } catch {
            conflict = 'destination not accessible';
          }
        }
      }
      let count = 0;
      let bytes = st.size;
      if (st.isDirectory()) {
        const walk = await this._measure(src);
        count = walk.files;
        bytes = walk.bytes;
      } else count = 1;
      items.push({
        source: src,
        target,
        kind: st.isDirectory() ? 'directory' : 'file',
        bytes,
        count,
        conflict,
      });
    }
    const reversible = kind === 'copy' || kind === 'move' || kind === 'mkdir';
    return {
      kind,
      dest: dest || null,
      items: items.map((i) => ({ ...i, source_label: show(i.source), target_label: show(i.target) })),
      total_bytes: items.reduce((a, b) => a + b.bytes, 0),
      total_items: items.reduce((a, b) => a + b.count, 0),
      conflicts: items.filter((i) => i.conflict).length,
      reversible,
      // Be explicit: the label the user reads before anything happens.
      description:
        kind === 'move'
          ? `Move ${items.length} item(s) to ${show(dest)} — the source will no longer exist.`
          : kind === 'copy'
            ? `Copy ${items.length} item(s) to ${show(dest)} — the source is left untouched.`
            : kind === 'delete'
              ? `Move ${items.length} item(s) to Sift's recycle area — restorable from operation history.`
              : kind === 'mkdir'
                ? `Create folder ${show(dest)}.`
                : `${kind} ${items.length} item(s).`,
    };
  }

  async _measure(p, acc = { files: 0, bytes: 0 }) {
    let st;
    try {
      st = await fsp.lstat(p);
    } catch {
      return acc;
    }
    if (st.isDirectory()) {
      let entries = [];
      try {
        entries = await fsp.readdir(p);
      } catch {
        return acc;
      }
      for (const e of entries) await this._measure(path.join(p, e), acc);
    } else {
      acc.files++;
      acc.bytes += st.size;
    }
    return acc;
  }

  // ------------------------------------------------------------- submission
  /** Queue an operation. Resolves when it has finished (or been cancelled). */
  submit(spec) {
    const id = Number(
      this.db
        .prepare(
          `INSERT INTO op(ts,kind,status,source,dest,items,error,detail,undoable)
           VALUES(?,?,?,?,?,?,NULL,?,?)`
        )
        .run(
          Date.now(),
          spec.kind,
          'queued',
          spec.sources?.length === 1 ? spec.sources[0] : JSON.stringify(spec.sources || []),
          spec.dest || null,
          spec.sources?.length || 1,
          JSON.stringify({ options: spec.options || {} }),
          ['delete', 'copy', 'move', 'mkdir', 'rename', 'extract', 'archive-create', 'duplicate', 'attrs', 'split', 'join', 'merge', 'sync', 'encrypt', 'decrypt'].includes(spec.kind) ? 1 : 0
        ).lastInsertRowid
    );
    const op = { id, ...spec, cancelRequested: false };
    this._queue = this._queue.then(() => this._run(op)).catch((e) => {
      this.emit('op-error', { id, error: String(e?.message || e) });
    });
    return this._queue.then(() => this.getOp(id));
  }

  getOp(id) {
    const row = this.db.prepare('SELECT * FROM op WHERE id=?').get(id);
    if (!row) return null;
    const steps = this.db
      .prepare('SELECT id,kind,status,blocked_reason FROM undo_step WHERE op_id=? ORDER BY seq')
      .all(id);
    return { ...row, steps };
  }

  cancel(id) {
    this.cancelled.add(Number(id));
    if (this.current && this.current.id === Number(id)) this.current.cancelRequested = true;
    return { ok: true, id: Number(id) };
  }

  pause() {
    this.paused = true;
    return { paused: true };
  }

  resume() {
    this.paused = false;
    this.emit('resume');
    return { paused: false };
  }

  _waitWhilePaused(op) {
    if (!this.paused) return Promise.resolve();
    return new Promise((resolve) => {
      const check = () => {
        if (!this.paused || op.cancelRequested) {
          this.off('resume', check);
          resolve();
        }
      };
      this.on('resume', check);
      // also poll: cancellation while paused should not deadlock the queue
      const t = setInterval(() => {
        if (!this.paused || op.cancelRequested) {
          clearInterval(t);
          check();
        }
      }, 250);
    });
  }

  _isCancelled(op) {
    return op.cancelRequested || this.cancelled.has(op.id);
  }

  _progress(op, patch) {
    const live = {
      id: op.id,
      kind: op.kind,
      status: 'running',
      ...patch,
      ts: Date.now(),
    };
    const i = this.live.findIndex((o) => o.id === op.id);
    if (i >= 0) this.live[i] = live;
    else this.live.push(live);
    // Batched to the UI: the client polls /api/ops/live (see ARCHITECTURE.md for
    // why we prefer one small poll over a per-chunk event storm).
    this.emit('progress', live);
  }

  async _run(op) {
    await this._waitWhilePaused(op);
    if (this._isCancelled(op)) {
      this.db.prepare("UPDATE op SET status='cancelled' WHERE id=?").run(op.id);
      return;
    }
    this.current = op;
    this.db.prepare("UPDATE op SET status='running' WHERE id=?").run(op.id);
    this._progress(op, { done_bytes: 0, total_bytes: op.total_bytes || 0, done_items: 0 });
    try {
      let result;
      if (op.kind === 'copy' || op.kind === 'duplicate') result = await this._copyMany(op);
      else if (op.kind === 'attrs') result = await this._attrs(op);
      else if (op.kind === 'split' || op.kind === 'join' || op.kind === 'merge') result = await this._pieces(op);
      else if (op.kind === 'sync') result = await this._sync(op);
      else if (op.kind === 'encrypt' || op.kind === 'decrypt') result = await this._crypt(op);
      else if (op.kind === 'move') result = await this._moveMany(op);
      else if (op.kind === 'rename') result = await this._rename(op);
      else if (op.kind === 'delete') result = await this._deleteMany(op);
      else if (op.kind === 'mkdir') result = await this._mkdir(op);
      else if (op.kind === 'extract') result = await this._extract(op);
      else if (op.kind === 'archive-create') result = await this._archiveCreate(op);
      else throw new Error(`unknown operation ${op.kind}`);

      const cancelled = result?.cancelled || this._isCancelled(op);
      this.db
        .prepare("UPDATE op SET status=?, bytes=?, items=?, error=? WHERE id=?")
        .run(cancelled ? 'cancelled' : 'done', result?.bytes || 0, result?.items || 0, null, op.id);
      this.live = this.live.filter((o) => o.id !== op.id);
      this.finished.unshift({ ...this.getOp(op.id), ts: Date.now() });
      this.finished = this.finished.slice(0, 40);
      this.emit('op-done', { id: op.id, cancelled, result });
    } catch (e) {
      this.db.prepare("UPDATE op SET status='failed', error=? WHERE id=?").run(String(e?.message || e), op.id);
      this.live = this.live.filter((o) => o.id !== op.id);
      this.finished.unshift({ ...this.getOp(op.id), ts: Date.now() });
      this.finished = this.finished.slice(0, 40);
    } finally {
      this.current = null;
      this.cancelled.delete(op.id);
    }
  }

  /**
   * Sift has moved `from` to `to`: what the database says about the path goes
   * with it (tags, a folder's colour, its exclusion from the index). Where the
   * move was a copy to another volume, the file's own copy of its tags did not
   * come along, and is written again. Never fails the operation: the file has
   * moved either way.
   */
  async _moved(from, to, crossed = false) {
    try {
      const r = rekeyPaths(this.db, from, to);
      if (crossed && r.moved) await restream(this.db, to);
    } catch (e) {
      this.emit('note', { message: `tags did not follow ${path.basename(to)}: ${e?.message || e}` });
    }
  }

  /**
   * Sift has copied `from` to `to`, all of it. The copy has what the original
   * has: its tags, written into the copy as well, a folder's colour, its
   * exclusion from the index. Never fails the operation.
   */
  async _copied(from, to) {
    try {
      const r = copyPaths(this.db, from, to);
      if (r.copied) await restream(this.db, to);
    } catch (e) {
      this.emit('note', { message: `tags were not copied with ${path.basename(to)}: ${e?.message || e}` });
    }
  }

  _dropped(p) {
    try {
      dropPaths(this.db, p);
    } catch {
      /* the path is gone either way */
    }
  }

  /**
   * Dates and the read-only flag, for each source: options { mtime, atime,
   * readonly } (an omitted one is left as it is). What each was before is an
   * undo step. On Windows a read-only file's dates cannot be set, so a file
   * is made writable first and given its final read-only state last.
   */
  async _attrs(op) {
    const o = op.options || {};
    let items = 0;
    let seq = 0;
    for (const p of op.sources) {
      if (this._isCancelled(op)) return { cancelled: true, items };
      const before = await fsp.stat(p);
      const was = { path: p, atime: before.atimeMs, mtime: before.mtimeMs, mode: before.mode };
      await setAttrs(p, {
        atime: o.atime != null ? Number(o.atime) : null,
        mtime: o.mtime != null ? Number(o.mtime) : null,
        readonly: before.isDirectory() ? null : o.readonly ?? null,
        mode: null,
      }, before);
      this._addStep(op, seq++, 'attrs-back', was, { path: p, expect: await fingerprint(p) });
      items++;
      this._progress(op, { done_items: items, current: path.basename(p) });
    }
    return { items };
  }

  /**
   * Split, join and merge (pieces.mjs). Each makes new files only; undoing it
   * removes what it made, while nothing has changed them since.
   */
  async _pieces(op) {
    const o = op.options || {};
    let bytes = 0;
    const onBytes = (n) => {
      bytes = n;
      this._progress(op, { done_bytes: n, current: path.basename(op.sources[0]) });
    };
    const cancelled = () => this._isCancelled(op);
    let made;
    if (op.kind === 'split') made = (await splitFile(op.sources[0], Number(o.partSize), { destDir: op.dest || undefined, onBytes, cancelled })).made;
    else if (op.kind === 'join') made = [(await joinParts(op.sources[0], { destDir: op.dest || null, onBytes, cancelled })).target];
    else made = [(await mergeFiles(op.sources, o.target, { separator: o.separator, onBytes, cancelled })).target];
    let seq = 0;
    for (const p of made) this._addStep(op, seq++, 'remove', { path: p }, { path: p, expect: await fingerprint(p) });
    // What the page shows when it is done: the files made.
    this.db.prepare('UPDATE op SET detail=? WHERE id=?').run(JSON.stringify({ options: o, made }), op.id);
    return { bytes, items: made.length };
  }

  /**
   * A folder sync (foldercompare.mjs planned it): options { left, right,
   * steps }. A copy makes a new file; a replace sends the old one to the
   * recycle area first and then copies; a recycle sends one there. Each is a
   * step of undo, so the whole sync can be taken back.
   */
  async _sync(op) {
    const o = op.options || {};
    const roots = { left: o.left, right: o.right };
    let seq = 0;
    let bytes = 0;
    let items = 0;
    let batchDir = null;
    const manifest = { id: `${Date.now().toString(36)}-${op.id}`, created_at: Date.now(), items: [] };
    const recycle = async (p) => {
      if (!batchDir) {
        batchDir = path.join(this.trashDir, manifest.id);
        await fsp.mkdir(batchDir, { recursive: true });
      }
      const kept = path.join(batchDir, `${seq}-${path.basename(p)}`);
      // Measured as a delete measures, so the recycle area can say its size.
      const st = await fsp.lstat(p);
      const measured = st.isDirectory() ? await this._measure(p) : { files: 1, bytes: st.size };
      let crossed = false;
      try {
        await this._renamePath(p, kept);
      } catch (e) {
        if (e.code !== 'EXDEV') throw e;
        crossed = true;
        await this._copyOne(op, p, kept, () => {}, op.id, () => false);
        await fsp.rm(p, { recursive: true, force: true });
      }
      await this._moved(p, kept, crossed);
      manifest.items.push({ original: p, kept, bytes: measured.bytes, files: measured.files, expect: await fingerprint(kept) });
      this._addStep(op, seq++, 'restore', { from: kept, to: p, batch_id: manifest.id }, { from: kept, expect: await fingerprint(kept), to: p, expectTo: { exists: false } });
    };
    const copy = async (from, to) => {
      if ((await fingerprint(to)).exists) throw new Error(`${path.basename(to)} appeared on the other side during the sync: nothing was replaced`);
      await fsp.mkdir(path.dirname(to), { recursive: true });
      const r = await this._copyOne(op, from, to, (n) => {
        bytes += n;
        this._progress(op, { done_bytes: bytes, done_items: items, current: path.basename(from) });
      }, op.id, () => this._isCancelled(op));
      if (r.cancelled) return false;
      await this._copied(from, to);
      this._addStep(op, seq++, 'remove', { path: to }, { path: to, expect: await fingerprint(to) });
      return true;
    };
    try {
      for (const s of o.steps || []) {
        if (this._isCancelled(op)) return { cancelled: true, bytes, items };
        const parts = s.rel.split('/');
        const src = path.join(roots[s.from], ...parts);
        const dst = path.join(roots[s.to], ...parts);
        if (s.action === 'recycle') await recycle(src);
        else if (s.action === 'replace') {
          await recycle(dst);
          if (!(await copy(src, dst))) return { cancelled: true, bytes, items };
        } else if (!(await copy(src, dst))) return { cancelled: true, bytes, items };
        items++;
        this._progress(op, { done_bytes: bytes, done_items: items, current: s.rel });
      }
    } finally {
      if (batchDir) await fsp.writeFile(path.join(batchDir, 'manifest.json'), JSON.stringify(manifest, null, 2));
    }
    return { bytes, items };
  }

  /**
   * Encrypt or decrypt (crypt.mjs) into a new file, options { target }. The
   * password rides on the op as `secret`, which submit() keeps out of the
   * database, and is dropped here once it has been used.
   */
  async _crypt(op) {
    const secret = op.secret;
    op.secret = null;
    const target = op.options?.target;
    const run = op.kind === 'encrypt' ? encryptFile : decryptFile;
    const r = await run(op.sources[0], target, secret, {
      onBytes: (n) => this._progress(op, { done_bytes: n, current: path.basename(op.sources[0]) }),
      cancelled: () => this._isCancelled(op),
    });
    this._addStep(op, 0, 'remove', { path: r.target }, { path: r.target, expect: await fingerprint(r.target) });
    return { bytes: r.size, items: 1 };
  }

  _addStep(op, seq, kind, payload, guard = null) {
    this.db
      .prepare(
        `INSERT INTO undo_step(op_id,seq,kind,payload,guard,status,created_at)
         VALUES(?,?,?,?,?,'pending',?)`
      )
      .run(op.id, seq, kind, JSON.stringify(payload), guard ? JSON.stringify(guard) : null, Date.now());
  }

  // ------------------------------------------------------------------ copy
  async _copyMany(op) {
    let bytes = 0;
    let items = 0;
    let seq = 0;
    const targets = op.options?.targets;
    for (const [i, src] of op.sources.entries()) {
      if (this._isCancelled(op)) return { cancelled: true, bytes, items };
      // A duplicate names each copy itself, beside its original; a copy keeps
      // the name and goes into the destination folder.
      const target = targets?.[i] || (op.dest ? path.join(op.dest, path.basename(src)) : null);
      if (!target) throw new Error('copy requires a destination folder');
      if (targets && (await fingerprint(target)).exists) throw new Error(`${path.basename(target)} appeared while the duplicate waited: nothing was replaced`);
      // What a copy leaves when it stops part-way is in the undo history too.
      // A file that did not arrive whole is removed where it stops (_copyOne).
      // A folder is left with the files that did arrive, and until 1.7.0 that
      // was the end of it: no step, so nothing to undo, and a part of a folder
      // under the folder's own name.
      const leftBehind = async () => {
        const fp = await fingerprint(target);
        if (fp.exists) this._addStep(op, seq++, 'remove', { path: target, partial: true }, { path: target, expect: fp });
      };
      let r;
      try {
        r = await this._copyOne(op, src, target, (n) => {
          bytes += n;
          this._progress(op, { done_bytes: bytes, done_items: items, current: path.basename(src) });
        }, op.id, () => this._isCancelled(op));
      } catch (e) {
        await leftBehind().catch(() => {});
        throw e;
      }
      items += r.items;
      if (r.cancelled) {
        await leftBehind().catch(() => {});
        return { cancelled: true, bytes, items };
      }
      // Before the fingerprint: writing a tag into the copy is a change to it,
      // and the guard on undoing the copy is that nothing has changed since.
      await this._copied(src, target);
      this._addStep(op, seq++, 'remove', { path: target }, { path: target, expect: await fingerprint(target) });
    }
    return { bytes, items };
  }

  // Copy options ride on op.options: submit() spreads the spec into the op
  // (and persists the same options in the op row's detail JSON), so helpers
  // below read them from the op rather than threading new parameters through
  // every caller. A null op (undo's internal copy) means no options.
  _copyOptions(op) {
    const o = op?.options || {};
    return {
      verify: !!o.verify,
      speedCapBytes: Number(o.speedCapBytes) > 0 ? Number(o.speedCapBytes) : 0,
    };
  }

  async _copyOne(op, src, target, onBytes, _opId, isCancelled) {
    const st = await fsp.lstat(src);
    let items = 0;
    if (st.isDirectory()) {
      await fsp.mkdir(target, { recursive: true });
      const entries = await fsp.readdir(src);
      // Bounded parallelism for directory entries: many small files are
      // latency-bound, so 4 workers copying at once is a large win. This is
      // safe here because undo steps are recorded by _copyMany per top-level
      // source *after* the whole tree lands — entry order inside the tree
      // does not affect undo-step ordering, byte/item accounting is just
      // addition, and cancellation is a shared flag every worker checks
      // before picking up the next entry. A worker that fails stops the
      // others from starting new entries and its error is rethrown, so the
      // operation still fails honestly rather than half-reporting success.
      const CONCURRENCY = 4;
      let next = 0;
      let firstError = null;
      let cancelled = false;
      const worker = async () => {
        while (next < entries.length) {
          if (firstError) return;
          if (isCancelled()) {
            cancelled = true;
            return;
          }
          const e = entries[next++];
          const r = await this._copyOne(op, path.join(src, e), path.join(target, e), onBytes, _opId, isCancelled).catch(
            (err) => {
              if (!firstError) firstError = err;
              return { items: 0, cancelled: false };
            }
          );
          items += r.items;
          if (r.cancelled) cancelled = true;
        }
      };
      await Promise.all(Array.from({ length: Math.min(CONCURRENCY, entries.length) }, worker));
      if (firstError) throw firstError;
      if (cancelled) return { items, cancelled: true };
      await fsp.utimes(target, st.atime, st.mtime).catch(() => {});
      return { items, cancelled: false };
    }
    if (st.isSymbolicLink()) {
      const link = await fsp.readlink(src);
      await fsp.symlink(link, target).catch(() => {});
      return { items: 1, cancelled: false };
    }
    await fsp.mkdir(path.dirname(target), { recursive: true });
    try {
      await this._streamCopy(src, target, onBytes, isCancelled, op);
    } catch (e) {
      // Stopped part-way through a file. What has been written is the start of
      // the file under the file's own name, and that is worse than nothing: it
      // looks like the copy. It is removed, whether the copy was cancelled or
      // failed. Until 1.7.0 it was left where it was, and a cancelled copy
      // ended "failed", with the error "cancelled": the one test of cancelling
      // cancelled an operation that did not exist, and passed on either answer.
      await fsp.rm(target, { force: true }).catch(() => {});
      if (!e?.cancelled) throw e;
      return { items: 0, cancelled: true };
    }
    // options.verify: hash source and copy and compare. A mismatch throws,
    // which fails the whole operation — a corrupt copy is never "done", and is
    // not left under the file's name either.
    if (this._copyOptions(op).verify) {
      try {
        await verifyFileCopy(src, target);
      } catch (e) {
        await fsp.rm(target, { force: true }).catch(() => {});
        throw e;
      }
    }
    await fsp.utimes(target, st.atime, st.mtime).catch(() => {});
    return { items: 1, cancelled: false };
  }

  async _streamCopy(src, target, onBytes, isCancelled, op = null) {
    const { speedCapBytes } = this._copyOptions(op);
    const started = Date.now();
    let copied = 0;
    // The gate transform is where throttling, pause and cancel live: holding
    // a chunk here holds the whole pipeline through backpressure, and the
    // throttle wait is sliced so a pause or cancel is still noticed promptly
    // instead of only after the full delay.
    const gate = new Transform({
      transform: (chunk, _enc, cb) => {
        (async () => {
          if (isCancelled()) throw Object.assign(new Error('cancelled'), { cancelled: true });
          if (op) await this._waitWhilePaused(op);
          if (isCancelled()) throw Object.assign(new Error('cancelled'), { cancelled: true });
          copied += chunk.length;
          onBytes(chunk.length);
          if (speedCapBytes > 0) {
            // Ahead of the cap? Wait out the difference, in short slices.
            let aheadMs = (copied / speedCapBytes) * 1000 - (Date.now() - started);
            while (aheadMs > 0) {
              await sleep(Math.min(aheadMs, 50));
              if (isCancelled()) throw Object.assign(new Error('cancelled'), { cancelled: true });
              if (op) await this._waitWhilePaused(op);
              aheadMs = (copied / speedCapBytes) * 1000 - (Date.now() - started);
            }
          }
          cb(null, chunk);
        })().catch(cb);
      },
    });
    await pipeline(fs.createReadStream(src, { highWaterMark: 1024 * 1024 }), gate, fs.createWriteStream(target));
  }

  // The one place a path is renamed on the way to somewhere else. A test
  // replaces it to make a move behave as it does between two volumes, which
  // cannot be arranged on one disk.
  _renamePath(from, to) {
    return fsp.rename(from, to);
  }

  // ------------------------------------------------------------------ move
  async _moveMany(op) {
    let bytes = 0;
    let items = 0;
    let seq = 0;
    for (const src of op.sources) {
      if (this._isCancelled(op)) return { cancelled: true, bytes, items };
      const target = op.dest ? path.join(op.dest, path.basename(src)) : null;
      if (!target) throw new Error('move requires a destination folder');
      if (normKey(target) === normKey(src)) continue;
      const before = await fingerprint(src);
      let crossed = false;
      try {
        // Fast path: same volume rename is atomic and instant.
        await this._renamePath(src, target);
        items++;
        bytes += before.size || 0;
      } catch (e) {
        if (e.code !== 'EXDEV') throw e;
        crossed = true;
        // Cross-device: copy then delete, and record BOTH halves so undo is complete.
        const r = await this._copyOne(op, src, target, (n) => {
          bytes += n;
          this._progress(op, { done_bytes: bytes, done_items: items, current: path.basename(src) });
        }, op.id, () => this._isCancelled(op));
        if (r.cancelled) return { cancelled: true, bytes, items };
        await fsp.rm(src, { recursive: true, force: true });
        items += r.items;
      }
      await this._moved(src, target, crossed);
      this._addStep(
        op,
        seq++,
        'move-back',
        { from: target, to: src },
        { from: target, expect: await fingerprint(target), to: src, expectTo: { exists: false } }
      );
      this._progress(op, { done_bytes: bytes, done_items: items, current: path.basename(src) });
    }
    return { bytes, items };
  }

  // ----------------------------------------------------------------- rename
  async _rename(op) {
    const from = op.sources[0];
    const to = op.dest;
    if (!from || !to) throw new Error('rename requires a source and destination name');
    // Accept a bare new name ("three.md") or a full/relative destination path.
    const looksLikePath = path.isAbsolute(to) || to.includes(path.sep) || to.includes('/');
    const target = looksLikePath && path.isAbsolute(to) ? to : path.join(path.dirname(from), path.basename(to));
    const before = await fingerprint(from);
    const existing = await fingerprint(target);
    if (existing.exists && normKey(target) !== normKey(from)) {
      throw new Error(`"${path.basename(target)}" already exists`);
    }
    await fsp.rename(from, target);
    await this._moved(from, target);
    this._addStep(
      op,
      0,
      'rename-back',
      { from: target, to: from },
      { from: target, expect: await fingerprint(target), to: from, expectTo: existing }
    );
    this._progress(op, { done_bytes: before.size || 0, done_items: 1, current: to });
    return { bytes: before.size || 0, items: 1 };
  }

  // ----------------------------------------------------------------- delete
  async _deleteMany(op) {
    let bytes = 0;
    let items = 0;
    let seq = 0;
    const batchId = `${Date.now().toString(36)}-${op.id}`;
    const batchDir = path.join(this.trashDir, batchId);
    await fsp.mkdir(batchDir, { recursive: true });
    const manifest = { id: batchId, created_at: Date.now(), items: [] };
    for (const src of op.sources) {
      if (this._isCancelled(op)) break;
      const st = await fsp.lstat(src);
      const measured = st.isDirectory() ? await this._measure(src) : { files: 1, bytes: st.size };
      const kept = path.join(batchDir, `${seq}-${path.basename(src)}`);
      // "Recycle": move into the app's trash area so restore is instant and
      // never depends on the OS trash being present or enabled.
      let crossed = false;
      try {
        await this._renamePath(src, kept);
      } catch (e) {
        if (e.code !== 'EXDEV') throw e;
        crossed = true;
        await this._copyOne(op, src, kept, () => {}, op.id, () => false);
        await fsp.rm(src, { recursive: true, force: true });
      }
      // Its tags go into the recycle area with it, and come back out with it.
      await this._moved(src, kept, crossed);
      manifest.items.push({
        original: src,
        kept,
        bytes: measured.bytes,
        files: measured.files,
        expect: await fingerprint(kept),
      });
      this._addStep(
        op,
        seq++,
        'restore',
        { from: kept, to: src, batch_id: batchId },
        { from: kept, expect: await fingerprint(kept), to: src, expectTo: { exists: false } }
      );
      bytes += measured.bytes;
      items += measured.files;
      this._progress(op, { done_bytes: bytes, done_items: items, current: path.basename(src) });
    }
    await fsp.writeFile(path.join(batchDir, 'manifest.json'), JSON.stringify(manifest, null, 2));
    this.db
      .prepare("INSERT OR REPLACE INTO setting(key,value) VALUES('last_trash',?)")
      .run(JSON.stringify({ batchId, at: Date.now(), items: manifest.items.length }));
    return { bytes, items, cancelled: this._isCancelled(op) };
  }

  // ------------------------------------------------------- the recycle area
  /** Every deletion still held: one folder each, with its manifest. */
  async _trashBatches() {
    let names = [];
    try {
      names = await fsp.readdir(this.trashDir);
    } catch {
      return [];
    }
    const out = [];
    for (const id of names) {
      const dir = path.join(this.trashDir, id);
      let st;
      try {
        st = await fsp.lstat(dir);
      } catch {
        continue;
      }
      if (!st.isDirectory()) continue;
      let manifest = null;
      try {
        manifest = JSON.parse(await fsp.readFile(path.join(dir, 'manifest.json'), 'utf8'));
      } catch {
        /* a deletion that was interrupted has no manifest; it is still counted */
      }
      let bytes = 0;
      let files = 0;
      if (manifest?.items) {
        for (const it of manifest.items) {
          bytes += it.bytes || 0;
          files += it.files || 0;
        }
      } else {
        const m = await this._measure(dir).catch(() => ({ files: 0, bytes: 0 }));
        bytes = m.bytes;
        files = m.files;
      }
      out.push({ id, dir, created_at: manifest?.created_at || Math.round(st.mtimeMs), items: manifest?.items?.length ?? null, files, bytes });
    }
    return out.sort((a, b) => a.created_at - b.created_at);
  }

  async trashInfo() {
    const batches = await this._trashBatches();
    return {
      dir: this.trashDir,
      deletions: batches.length,
      files: batches.reduce((n, b) => n + b.files, 0),
      bytes: batches.reduce((n, b) => n + b.bytes, 0),
      oldest_at: batches[0]?.created_at ?? null,
      newest_at: batches[batches.length - 1]?.created_at ?? null,
    };
  }

  /**
   * Delete for good what the recycle area holds: all of it, or only deletions
   * older than `olderThanMs`. What was recorded for those files goes with them,
   * and the undo steps that would have restored them say why they cannot.
   * Refused while an operation is running: a delete in flight is writing here.
   */
  async emptyTrash({ olderThanMs = 0 } = {}) {
    if (this.current) throw Object.assign(new Error('an operation is running; empty the recycle area when it has finished'), { status: 409 });
    const now = Date.now();
    const batches = await this._trashBatches();
    let removed = 0;
    let kept = 0;
    let bytes = 0;
    let files = 0;
    const gone = new Set();
    for (const b of batches) {
      if (olderThanMs > 0 && now - b.created_at < olderThanMs) {
        kept++;
        continue;
      }
      await this._removeBatch(b, gone);
      removed++;
      bytes += b.bytes;
      files += b.files;
    }
    this._blockGone(gone);
    return { ok: true, removed, kept, files, bytes };
  }

  /**
   * Keep the recycle area within a limit a person set: deletions older than
   * `maxAgeMs` go, then the oldest until what is left is at most `maxBytes`.
   * Either 0 is no limit; both 0 do nothing. What goes is gone for good, and
   * undoing those deletions is no longer possible: which is why it is off
   * unless asked for, and said in the log when it does anything.
   */
  async trimTrash({ maxAgeMs = 0, maxBytes = 0, now = Date.now() } = {}) {
    if (!(maxAgeMs > 0) && !(maxBytes > 0)) return { ok: true, removed: 0, files: 0, bytes: 0, skipped: 'no limit' };
    if (this.current) return { ok: true, removed: 0, files: 0, bytes: 0, skipped: 'an operation is running' };
    const batches = (await this._trashBatches()).sort((a, b) => a.created_at - b.created_at);
    let total = batches.reduce((n, b) => n + b.bytes, 0);
    const gone = new Set();
    let removed = 0;
    let bytes = 0;
    let files = 0;
    for (const b of batches) {
      const tooOld = maxAgeMs > 0 && now - b.created_at > maxAgeMs;
      const tooBig = maxBytes > 0 && total > maxBytes;
      if (!tooOld && !tooBig) continue;
      await this._removeBatch(b, gone);
      total -= b.bytes;
      removed++;
      bytes += b.bytes;
      files += b.files;
    }
    this._blockGone(gone);
    return { ok: true, removed, files, bytes, left: total };
  }

  async _removeBatch(b, gone) {
    await fsp.rm(b.dir, { recursive: true, force: true });
    this._dropped(b.dir);
    gone.add(b.id);
  }

  /** Undo steps that would restore from a batch that is gone can no longer run. */
  _blockGone(gone) {
    if (gone.size) {
      const pending = this.db.prepare("SELECT id, payload FROM undo_step WHERE kind='restore' AND status='pending'").all();
      const block = this.db.prepare("UPDATE undo_step SET status='blocked', blocked_reason=? WHERE id=?");
      for (const s of pending) {
        let batch = null;
        try {
          batch = JSON.parse(s.payload).batch_id;
        } catch {
          /* a step this code did not write */
        }
        if (gone.has(batch)) block.run('the recycle area was emptied', s.id);
      }
    }
  }

  // --------------------------------------------------------------- archives
  // Extract one entry (options.entry) or every entry of an archive into
  // op.dest. Each written file gets a 'remove' undo step, like a copy.
  async _extract(op) {
    const archive = op.sources[0];
    if (!archive || !op.dest) throw new Error('extract requires an archive and a destination folder');
    await fsp.mkdir(op.dest, { recursive: true });
    const listing = listArchive(archive);
    const wanted = op.options?.entry ? [op.options.entry] : listing.entries.filter((e) => !e.dir).map((e) => e.name);
    let bytes = 0;
    let items = 0;
    let seq = 0;
    for (const name of wanted) {
      if (this._isCancelled(op)) return { cancelled: true, bytes, items };
      const written = extractEntry(archive, name, op.dest);
      const st = await fsp.lstat(written);
      bytes += st.size;
      items++;
      this._addStep(op, seq++, 'remove', { path: written }, { path: written, expect: await fingerprint(written) });
      this._progress(op, { done_bytes: bytes, done_items: items, current: name });
    }
    return { bytes, items };
  }

  // Create a ZIP at op.dest from op.sources. Undo removes the new archive;
  // the sources are never touched.
  async _archiveCreate(op) {
    if (!op.dest) throw new Error('archive-create requires a destination .zip path');
    // The name says which: .zip, .tar, or .tar.gz / .tgz.
    const kind = archiveKindOf(op.dest);
    if (kind === 'tar' || kind === 'tar.gz') createTar(op.sources, op.dest, { gzip: kind === 'tar.gz' });
    else createZip(op.sources, op.dest);
    const st = await fsp.lstat(op.dest);
    this._addStep(op, 0, 'remove', { path: op.dest }, { path: op.dest, expect: await fingerprint(op.dest) });
    this._progress(op, { done_bytes: st.size, done_items: op.sources.length, current: path.basename(op.dest) });
    return { bytes: st.size, items: op.sources.length };
  }

  // ------------------------------------------------------------------ mkdir
  async _mkdir(op) {
    const target = op.dest || op.sources?.[0];
    if (!target) throw new Error('mkdir requires a path');
    await fsp.mkdir(target, { recursive: false });
    // Guard: only removable while it is *still empty and untouched*. This is
    // precisely the check Explorer's undo was reported to be missing.
    this._addStep(
      op,
      0,
      'rmdir',
      { path: target },
      { path: target, expect: await fingerprint(target), requireEmpty: true }
    );
    this._progress(op, { done_bytes: 0, done_items: 1, current: path.basename(target) });
    return { bytes: 0, items: 1 };
  }

  // ------------------------------------------------------------------- undo
  /** Last N operations that still have pending undo steps, newest first. */
  undoHistory(limit = 30) {
    const rows = this.db
      .prepare(
        `SELECT o.id AS op_id, o.kind, o.ts, o.source, o.dest, o.status,
                COUNT(s.id) AS steps,
                SUM(CASE WHEN s.status='pending' THEN 1 ELSE 0 END) AS pending
           FROM op o JOIN undo_step s ON s.op_id = o.id
          GROUP BY o.id HAVING pending > 0
          ORDER BY o.ts DESC LIMIT ?`
      )
      .all(limit);
    return rows.map((r) => {
      const steps = this.db
        .prepare('SELECT id,kind,status,payload,guard,blocked_reason FROM undo_step WHERE op_id=? ORDER BY seq')
        .all(r.op_id)
        .map((s) => ({ ...s, payload: JSON.parse(s.payload), guard: s.guard ? JSON.parse(s.guard) : null }));
      return { ...r, steps };
    });
  }

  /** Dry-run the guards so the UI can show which steps would be blocked. */
  async inspectUndo(opId) {
    const steps = this.db
      .prepare('SELECT * FROM undo_step WHERE op_id=? AND status=? ORDER BY seq')
      .all(opId, 'pending');
    const out = [];
    for (const s of steps) {
      const payload = JSON.parse(s.payload);
      const guard = s.guard ? JSON.parse(s.guard) : null;
      const check = await this._checkGuard(guard, payload);
      out.push({
        id: s.id,
        kind: s.kind,
        payload,
        would_block: check.blocked,
        reason: check.reason,
      });
    }
    return { op_id: opId, steps: out, blocked: out.filter((s) => s.would_block).length };
  }

  async _checkGuard(guard, payload) {
    if (!guard) return { blocked: false };
    if (guard.path) {
      const now = await fingerprint(guard.path);
      if (guard.expect && !sameFingerprint(guard.expect, now)) {
        if (!now.exists) return { blocked: true, reason: `missing: ${path.basename(guard.path)} no longer exists` };
        if (guard.expect.mtime !== now.mtime || guard.expect.size !== now.size)
          return {
            blocked: true,
            reason: `modified since the operation: ${path.basename(guard.path)} (mtime/size changed)`,
          };
      }
      if (guard.requireEmpty) {
        try {
          const entries = await fsp.readdir(guard.path);
          if (entries.length)
            return {
              blocked: true,
              reason: `${path.basename(guard.path)} now contains ${entries.length} item(s) — it was modified after creation`,
            };
        } catch {
          /* not a directory any more: the fingerprint check above catches it */
        }
      }
    }
    if (guard.to) {
      const atTarget = await fingerprint(guard.to);
      const expect = guard.expectTo;
      if (expect && atTarget.exists !== !!expect.exists) {
        return {
          blocked: true,
          reason: `destination ${path.basename(guard.to)} is ${expect.exists ? 'missing' : 'already occupied'}`,
        };
      }
    }
    if (payload?.kind === 'restore' && payload.from) {
      // nothing extra: the guard covers it
    }
    return { blocked: false };
  }

  /**
   * Reverse an operation. Each step is attempted in reverse order; a step whose
   * guard fails is marked `blocked` and left alone — undo reports partial
   * success instead of plowing ahead and destroying data.
   */
  async undo(opId) {
    const op = this.db.prepare('SELECT * FROM op WHERE id=?').get(opId);
    if (!op) throw new Error('no such operation');
    const steps = this.db
      .prepare("SELECT * FROM undo_step WHERE op_id=? AND status='pending' ORDER BY seq DESC")
      .all(opId);
    if (!steps.length) return { op_id: opId, applied: [], blocked: [], note: 'nothing to undo' };

    const applied = [];
    const blocked = [];
    for (const s of steps) {
      const payload = JSON.parse(s.payload);
      const guard = s.guard ? JSON.parse(s.guard) : null;
      const check = await this._checkGuard(guard, payload);
      if (check.blocked) {
        this.db
          .prepare("UPDATE undo_step SET status='blocked', blocked_reason=? WHERE id=?")
          .run(check.reason, s.id);
        blocked.push({ id: s.id, kind: s.kind, reason: check.reason, payload });
        continue;
      }
      try {
        await this._applyStep(s.kind, payload);
        this.db.prepare("UPDATE undo_step SET status='applied', applied_at=? WHERE id=?").run(Date.now(), s.id);
        applied.push({ id: s.id, kind: s.kind, payload });
      } catch (e) {
        this.db
          .prepare("UPDATE undo_step SET status='blocked', blocked_reason=? WHERE id=?")
          .run(String(e?.message || e), s.id);
        blocked.push({ id: s.id, kind: s.kind, reason: String(e?.message || e), payload });
      }
    }
    const counts = this.db
      .prepare(
        `SELECT SUM(CASE WHEN status='pending' THEN 1 ELSE 0 END) AS pending,
                SUM(CASE WHEN status='blocked' THEN 1 ELSE 0 END) AS blocked,
                COUNT(*) AS total
           FROM undo_step WHERE op_id=?`
      )
      .get(opId);
    // "Fully undone" means every step was reversed. Blocked steps leave the
    // operation in a partial state, which we report rather than hide.
    const fully = (counts.pending || 0) === 0 && (counts.blocked || 0) === 0;
    if (fully) this.db.prepare("UPDATE op SET status='undone' WHERE id=?").run(opId);
    else this.db.prepare("UPDATE op SET status='partially_undone' WHERE id=?").run(opId);
    return {
      op_id: opId,
      applied,
      blocked,
      pending: counts.pending || 0,
      blocked_count: counts.blocked || 0,
      fully_undone: fully,
      partial: !fully,
      note: fully ? 'all steps reversed' : `${blocked.length} step(s) refused because the file system changed since the operation`,
    };
  }

  async _applyStep(kind, p) {
    if (kind === 'remove') {
      await fsp.rm(p.path, { recursive: true, force: true });
      this._dropped(p.path);
    } else if (kind === 'move-back' || kind === 'rename-back' || kind === 'restore') {
      await fsp.mkdir(path.dirname(p.to), { recursive: true });
      let crossed = false;
      try {
        await this._renamePath(p.from, p.to);
      } catch (e) {
        if (e.code !== 'EXDEV') throw e;
        crossed = true;
        await this._copyOne(null, p.from, p.to, () => {}, null, () => false);
        await fsp.rm(p.from, { recursive: true, force: true });
      }
      await this._moved(p.from, p.to, crossed);
    } else if (kind === 'rmdir') {
      await fsp.rmdir(p.path); // throws ENOTEMPTY if someone added files: correct behaviour
      this._dropped(p.path);
    } else if (kind === 'attrs-back') {
      const now = await fsp.stat(p.path);
      await setAttrs(p.path, { atime: p.atime, mtime: p.mtime, readonly: null, mode: p.mode }, now);
    } else {
      throw new Error(`cannot reverse step ${kind}`);
    }
  }

  /** Re-run a delete from operation history (undo the undo). */
  async redoStep(stepId) {
    const s = this.db.prepare('SELECT * FROM undo_step WHERE id=?').get(stepId);
    if (!s) throw new Error('no such step');
    if (s.status !== 'applied') throw new Error('only applied steps can be redone');
    const payload = JSON.parse(s.payload);
    if (s.kind !== 'restore' && s.kind !== 'move-back' && s.kind !== 'rename-back') {
      throw new Error(`redo is not supported for ${s.kind}`);
    }
    await fsp.mkdir(path.dirname(payload.from), { recursive: true });
    await fsp.rename(payload.to, payload.from);
    await this._moved(payload.to, payload.from);
    this.db.prepare("UPDATE undo_step SET status='pending', applied_at=NULL WHERE id=?").run(stepId);
    return { ok: true, step_id: stepId };
  }

  /**
   * Redo a whole operation that was fully undone: re-apply it as a NEW
   * submitted operation (so it gets its own ledger row and its own undo
   * steps), but only after checking the preconditions the undo left behind.
   * Undo put the world back the way the original operation found it, so redo
   * requires exactly that state: the sources the original consumed must
   * exist again, and the targets it created must be free. If anything has
   * changed since the undo, redo refuses with a clear reason rather than
   * clobbering whatever is there now.
   */
  async redo(opId) {
    const row = this.db.prepare('SELECT * FROM op WHERE id=?').get(opId);
    if (!row) throw new Error('no such operation');
    if (row.status !== 'undone') {
      throw new Error(`only undone operations can be redone (this one is ${row.status})`);
    }
    const kind = row.kind;
    // The op row stores a single source bare, several as a JSON array.
    let sources = [];
    if (row.source) {
      try {
        const parsed = JSON.parse(row.source);
        sources = Array.isArray(parsed) ? parsed : [row.source];
      } catch {
        sources = [row.source];
      }
    }
    let options = {};
    try {
      options = JSON.parse(row.detail || '{}')?.options || {};
    } catch {
      options = {};
    }
    const dest = row.dest || null;

    const exists = async (p) => (await fingerprint(p)).exists;
    const requireSource = async (p) => {
      if (!(await exists(p))) {
        throw new Error(`cannot redo ${kind}: source no longer exists: ${path.basename(p)}`);
      }
    };
    const requireFree = async (p) => {
      if (await exists(p)) {
        throw new Error(`cannot redo ${kind}: destination already exists: ${path.basename(p)}`);
      }
    };

    if (kind === 'duplicate') {
      const targets = options?.targets || [];
      for (const [i, src] of sources.entries()) {
        await requireSource(src);
        if (targets[i]) await requireFree(targets[i]);
      }
    } else if (kind === 'copy' || kind === 'move') {
      if (!dest) throw new Error(`cannot redo ${kind}: the original operation had no destination folder`);
      for (const src of sources) {
        // Undo of a copy removed the copy (source was never consumed, but it
        // must still be there to copy again); undo of a move put the item
        // back at the source. Either way: source present, target free.
        await requireSource(src);
        await requireFree(path.join(dest, path.basename(src)));
      }
    } else if (kind === 'rename') {
      const from = sources[0];
      if (!from || !dest) throw new Error('cannot redo rename: the original operation is missing its source or new name');
      await requireSource(from);
      // Resolve the target the same way _rename does.
      const looksLikePath = path.isAbsolute(dest) || dest.includes(path.sep) || dest.includes('/');
      const target = looksLikePath && path.isAbsolute(dest) ? dest : path.join(path.dirname(from), path.basename(dest));
      if (normKey(target) !== normKey(from)) await requireFree(target);
    } else if (kind === 'delete') {
      // Undo restored the deleted items to their original paths; redoing the
      // delete requires them to still be there.
      for (const src of sources) await requireSource(src);
    } else if (kind === 'mkdir') {
      const target = dest || sources[0];
      if (!target) throw new Error('cannot redo mkdir: the original operation had no path');
      await requireFree(target);
      return this.submit({ kind, sources: [target], dest: target, options });
    } else {
      throw new Error(`redo is not supported for ${kind}`);
    }
    return this.submit({ kind, sources, dest, options });
  }

  liveOps() {
    return { live: this.live, finished: this.finished.slice(0, 12), paused: this.paused };
  }
}
