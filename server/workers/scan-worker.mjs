// Directory enumeration worker: the only place a readdir happens.
//
// Two rules make a 100k-entry folder open in ~100 ms instead of ~1.3 s:
//
//  1. No stat() per entry. `readdir` with `withFileTypes` already returns the
//     entry type from the directory itself, and on Linux/Windows the directory
//     is a file we just read. A stat() per entry costs ~9 µs — 900 ms for a
//     100k folder, which is exactly the "folder takes a second to open"
//     complaint we are trying to kill. Sizes/mtimes are fetched for the visible
//     rows on demand (and eagerly only for folders small enough to afford it).
//
//  2. A columnar, base64-packed payload instead of an array of objects. Rows as
//     objects cost ~17 MB of JSON for 100k entries; parallel typed-array
//     columns plus one newline-joined name blob cost ~3.7 MB and decode in a
//     few milliseconds.
import { parentPort, workerData } from 'node:worker_threads';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { normKey } from '../lib/db.mjs';
import { extOf, SOURCE_EXT, DOC_EXT, RICH_EXT, IMAGE_EXT, ARCHIVE_EXT } from '../lib/util.mjs';

const { root } = workerData || {};

// Above this many entries we stop paying for eager metadata.
const EAGER_META_LIMIT = 4000;

const TREE_COLLATOR = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

const KIND = { file: 0, dir: 1, code: 2, doc: 3, rich: 4, image: 5, archive: 6, other: 7 };
const KIND_NAMES = Object.fromEntries(Object.entries(KIND).map(([k, v]) => [v, k]));

function kindOfExt(e) {
  if (SOURCE_EXT.has(e)) return KIND.code;
  if (DOC_EXT.has(e)) return KIND.doc;
  if (RICH_EXT.has(e)) return KIND.rich;
  if (IMAGE_EXT.has(e)) return KIND.image;
  if (ARCHIVE_EXT.has(e)) return KIND.archive;
  return KIND.other;
}

function b64(typed) {
  return Buffer.from(typed.buffer, typed.byteOffset, typed.byteLength).toString('base64');
}

/**
 * Hidden, for this shell, is a name that begins with a dot. On Windows hidden
 * is an attribute of the file, and Node does not read attributes: a file
 * Explorer hides is listed here unless its name also begins with a dot.
 */
function isHidden(name) {
  return name.charCodeAt(0) === 46;
}

async function listDir(dir, { eager = true, showHidden = true } = {}) {
  const t0 = performance.now();
  let entries;
  try {
    entries = await fsp.readdir(dir, { withFileTypes: true });
  } catch (e) {
    return { ok: false, error: e.code || String(e.message), dir };
  }
  let hidden = 0;
  if (!showHidden) {
    const all = entries.length;
    entries = entries.filter((e) => !isHidden(e.name));
    hidden = all - entries.length;
  }
  const n = entries.length;
  const kind = new Uint8Array(n);
  const names = new Array(n);
  let dirs = 0;
  let files = 0;

  for (let i = 0; i < n; i++) {
    const e = entries[i];
    names[i] = e.name;
    if (e.isDirectory()) {
      kind[i] = KIND.dir;
      dirs++;
    } else {
      files++;
      kind[i] = kindOfExt(extOf(e.name));
    }
  }
  // Release the Dirent objects before the (much cheaper) packing step.
  entries = null;

  const withMeta = eager && n <= EAGER_META_LIMIT;
  let size = null;
  let mtime = null;
  let symlink = null;
  let bytes = 0;
  if (withMeta) {
    size = new Float64Array(n); // dirs carry -1
    mtime = new Float64Array(n);
    symlink = new Uint8Array(n);
    let cursor = 0;
    const workerCount = Math.min(48, n);
    const run = async () => {
      while (cursor < n) {
        const i = cursor++;
        try {
          // Directories get a stat too: their *modified* time is what people sort
          // and scan by, and leaving it at zero would blank the column for every
          // folder in the list. Only their size is meaningless (-1).
          const s = await fsp.lstat(path.join(dir, names[i]));
          mtime[i] = s.mtimeMs;
          if (kind[i] === KIND.dir) {
            size[i] = -1;
          } else {
            size[i] = s.size;
            if (s.isSymbolicLink()) symlink[i] = 1;
            bytes += s.size;
          }
        } catch {
          size[i] = kind[i] === KIND.dir ? -1 : 0;
          mtime[i] = 0;
        }
      }
    };
    await Promise.all(Array.from({ length: workerCount }, run));
  }

  return {
    ok: true,
    dir,
    parent: path.dirname(dir),
    isRoot: normKey(dir) === normKey(root || dir),
    encoding: 'columnar-v1',
    n,
    names: names.join('\n'),
    columns: {
      kind: b64(kind),
      size: size ? b64(size) : null,
      mtime: mtime ? b64(mtime) : null,
      symlink: symlink ? b64(symlink) : null,
    },
    kinds: KIND_NAMES,
    stats_included: withMeta,
    counts: { entries: n, dirs, files, bytes, hidden },
    took_ms: Math.round((performance.now() - t0) * 100) / 100,
  };
}

