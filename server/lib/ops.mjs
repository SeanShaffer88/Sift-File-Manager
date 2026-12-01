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
import { normKey } from './db.mjs';

const TRASH_DIR = '.sift-trash';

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
          spec.kind === 'delete' || spec.kind === 'copy' || spec.kind === 'move' || spec.kind === 'mkdir' || spec.kind === 'rename' ? 1 : 0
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
      if (op.kind === 'copy') result = await this._copyMany(op);
      else if (op.kind === 'move') result = await this._moveMany(op);
      else if (op.kind === 'rename') result = await this._rename(op);
      else if (op.kind === 'delete') result = await this._deleteMany(op);
      else if (op.kind === 'mkdir') result = await this._mkdir(op);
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
    for (const src of op.sources) {
      if (this._isCancelled(op)) return { cancelled: true, bytes, items };
      const target = op.dest ? path.join(op.dest, path.basename(src)) : null;
      if (!target) throw new Error('copy requires a destination folder');
      const r = await this._copyOne(op, src, target, (n) => {
        bytes += n;
        this._progress(op, { done_bytes: bytes, done_items: items, current: path.basename(src) });
      }, op.id, () => this._isCancelled(op));
      items += r.items;
      if (r.cancelled) return { cancelled: true, bytes, items };
      this._addStep(op, seq++, 'remove', { path: target }, { path: target, expect: await fingerprint(target) });
    }
    return { bytes, items };
  }

  async _copyOne(op, src, target, onBytes, _opId, isCancelled) {
    const st = await fsp.lstat(src);
    let items = 0;
    if (st.isDirectory()) {
      await fsp.mkdir(target, { recursive: true });
      const entries = await fsp.readdir(src);
      for (const e of entries) {
        if (isCancelled()) return { items, cancelled: true };
        const r = await this._copyOne(op, path.join(src, e), path.join(target, e), onBytes, _opId, isCancelled);
        items += r.items;
        if (r.cancelled) return { items, cancelled: true };
      }
      await fsp.utimes(target, st.atime, st.mtime).catch(() => {});
      return { items, cancelled: false };
    }
    if (st.isSymbolicLink()) {
      const link = await fsp.readlink(src);
      await fsp.symlink(link, target).catch(() => {});
      return { items: 1, cancelled: false };
    }
    await fsp.mkdir(path.dirname(target), { recursive: true });
    await this._streamCopy(src, target, onBytes, isCancelled);
    await fsp.utimes(target, st.atime, st.mtime).catch(() => {});
    return { items: 1, cancelled: false };
  }

  _streamCopy(src, target, onBytes, isCancelled) {
    return new Promise((resolve, reject) => {
      const rs = fs.createReadStream(src, { highWaterMark: 1024 * 1024 });
      const ws = fs.createWriteStream(target);
      let closed = false;
      const fail = (e) => {
        if (closed) return;
        closed = true;
        rs.destroy();
        ws.destroy();
        reject(e);
      };
      rs.on('data', (chunk) => {
        if (isCancelled()) {
          fail(Object.assign(new Error('cancelled'), { cancelled: true }));
          return;
        }
        onBytes(chunk.length);
      });
      rs.on('error', fail);
      ws.on('error', fail);
      ws.on('finish', () => {
        if (closed) return;
        closed = true;
        resolve();
      });
      rs.pipe(ws);
    });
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
      try {
        // Fast path: same volume rename is atomic and instant.
        await fsp.rename(src, target);
        items++;
        bytes += before.size || 0;
      } catch (e) {
        if (e.code !== 'EXDEV') throw e;
        // Cross-device: copy then delete, and record BOTH halves so undo is complete.
        const r = await this._copyOne(op, src, target, (n) => {
          bytes += n;
          this._progress(op, { done_bytes: bytes, done_items: items, current: path.basename(src) });
        }, op.id, () => this._isCancelled(op));
        if (r.cancelled) return { cancelled: true, bytes, items };
        await fsp.rm(src, { recursive: true, force: true });
        items += r.items;
      }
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
      try {
        await fsp.rename(src, kept);
      } catch (e) {
        if (e.code !== 'EXDEV') throw e;
        await this._copyOne(op, src, kept, () => {}, op.id, () => false);
        await fsp.rm(src, { recursive: true, force: true });
      }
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
    } else if (kind === 'move-back' || kind === 'rename-back' || kind === 'restore') {
      await fsp.mkdir(path.dirname(p.to), { recursive: true });
      try {
        await fsp.rename(p.from, p.to);
      } catch (e) {
        if (e.code !== 'EXDEV') throw e;
        await this._copyOne(null, p.from, p.to, () => {}, null, () => false);
        await fsp.rm(p.from, { recursive: true, force: true });
      }
    } else if (kind === 'rmdir') {
      await fsp.rmdir(p.path); // throws ENOTEMPTY if someone added files: correct behaviour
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
    this.db.prepare("UPDATE undo_step SET status='pending', applied_at=NULL WHERE id=?").run(stepId);
    return { ok: true, step_id: stepId };
  }

  liveOps() {
    return { live: this.live, finished: this.finished.slice(0, 12), paused: this.paused };
  }
}
