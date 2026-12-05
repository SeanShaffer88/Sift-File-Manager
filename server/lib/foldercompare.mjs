// Two folders side by side, and a plan to make them agree.
// Group 3 of the plan to replace OneCommander offline.
//
// compareFolders reads both trees and says, for every path under either,
// whether it is only on the left, only on the right, the same, different, or
// a file on one side and a folder on the other. planSync turns that into
// steps, and nothing else: the operations queue carries them out (ops.mjs,
// kind 'sync'), where every step can be undone. A file that a sync would
// replace or remove goes to the recycle area first; nothing is overwritten
// in place, and nothing is deleted.
import fsp from 'node:fs/promises';
import path from 'node:path';
import { hashFile } from './pieces.mjs';

/** Two dates this close are the same: FAT keeps times to 2 s. */
export const SAME_TIME_MS = 2000;
/** Most entries read from one side before the compare says it stopped. */
export const MAX_ENTRIES = 50_000;

const SKIP = new Set(['.sift-trash', '.siftdata', 'node_modules', '.git']);

/**
 * Every path under `root`, as "a/b/c" keys (lower case where names do not
 * differ by case, as on Windows), with { name, dir, size, mtime }.
 */
export async function readTree(root, { caseInsensitive = process.platform === 'win32', skip = [], limit = MAX_ENTRIES } = {}) {
  const out = new Map();
  const skipAbs = new Set(skip.map((p) => path.resolve(p).toLowerCase()));
  let truncated = false;
  const walk = async (dir, prefix) => {
    let entries;
    try {
      entries = await fsp.readdir(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const e of entries) {
      if (out.size >= limit) {
        truncated = true;
        return;
      }
      if (SKIP.has(e.name)) continue;
      const abs = path.join(dir, e.name);
      if (skipAbs.has(abs.toLowerCase())) continue;
      // A link is listed as itself and never followed: it is not a folder here.
      const isDir = e.isDirectory();
      let st;
      try {
        st = await fsp.lstat(abs);
      } catch {
        continue;
      }
      const rel = prefix ? `${prefix}/${e.name}` : e.name;
      out.set(caseInsensitive ? rel.toLowerCase() : rel, { rel, name: e.name, dir: isDir, size: isDir ? null : st.size, mtime: Math.round(st.mtimeMs) });
      if (isDir) await walk(abs, rel);
    }
  };
  await walk(root, '');
  return { entries: out, truncated };
}

/**
 * Compare two folders.
 * @param {string} left  absolute folder
 * @param {string} right absolute folder
 * @param {{ content?: 'quick' | 'hash' }} o quick: size and date; hash: size, then SHA-256 where the size is the same
 * @returns {Promise<{ rows: Array<{ rel, status, left, right, newer }>, counts, truncated }>}
 *   status: 'left' only on the left, 'right' only on the right, 'same',
 *   'different', 'type' (a file on one side, a folder on the other).
 *   newer: 'left' | 'right' | null, for files that differ.
 */
export async function compareFolders(left, right, { content = 'quick', skip = [], caseInsensitive } = {}) {
  const [L, R] = await Promise.all([readTree(left, { skip, caseInsensitive }), readTree(right, { skip, caseInsensitive })]);
  const keys = [...new Set([...L.entries.keys(), ...R.entries.keys()])].sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  const rows = [];
  for (const k of keys) {
    const l = L.entries.get(k) || null;
    const r = R.entries.get(k) || null;
    const rel = (l || r).rel;
    let status;
    let newer = null;
    if (!r) status = 'left';
    else if (!l) status = 'right';
    else if (l.dir !== r.dir) status = 'type';
    else if (l.dir) status = 'same';
    else if (l.size !== r.size) status = 'different';
    else if (content === 'hash') {
      const [a, b] = await Promise.all([hashFile(path.join(left, l.rel)), hashFile(path.join(right, r.rel))]);
      status = a === b ? 'same' : 'different';
    } else status = Math.abs(l.mtime - r.mtime) <= SAME_TIME_MS ? 'same' : 'different';
    if (status === 'different') newer = Math.abs(l.mtime - r.mtime) <= SAME_TIME_MS ? null : l.mtime > r.mtime ? 'left' : 'right';
    rows.push({ rel, status, left: l, right: r, newer });
  }
  const counts = { left: 0, right: 0, same: 0, different: 0, type: 0 };
  for (const row of rows) counts[row.status]++;
  return { rows, counts, truncated: L.truncated || R.truncated };
}

const under = (rel, dirs) => {
  for (const d of dirs) if (rel.startsWith(`${d}/`)) return true;
  return false;
};

/**
 * The steps that make the two folders agree.
 * @param {object} cmp from compareFolders
 * @param {{ direction: 'to-right' | 'to-left' | 'both', removeExtra?: boolean, only?: string[] }} o
 *   to-right: the right becomes like the left; to-left the other way; both:
 *   each side gets what it lacks, and where a file differs the newer wins.
 *   removeExtra (one way only): what is only on the target goes to the
 *   recycle area. only: the rels a person ticked; everything when absent.
 * @returns {{ steps: Array<{ action: 'copy' | 'replace' | 'recycle', rel, from: 'left' | 'right', to: 'left' | 'right', dir, reason }>, skipped: Array<{ rel, reason }> }}
 */
export function planSync(cmp, { direction = 'to-right', removeExtra = false, only = null } = {}) {
  const pick = only ? new Set(only) : null;
  const steps = [];
  const skipped = [];
  // A folder copied or recycled whole takes what is in it along.
  const wholeDirs = [];
  const other = { left: 'right', right: 'left' };
  for (const row of cmp.rows) {
    if (pick && !pick.has(row.rel)) continue;
    if (under(row.rel, wholeDirs)) continue;
    // A copy or a replace from `from` to the other side.
    const add = (action, from, reason) => {
      const dir = !!row[from].dir;
      steps.push({ action, rel: row.rel, from, to: other[from], dir, reason });
      if (action === 'copy' && dir) wholeDirs.push(row.rel);
    };
    if (row.status === 'same') continue;
    if (row.status === 'type') {
      skipped.push({ rel: row.rel, reason: 'a file on one side and a folder on the other: left for a person to decide, with what is in the folder' });
      // What is inside the folder side cannot be copied to where a file is.
      wholeDirs.push(row.rel);
      continue;
    }
    if (direction === 'both') {
      if (row.status === 'left') add('copy', 'left', 'only on the left');
      else if (row.status === 'right') add('copy', 'right', 'only on the right');
      else if (row.newer) add('replace', row.newer, `newer on the ${row.newer}`);
      else skipped.push({ rel: row.rel, reason: 'different, and neither is newer: left for a person to decide' });
      continue;
    }
    const src = direction === 'to-right' ? 'left' : 'right';
    const dst = other[src];
    if (row.status === src) add('copy', src, `only on the ${src}`);
    else if (row.status === dst) {
      if (removeExtra) {
        // Recorded as coming from the target side: it is the target's own
        // file that goes to the recycle area.
        steps.push({ action: 'recycle', rel: row.rel, from: dst, to: dst, dir: !!(dst === 'left' ? row.left : row.right).dir, reason: `only on the ${dst}` });
        if ((dst === 'left' ? row.left : row.right).dir) wholeDirs.push(row.rel);
      } else skipped.push({ rel: row.rel, reason: `only on the ${dst}, and removing extras is off` });
    } else add('replace', src, row.newer === dst ? `different, and the ${dst} is newer — replaced anyway, as asked` : 'different');
  }
  return { steps, skipped };
}
