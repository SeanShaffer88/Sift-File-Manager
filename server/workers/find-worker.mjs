// Find by name below a folder, for the filter bar's "Subfolders" and "Whole
// root" scopes. One worker per request: a regular expression that takes too
// long cannot be stopped from inside, so the server terminates this worker at
// its deadline instead (server/lib/find.mjs).
//
// Links are listed and never followed: a directory entry that is a link is not
// a directory here, so the walk stays inside the folder it was given.
import { parentPort, workerData } from 'node:worker_threads';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { compileSpec, validateSpec } from '../../public/js/namefilter.js';

const { dir, spec, limit = 1000, deadlineMs = 4000, showHidden = false, skip = [] } = workerData;
const SKIP_DIRS = new Set(['node_modules', '.git', '.sift-trash', '.siftdata']);
const skipKeys = new Set(skip.map((p) => path.resolve(p).toLowerCase()));

async function run() {
  const v = validateSpec(spec);
  if (!v.ok) return { error: v.error };
  const test = compileSpec(spec);
  if (!test) return { hits: [], truncated: false, timedOut: false, scanned: 0 };
  const until = Date.now() + deadlineMs;
  const hits = [];
  let scanned = 0;
  let truncated = false;
  let timedOut = false;
  const stack = [dir];
  while (stack.length) {
    if (Date.now() > until) {
      timedOut = true;
      break;
    }
    const cur = stack.pop();
    let entries;
    try {
      entries = await fsp.readdir(cur, { withFileTypes: true });
    } catch {
      continue; // unreadable: nothing to find in it
    }
    const subdirs = [];
    for (const e of entries) {
      if (!showHidden && e.name.startsWith('.')) continue;
      scanned++;
      const full = path.join(cur, e.name);
      const isDir = e.isDirectory();
      if (test(e.name)) {
        hits.push({ path: full, name: e.name, is_dir: isDir });
        if (hits.length >= limit) {
          truncated = true;
          break;
        }
      }
      if (isDir && !SKIP_DIRS.has(e.name) && !skipKeys.has(full.toLowerCase())) subdirs.push(full);
    }
    if (truncated) break;
    // Reversed so that the walk reads the folder's subfolders in name order.
    subdirs.sort((a, b) => b.localeCompare(a));
    stack.push(...subdirs);
  }
  return { hits, truncated, timedOut, scanned };
}

run().then(
  (out) => parentPort.postMessage(out),
  (e) => parentPort.postMessage({ error: String(e?.message || e) })
);