/** Ancestors from the root down to `dir`, for breadcrumbs + tree spine. */
function ancestry(dir) {
  const out = [];
  if (!root) return out;
  let p = path.resolve(dir);
  const rootAbs = path.resolve(root);
  const chain = [];
  for (let d = 0; d < 64; d++) {
    chain.unshift(p);
    if (normKey(p) === normKey(rootAbs)) break;
    const parent = path.dirname(p);
    if (parent === p) break;
    p = parent;
  }
  for (const c of chain) out.push({ name: path.basename(c) || c, path: c });
  return out;
}

/** One level of children for a tree node, cheap: no stats. */
async function treeChildren(dir, showHidden = false) {
  try {
    const entries = await fsp.readdir(dir, { withFileTypes: true });
    return {
      ok: true,
      dir,
      children: entries
        .filter((e) => e.isDirectory() && (showHidden || !isHidden(e.name)))
        .map((e) => ({ name: e.name, path: path.join(dir, e.name) }))
        .sort((a, b) => TREE_COLLATOR.compare(a.name, b.name)),
    };
  } catch (e) {
    return { ok: false, dir, error: e.code || String(e.message), children: [] };
  }
}

/**
 * Colours and tags are resolved here, inside the worker, so the UI thread never
 * opens the database on a navigation. Colour inheritance = walk up the path
 * until a folder_color row matches; done once per directory (not per row) for
 * directories only, which keeps it O(depth) for the folder itself.
 */
function readMeta(metaFile) {
  const map = { colors: new Map(), tags: new Map(), tagRows: [], excluded: [] };
  if (!metaFile) return map;
  let db;
  try {
    db = new DatabaseSync(metaFile, { readOnly: true });
    db.exec('PRAGMA busy_timeout = 4000');
    for (const r of db.prepare('SELECT path_key, color, tint FROM folder_color').all()) {
      map.colors.set(r.path_key, { color: r.color, tint: r.tint });
    }
    for (const r of db.prepare('SELECT path_key, tag_id FROM tag_assign').all()) {
      const list = map.tags.get(r.path_key) || [];
      list.push(r.tag_id);
      map.tags.set(r.path_key, list);
    }
    map.tagRows = db.prepare('SELECT id, name, parent_id, color FROM tag').all();
    map.excluded = db.prepare('SELECT path_key FROM excluded').all().map((r) => r.path_key);
  } catch {
    /* metadata is optional for a listing */
  } finally {
    try {
      db?.close();
    } catch {
      /* noop */
    }
  }
  return map;
}

function resolveColor(colors, absPath) {
  let cur = normKey(absPath);
  for (let d = 0; d < 64; d++) {
    const hit = colors.get(cur);
    if (hit) return { color: hit.color, tint: hit.tint, from: cur };
    const parent = path.dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  return null;
}

parentPort.on('message', async (msg) => {
  const { __job: id, type, payload } = msg;
  try {
    let result;
    if (type === 'list') {
      result = await listDir(payload.dir, { eager: payload.eager !== false, showHidden: payload.showHidden !== false });
      if (result.ok) {
        result.ancestry = ancestry(payload.dir);
        if (payload.withMeta) {
          const meta = readMeta(payload.metaFile);
          result.inherited = resolveColor(meta.colors, payload.dir);
          result.tags = meta.tagRows;
          result.excluded = meta.excluded;
          // Per-row decoration, only where it can matter: directories carry
          // colours, and rows carry tags. Skipped entirely on huge folders
          // because nothing there is decorated yet.
          if (result.n <= EAGER_META_LIMIT) {
            const names = result.names.split('\n');
            const kinds = Buffer.from(result.columns.kind, 'base64');
            const dirColor = {};
            for (let i = 0; i < names.length; i++) {
              if (kinds[i] !== KIND.dir) continue;
              const c = resolveColor(meta.colors, path.join(payload.dir, names[i]));
              if (c) dirColor[i] = { color: c.color, tint: c.tint };
            }
            result.row_colors = dirColor;
            if (meta.tags.size) {
              const rowTags = {};
              for (let i = 0; i < names.length; i++) {
                const t = meta.tags.get(normKey(path.join(payload.dir, names[i])));
                if (t) rowTags[i] = t;
              }
              result.row_tags = rowTags;
            }
          }
        }
      }
    } else if (type === 'tree') {
      result = await treeChildren(payload.dir, !!payload.showHidden);
    } else if (type === 'stat') {
      const s = await fsp.stat(payload.path);
      result = { size: s.size, mtime: Math.round(s.mtimeMs), dir: s.isDirectory() };
    } else if (type === 'statMany') {
      // Lazily fill in metadata for rows that scrolled into view.
      const out = {};
      for (const p of payload.paths || []) {
        try {
          const s = await fsp.lstat(p);
          out[p] = { size: s.size, mtime: Math.round(s.mtimeMs), dir: s.isDirectory() };
        } catch {
          out[p] = null;
        }
      }
      result = { ok: true, stats: out };
    } else {
      throw new Error(`unknown scan job ${type}`);
    }
    parentPort.postMessage({ __job: id, result });
  } catch (e) {
    parentPort.postMessage({ __job: id, error: { message: String(e?.message || e), stack: e?.stack } });
  }
});
