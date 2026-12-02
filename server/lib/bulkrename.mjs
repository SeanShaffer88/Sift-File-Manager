// Bulk rename: plan first, execute through the operation engine.
//
// Planning is pure (apart from one existence check for collisions) and never
// touches a file, so the UI can show the whole rename before anything moves.
// Execution submits one engine 'rename' operation per file, so every rename
// lands in the ops ledger and is individually undoable — no side channel
// around the guarded engine.
import fs from 'node:fs';
import path from 'node:path';
import { normKey } from './db.mjs';

/**
 * Pattern: a template string, or an object
 *   { template = '{name}{ext}', start = 1, pad = 0, case, find, replace }
 * Tokens in the template:
 *   {name}  file name without its extension (after find/replace + case)
 *   {ext}   extension including the dot ('' when there is none)
 *   {n}     counter, starting at `start`, zero-padded to `pad` digits when
 *           pad > 0; an inline width wins: {n:4}
 * `case` is 'lower' | 'upper' | 'title' and applies to the {name} stem.
 * `find`/`replace` do a literal replace-all on the stem (a RegExp find is
 * honoured as a RegExp).
 */
export function planBulkRename(paths, pattern) {
  const p = typeof pattern === 'string' ? { template: pattern } : { ...(pattern || {}) };
  const template = p.template ?? p.pattern ?? '{name}{ext}';
  const start = Number.isFinite(p.start) ? Math.trunc(p.start) : 1;
  const pad = Number.isFinite(p.pad) ? Math.trunc(p.pad) : 0;
  const replace = p.replace ?? '';

  const plan = paths.map((from, i) => {
    const base = path.basename(from);
    const ext = path.extname(base);
    let stem = ext ? base.slice(0, -ext.length) : base;
    if (p.find !== undefined && p.find !== '') {
      stem = p.find instanceof RegExp ? stem.replace(p.find, replace) : stem.split(String(p.find)).join(replace);
    }
    if (p.case === 'lower') stem = stem.toLowerCase();
    else if (p.case === 'upper') stem = stem.toUpperCase();
    else if (p.case === 'title') stem = stem.replace(/\S+/g, (w) => w.charAt(0).toUpperCase() + w.slice(1).toLowerCase());

    const n = start + i;
    const newName = template
      .replace(/\{n(?::(\d+))?\}/g, (_m, w) => {
        const width = w ? Number(w) : pad;
        return width > 0 ? String(n).padStart(width, '0') : String(n);
      })
      .replaceAll('{name}', stem)
      .replaceAll('{ext}', ext);
    if (!newName || newName.includes('/') || newName.includes(path.sep)) {
      throw new Error(`bulk rename: pattern produced an invalid name for ${base}: "${newName}"`);
    }
    return { from, to: path.join(path.dirname(from), newName) };
  });

  // Collision checks: two sources landing on one target, or a target that
  // already exists on disk and is not itself one of the sources being
  // renamed away. Either would silently lose a file, so the plan refuses.
  const sourceKeys = new Set(paths.map((s) => normKey(s)));
  const seen = new Map();
  for (const { from, to } of plan) {
    const key = normKey(to);
    if (seen.has(key)) {
      throw new Error(
        `bulk rename collision: ${path.basename(seen.get(key))} and ${path.basename(from)} would both become ${path.basename(to)}`
      );
    }
    seen.set(key, from);
    if (key !== normKey(from) && !sourceKeys.has(key) && fs.existsSync(to)) {
      throw new Error(`bulk rename collision: target already exists: ${to}`);
    }
  }
  return plan;
}

/**
 * Execute a planned bulk rename through the operation engine, one 'rename'
 * op per file. A rename the engine refuses (status 'failed') stops the run
 * with that reason — earlier renames stay in the ledger and stay undoable.
 * Returns { plan, ops }.
 */
export async function executeBulkRename(engine, paths, pattern) {
  const plan = planBulkRename(paths, pattern);
  const ops = [];
  for (const { from, to } of plan) {
    if (normKey(to) === normKey(from)) continue; // no-op rename: nothing to record
    const op = await engine.submit({ kind: 'rename', sources: [from], dest: to });
    if (op.status !== 'done') {
      throw new Error(`bulk rename failed for ${path.basename(from)}: ${op.error || op.status}`);
    }
    ops.push(op);
  }
  return { plan, ops };
}
