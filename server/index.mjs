// Static file server + JSON API. Zero dependencies.
//
// The only job of this process on the "UI thread" is: parse a small request,
// hand it to a worker pool or the operation engine, and return JSON. It does no
// directory enumeration and no extraction itself, which is why the interface
// stays responsive while the indexer chews through the corpus.
import http from 'node:http';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import { Worker } from 'node:worker_threads';

import { openDb, normKey, allTags, ensureTag, tagPathOf, tagsForPath, folderColorFor, setSetting, getSetting, dbStats } from './lib/db.mjs';
import { OperationEngine } from './lib/ops.mjs';
import { WorkerPool, scanWorkerPath, indexerWorkerPath, searchWorkerPath } from './workers/pool.mjs';
import { writeTags, readTags, portabilityInfo } from './lib/ads.mjs';
import { SUPPORTED_FORMATS, canExtract } from './lib/extract.mjs';
import { isInside, resolveInside, humanBytes } from './lib/util.mjs';
import { SearchEngine } from './lib/search.mjs';
import { Watcher } from './lib/watch.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '..');
const DATA = process.env.SIFT_DATA ? path.resolve(process.env.SIFT_DATA) : path.join(REPO, '.siftdata');
const ROOT = process.env.SIFT_ROOT ? path.resolve(process.env.SIFT_ROOT) : path.join(REPO, 'workspace');
const PUBLIC = path.join(REPO, 'public');
// Shared with the native shell and the installer; see serveStatic below.
const ASSETS = path.join(REPO, 'assets');
const PORT = Number(process.env.PORT || 5173);

fs.mkdirSync(DATA, { recursive: true });
const DB_FILE = path.join(DATA, 'sift.db');

const db = openDb(DB_FILE);
const ops = new OperationEngine({ db, root: ROOT, dataDir: DATA });
const pkg = JSON.parse(fs.readFileSync(path.join(REPO, 'package.json'), 'utf8'));

// Keep the index in step with the file system, off the request thread.
// See server/lib/watch.mjs for why this is a diff + single-folder watch rather
// than a recursive native watch.
const watchState = { mode: 'starting', detail: '', syncing: false };
// Exported because a test that boots the server has to be able to stop the
// watcher again: closing the listening socket leaves this timer holding the
// process open, and the test run then hangs after everything passed.
const watcher = new Watcher({ root: ROOT, pollMs: Number(process.env.SIFT_POLL_MS || 5000) });
export { watcher };
const indexSync = { last: null };

async function runSync(reason) {
  if (watchState.syncing) return;
  watchState.syncing = true;
  try {
    const r = await indexCall('sync', { max: 4000 });
    indexSync.last = { ...r, reason, at: Date.now() };
    if (r.changed || r.removed) {
      watcher.noteChangesFound();
      pushLog(`index synced (${reason}): ${r.changed} changed, ${r.removed} removed, ${r.indexed} re-indexed in ${r.ms} ms`);
    }
  } catch (e) {
    pushLog(`index sync failed: ${e.message}`);
  } finally {
    watchState.syncing = false;
  }
}

watcher.on('mode', (m) => {
  watchState.mode = m.mode;
  watchState.detail = m.detail;
  pushLog(`file watching: ${m.detail}`);
});
watcher.on('poll', () => runSync('poll'));
watcher.on('dirchange', ({ file, dir }) => {
  const full = path.join(dir, file);
  (async () => {
    try {
      await fsp.access(full);
      await indexCall('indexFile', { path: full, force: true });
    } catch {
      await indexCall('removeFile', { path: full });
    }
  })().catch(() => {});
});

const scanPool = new WorkerPool({ file: scanWorkerPath, workerData: { root: ROOT }, name: 'scan' }).start();
const searchPool = new WorkerPool({ file: searchWorkerPath, workerData: { dbFile: DB_FILE }, size: 1, name: 'search' }).start();

// The indexer is a single long-lived worker so it owns its own write handle and
// can report progress without competing for the database.
let indexWorker = null;
const indexState = { running: false, total: 0, done: 0, stats: null, lastError: null, log: [] };
function getIndexWorker() {
  if (indexWorker) return indexWorker;
  indexWorker = new Worker(indexerWorkerPath, { workerData: { dbFile: DB_FILE, root: ROOT } });
  indexWorker.on('message', (m) => {
    if (m.type === 'index-start') {
      indexState.running = true;
      indexState.total = m.total;
      indexState.done = 0;
      indexState.stats = null;
      pushLog(`index build started: ${m.total} candidate files`);
    } else if (m.type === 'index-skip-bulk') {
      pushLog(`skipped bulk folder ${path.basename(m.dir)}/ (${m.entries.toLocaleString()} entries)`);
    } else if (m.type === 'index-progress') {
      indexState.done = m.done;
      indexState.total = m.total;
      indexState.stats = m.stats;
    } else if (m.type === 'index-done') {
      indexState.running = false;
      indexState.stats = m;
      pushLog(
        `index build finished: ${m.indexed} indexed, ${m.skipped} skipped, ${m.failed} failed, ${m.chunks} chunks in ${m.ms} ms`
      );
    } else if (m.type === 'index-error') {
      indexState.lastError = m.error;
      pushLog(`extract failed: ${path.basename(m.file)} — ${m.error}`);
    }
  });
  indexWorker.on('error', (e) => {
    indexState.running = false;
    indexState.lastError = String(e?.message || e);
    pushLog(`indexer crashed: ${indexState.lastError}`);
    indexWorker = null;
  });
  return indexWorker;
}
function indexCall(type, payload) {
  const w = getIndexWorker();
  const id = (indexCall._id = (indexCall._id || 0) + 1);
  return new Promise((resolve, reject) => {
    const onMsg = (m) => {
      if (m.__job === id) {
        w.off('message', onMsg);
        m.error ? reject(new Error(m.error.message)) : resolve(m.result);
      }
    };
    w.on('message', onMsg);
    w.postMessage({ __job: id, type, payload });
  });
}
function pushLog(line) {
  indexState.log.unshift({ ts: Date.now(), line });
  indexState.log = indexState.log.slice(0, 60);
}

// ---------------------------------------------------------------- utilities
/** Sentinel: the handler wrote the response itself. */
const STREAMED = Symbol('streamed');

function json(res, code, body) {
  const buf = Buffer.from(JSON.stringify(body));
  res.writeHead(code, {
    'content-type': 'application/json; charset=utf-8',
    'content-length': buf.length,
    'cache-control': 'no-store',
  });
  res.end(buf);
}

async function readBody(req) {
  const chunks = [];
  let size = 0;
  for await (const c of req) {
    size += c.length;
    if (size > 4 * 1024 * 1024) throw new Error('request too large');
    chunks.push(c);
  }
  if (!chunks.length) return {};
  try {
    return JSON.parse(Buffer.concat(chunks).toString('utf8'));
  } catch {
    throw new Error('invalid JSON body');
  }
}

/**
 * Reject any request that tries to escape the workspace root.
 * The client speaks root-relative paths ("/Clients/Acme"), which is what `rel`
 * emits, so a leading slash means "inside the root", never "/" on the host.
 */
function safe(p) {
  const s = String(p ?? '');
  const hostAbs = path.isAbsolute(s) && isInside(ROOT, path.normalize(s));
  const abs = hostAbs ? path.normalize(s) : resolveInside(ROOT, s.replace(/^\/+/, ''));
  if (!isInside(ROOT, abs)) throw Object.assign(new Error('path outside workspace'), { status: 403 });
  return abs;
}

function rel(p) {
  const r = path.relative(ROOT, p);
  return r === '' ? '/' : '/' + r.split(path.sep).join('/');
}

// ------------------------------------------------------------------- routes
const routes = [];
function route(method, pattern, handler) {
  const keys = [];
  const rx = new RegExp(
    '^' +
      pattern.replace(/:([a-zA-Z]+)/g, (_, k) => {
        keys.push(k);
        return '([^/]+)';
      }) +
      '$'
  );
  routes.push({ method, rx, keys, handler });
}

// --- meta ------------------------------------------------------------------
route('GET', '/api/bootstrap', async () => {
  const tags = allTags(db);
  const colors = db.prepare('SELECT * FROM folder_color').all();
  return {
    version: pkg.version,
    root: ROOT,
    root_label: path.basename(ROOT),
    platform: process.platform,
    host: os.hostname(),
    sep: path.sep,
    tags,
    colors,
    settings: {
      theme: getSetting(db, 'theme', 'dark'),
      density: getSetting(db, 'density', 'comfortable'),
      layout: getSetting(db, 'layout', 'list'),
      show_hidden: getSetting(db, 'show_hidden', false),
      tint: getSetting(db, 'tint', true),
    },
    portability: portabilityInfo(),
    formats: SUPPORTED_FORMATS,
    capabilities: {
      fts5: true,
      vectors: true,
      ads: process.platform === 'win32',
      workers: true,
    },
    index: { ...indexState, db: dbStats(db) },
    memory: memorySnapshot(),
  };
});

route('GET', '/api/health', async () => ({
  ok: true,
  uptime_s: Math.round(process.uptime()),
  memory: memorySnapshot(),
  index: { running: indexState.running, done: indexState.done, total: indexState.total },
  pools: { scan: scanPool.stats, search: searchPool.stats },
}));

function memorySnapshot() {
  const m = process.memoryUsage();
  return {
    rss_mb: round(m.rss / 1048576, 1),
    heap_used_mb: round(m.heapUsed / 1048576, 1),
    heap_total_mb: round(m.heapTotal / 1048576, 1),
    external_mb: round(m.external / 1048576, 1),
  };
}
const round = (n, d = 2) => Math.round(n * 10 ** d) / 10 ** d;

// --- browsing --------------------------------------------------------------
route('GET', '/api/list', async (q) => {
  const dir = safe(q.path || '/');
  const t0 = performance.now();
  const out = await scanPool.call('list', {
    dir,
    metaFile: DB_FILE,
    withMeta: q.meta !== '0',
    eager: q.eager !== '0',
  });
  if (!out.ok) throw Object.assign(new Error(`cannot open folder (${out.error})`), { status: 400 });
  // Watch the folder the user is actually looking at, so the listing stays live.
  out.watch = watcher.watchDir(dir);
  out.rel = rel(dir);
  out.breadcrumbs = (out.ancestry || []).map((a) => ({ name: a.name, path: a.path, rel: rel(a.path) }));
  out.wall_ms = round(performance.now() - t0);
  out.tags = allTags(db);
  // Rows carry absolute paths in a single derived field so the client never
  // has to join strings per frame; cheap because it shares the prefix.
  out.prefix = dir.endsWith(path.sep) ? dir : dir + path.sep;
  return out;
});

// Metadata for rows that just scrolled into view (only used when the listing
// skipped eager stats because the folder was too big to afford them).
route('POST', '/api/stat/many', async (q, req) => {
  const body = await readBody(req);
  const paths = (body.paths || []).slice(0, 400).map(safe);
  return scanPool.call('statMany', { paths });
});

route('GET', '/api/tree', async (q) => {
  const dir = safe(q.path || '/');
  const out = await scanPool.call('tree', { dir });
  out.children = (out.children || []).map((c) => {
    const col = folderColorFor(db, c.path);
    const tl = tagsForPath(db, c.path);
    return { ...c, rel: rel(c.path), color: col?.color || null, tags: tl.map((t) => t.id) };
  });
  return out;
});

route('GET', '/api/stat', async (q) => {
  const p = safe(q.path);
  return scanPool.call('stat', { path: p });
});

route('GET', '/api/file', async (q, req, res) => {
  const p = safe(q.path);
  const st = await fsp.stat(p);
  if (st.isDirectory()) throw Object.assign(new Error('is a directory'), { status: 400 });
  if (st.size > 4 * 1024 * 1024) {
    return { too_large: true, size: st.size, note: `preview limited to 4 MB (${humanBytes(st.size)})` };
  }
  const ext = path.extname(p).toLowerCase();
  const binary = !canExtract(p) && !['.json', '.svg'].includes(ext);
  if (binary) return { binary: true, size: st.size, note: 'no text preview for this type' };
  const text = await fsp.readFile(p, 'utf8');
  return {
    path: rel(p),
    name: path.basename(p),
    size: st.size,
    mtime: Math.round(st.mtimeMs),
    text: text.slice(0, 200_000),
    truncated: text.length > 200_000,
    ext,
    tags: tagsForPath(db, p).map((t) => ({ ...t, path: tagPathOf(db, t.id) })),
    color: folderColorFor(db, path.dirname(p)),
    ads: await readTags(p).catch(() => null),
  };
});

// --- raw bytes (image previews only; never used for text) -------------------
route('GET', '/api/raw', async (q, req, res) => {
  const p = safe(q.path);
  const ext = path.extname(p).toLowerCase();
  if (!['.png', '.jpg', '.jpeg', '.gif', '.webp', '.bmp', '.svg', '.avif', '.ico'].includes(ext)) {
    throw Object.assign(new Error('raw route is limited to images'), { status: 415 });
  }
  const st = await fsp.stat(p);
  if (st.size > 8 * 1024 * 1024) throw Object.assign(new Error('image too large to preview'), { status: 413 });
  const type = { '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp', '.bmp': 'image/bmp', '.svg': 'image/svg+xml', '.avif': 'image/avif', '.ico': 'image/x-icon' }[ext];
  res.writeHead(200, { 'content-type': type, 'content-length': st.size, 'cache-control': 'max-age=30' });
  fs.createReadStream(p).pipe(res);
  return STREAMED;
});

// --- tags ------------------------------------------------------------------
route('POST', '/api/tags', async (q, req) => {
  const body = await readBody(req);
  const tagPath = String(body.path || '').trim();
  if (!tagPath) throw Object.assign(new Error('tag path required'), { status: 400 });
  const id = ensureTag(db, tagPath, { color: body.color, note: body.note });
  return { id, path: tagPathOf(db, id), tags: allTags(db) };
});

route('DELETE', '/api/tags/:id', async (q) => {
  db.prepare('DELETE FROM tag WHERE id=?').run(Number(q.id));
  return { ok: true, tags: allTags(db) };
});

route('POST', '/api/tags/color', async (q, req) => {
  const body = await readBody(req);
  db.prepare('UPDATE tag SET color=? WHERE id=?').run(body.color, Number(body.id));
  return { ok: true, tags: allTags(db) };
});

route('GET', '/api/tags/assignments', async () => {
  const rows = db
    .prepare(
      `SELECT a.path_key, a.portable, t.id, t.name, t.color, t.parent_id
         FROM tag_assign a JOIN tag t ON t.id=a.tag_id ORDER BY a.assigned_at DESC LIMIT 500`
    )
    .all();
  return { assignments: rows.map((r) => ({ ...r, path: rel(r.path_key), tag_path: tagPathOf(db, r.id) })) };
});

route('POST', '/api/tags/assign', async (q, req) => {
  const body = await readBody(req);
  const target = safe(body.path);
  const tagId = Number(body.tag_id);
  const days = 0;
  const remove = !!body.remove;
  let portable = false;
  let portableVia = 'none';
  let portableNote = null;
  if (remove) {
    db.prepare('DELETE FROM tag_assign WHERE path_key=? AND tag_id=?').run(normKey(target), tagId);
  } else {
    db.prepare('INSERT OR REPLACE INTO tag_assign(path_key,tag_id,assigned_at,portable) VALUES(?,?,?,?)').run(
      normKey(target),
      tagId,
      0 * days + Date.now(),
      0
    );
  }
  // Mirror the assignment into the file's own metadata stream so it travels with
  // the file; record whether that succeeded so the UI can be honest about it.
  const current = tagsForPath(db, target).map((t) => tagPathOf(db, t.id));
  const w = await writeTags(target, current);
  portable = w.ok;
  portableVia = w.via;
  portableNote = w.reason;
  if (w.ok) {
    db.prepare('UPDATE tag_assign SET portable=1 WHERE path_key=?').run(normKey(target));
  }
  return {
    ok: true,
    path: rel(target),
    tags: current,
    ids: tagsForPath(db, target).map((t) => t.id),
    portable,
    portable_via: portableVia,
    portable_note: portableNote,
    layer: portabilityInfo().layer,
  };
});

// --- folder colours --------------------------------------------------------
route('POST', '/api/colors', async (q, req) => {
  const body = await readBody(req);
  const target = safe(body.path);
  const key = normKey(target);
  if (body.remove || !body.color) {
    db.prepare('DELETE FROM folder_color WHERE path_key=?').run(key);
    return { ok: true, removed: true, colors: db.prepare('SELECT * FROM folder_color').all() };
  }
  db.prepare(
    `INSERT INTO folder_color(path_key,color,tint,created_at) VALUES(?,?,?,?)
     ON CONFLICT(path_key) DO UPDATE SET color=excluded.color, tint=excluded.tint`
  ).run(key, String(body.color), Number(body.tint ?? 12), Date.now());
  return {
    ok: true,
    path: rel(target),
    color: body.color,
    inherited_by_children: true,
    colors: db.prepare('SELECT path_key,color,tint FROM folder_color').all().map((c) => ({ ...c, rel: rel(c.path_key) })),
  };
});

route('GET', '/api/colors/resolve', async (q) => {
  const target = safe(q.path || '/');
  const hit = folderColorFor(db, target);
  return hit ? { color: hit.color, tint: hit.tint, from: rel(hit.matched_path) } : { color: null };
});

// --- search ----------------------------------------------------------------
route('POST', '/api/search', async (q, req) => {
  const body = await readBody(req);
  const t0 = performance.now();
  const out = await searchPool.call('search', {
    q: body.q,
    opts: {
      rootFolder: body.folder ? safe(body.folder) : null,
      semantic: body.semantic !== false,
      keyword: body.keyword !== false,
      limit: body.limit || 40,
    },
  });
  out.wall_ms = round(performance.now() - t0);
  return out;
});

route('POST', '/api/search/similar', async (q, req) => {
  const body = await readBody(req);
  return searchPool.call('similar', { chunkId: Number(body.chunk_id), limit: body.limit || 10 });
});

// --- omnibar ---------------------------------------------------------------
route('POST', '/api/omnibar', async (q, req) => {
  const body = await readBody(req);
  const text = String(body.text || '').trim();
  const out = { text, kind: 'empty', actions: [] };
  if (!text) return out;
  const looksPath = /^[~/.]|^[A-Za-z]:\\|^\/|[/\\]$/.test(text);
  const commands = [
    { id: 'new-tab', label: 'New tab', hint: 'Ctrl+T', icon: 'tab' },
    { id: 'close-tab', label: 'Close tab', hint: 'Ctrl+W', icon: 'x' },
    { id: 'layout-list', label: 'Switch to list view', hint: 'Ctrl+1', icon: 'list' },
    { id: 'layout-columns', label: 'Switch to column view', hint: 'Ctrl+2', icon: 'columns' },
    { id: 'layout-dual', label: 'Switch to dual pane', hint: 'Ctrl+3', icon: 'panes' },
    { id: 'search-folder', label: 'Filter current folder', hint: 'Ctrl+F', icon: 'filter' },
    { id: 'search-all', label: 'Search all indexed files', hint: 'Ctrl+Shift+F', icon: 'search' },
    { id: 'open-queue', label: 'Show operation queue', hint: 'Ctrl+J', icon: 'queue' },
    { id: 'open-undo', label: 'Show undo history', hint: 'Ctrl+Z', icon: 'undo' },
    { id: 'reindex', label: 'Rebuild search index', hint: '', icon: 'refresh' },
    { id: 'settings', label: 'Open settings', hint: 'Ctrl+,', icon: 'gear' },
  ];
  const matched = commands.filter((c) => c.label.toLowerCase().includes(text.toLowerCase())).slice(0, 5);
  out.actions = matched;
  if (looksPath) {
    const guess = safe(text.startsWith('/') || /^[A-Za-z]:/.test(text) ? text : text);
    try {
      const st = await fsp.stat(guess);
      out.kind = 'path';
      out.path = rel(guess);
      out.is_dir = st.isDirectory();
      return out;
    } catch {
      /* not a path that exists */
    }
  }
  if (matched.length) out.kind = 'command';
  // Always offer search: the omnibar accepts paths, queries and commands at once.
  const hits = await searchPool.call('search', {
    q: text,
    opts: { semantic: true, keyword: true, limit: 8, rootFolder: body.folder ? safe(body.folder) : null },
  });
  out.search = hits;
  if (out.kind === 'empty') out.kind = hits.hits.length ? 'search' : 'command';
  return out;
});

// --- index -----------------------------------------------------------------
route('GET', '/api/watch', async () => ({ ...watcher.status(), ...watchState, last_sync: indexSync.last }));
route('POST', '/api/index/sync', async () => {
  await runSync('manual');
  return { ...(indexSync.last || {}), watching: watchState };
});

route('GET', '/api/index/status', async () => ({
  ...(await indexCall('status', {}).catch(() => ({}))),
  running: indexState.running,
  done: indexState.done,
  total: indexState.total,
  stats: indexState.stats,
  log: indexState.log,
  db: dbStats(db),
  memory: memorySnapshot(),
}));

route('POST', '/api/index/build', async (q, req) => {
  const body = await readBody(req);
  indexCall('build', {
    force: !!body.force,
    max: body.max || 20000,
    folder: body.folder ? safe(body.folder) : null,
    bulkLimit: body.bulkLimit ?? 2000,
  }).catch(
    (e) => pushLog(`index build error: ${e.message}`)
  );
  return { started: true, async: true };
});

route('POST', '/api/index/pause', async () => indexCall('pause', {}));
route('POST', '/api/index/resume', async () => indexCall('resume', {}));
route('POST', '/api/index/cancel', async () => indexCall('cancel', {}));
route('POST', '/api/index/clear', async () => {
  const r = await indexCall('clear', {});
  pushLog('index cleared');
  return r;
});
route('POST', '/api/index/exclude', async (q, req) => {
  const body = await readBody(req);
  const r = await indexCall('exclude', { path: safe(body.path), remove: !!body.remove });
  pushLog(`${body.remove ? 'un-excluded' : 'excluded'} ${rel(safe(body.path))} from the index`);
  return r;
});

// --- file operations -------------------------------------------------------
route('POST', '/api/ops/preview', async (q, req) => {
  const body = await readBody(req);
  const sources = (body.sources || []).map(safe);
  const dest = body.dest ? safe(body.dest) : null;
  return ops.preview({ kind: body.kind, sources, dest });
});

route('POST', '/api/ops', async (q, req) => {
  const body = await readBody(req);
  const sources = (body.sources || []).map(safe);
  const dest = body.dest ? safe(body.dest) : null;
  // Refuse to start a job that would overwrite silently.
  if (body.kind !== 'mkdir' && body.kind !== 'rename') {
    for (const s of sources) {
      const target = dest ? path.join(dest, path.basename(s)) : null;
      if (target && normKey(target) === normKey(s)) throw Object.assign(new Error('source and destination are the same'), { status: 400 });
      if (target) {
        try {
          await fsp.lstat(target);
          if (!body.overwrite) throw Object.assign(new Error(`${path.basename(target)} already exists in the destination`), { status: 409 });
        } catch (e) {
          if (e.status) throw e;
        }
      }
    }
  }
  const p = ops.submit({ kind: body.kind, sources, dest, total_bytes: body.total_bytes || 0, total_items: body.total_items || 0 });
  return { accepted: true, op: await p };
});

route('GET', '/api/ops/live', async () => ops.liveOps());
route('GET', '/api/ops/history', async (q) => ({
  history: db.prepare('SELECT * FROM op ORDER BY ts DESC LIMIT ?').all(Number(q.limit || 40)),
}));
route('POST', '/api/ops/:id/cancel', async (q) => ops.cancel(Number(q.id)));
route('POST', '/api/ops/pause', async () => ops.pause());
route('POST', '/api/ops/resume', async () => ops.resume());

// --- undo ------------------------------------------------------------------
route('GET', '/api/undo', async () => ({ history: ops.undoHistory(30) }));
route('GET', '/api/undo/:id/inspect', async (q) => ops.inspectUndo(Number(q.id)));
route('POST', '/api/undo/:id', async (q) => {
  const r = await ops.undo(Number(q.id));
  pushLog(
    `undo op #${q.id}: ${r.applied.length} step(s) reversed` +
      (r.blocked.length ? `, ${r.blocked.length} refused by guards` : '')
  );
  return r;
});
route('POST', '/api/redo/:stepId', async (q) => ops.redoStep(Number(q.stepId)));

// --- settings / utilities --------------------------------------------------
route('POST', '/api/settings', async (q, req) => {
  const body = await readBody(req);
  for (const [k, v] of Object.entries(body || {})) setSetting(db, k, v);
  return { ok: true };
});

route('POST', '/api/mkdir', async (q, req) => {
  const body = await readBody(req);
  const parent = safe(body.parent);
  const target = path.join(parent, String(body.name || 'New folder'));
  const op = await ops.submit({ kind: 'mkdir', sources: [target], dest: target });
  return { ok: op.status === 'done', op, path: rel(target) };
});

route('DELETE', '/api/path', async (q) => {
  const target = safe(q.path);
  const op = await ops.submit({ kind: 'delete', sources: [target] });
  return { ok: op.status === 'done', op };
});

route('POST', '/api/reveal', async (q, req) => {
  const body = await readBody(req);
  return { path: rel(safe(body.path)) };
});

/** First run: seed the demo workspace so a fresh clone is immediately useful. */
async function ensureWorkspace() {
  const marker = path.join(ROOT, 'Projects');
  if (fs.existsSync(marker)) return;
  const bulk = Number(process.env.SIFT_SEED_BULK ?? 100_000);
  console.log(`seeding workspace at ${ROOT} (first run)…`);
  const { seed } = await import('../tools/mkfixture.mjs');
  await seed({ bulk, verbose: true });
  console.log('workspace ready');
}

export async function startServer() {
  await ensureWorkspace();
  await ops.init();
  watcher.start();
  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://localhost');
    const started = performance.now();
    try {
      if (url.pathname.startsWith('/api/')) {
        let matched = null;
        for (const r of routes) {
          if (r.method !== req.method) continue;
          const m = url.pathname.match(r.rx);
          if (m) {
            matched = { r, m };
            break;
          }
        }
        if (!matched) return json(res, 404, { error: `no route for ${req.method} ${url.pathname}` });
        const q = { ...Object.fromEntries(url.searchParams) };
        matched.r.keys.forEach((k, i) => (q[k] = decodeURIComponent(matched.m[i + 1])));
        const out = await matched.r.handler(q, req, res);
        // Handlers that stream a body themselves (raw bytes) signal it by
        // returning the STREAMED sentinel — never write a JSON envelope on top.
        if (!res.writableEnded && !res.headersSent && out !== STREAMED) {
          json(res, 200, out ?? { ok: true });
        }
        return;
      }
      return serveStatic(req, res, url);
    } catch (e) {
      const status = e.status || 500;
      if (status >= 500) console.error('[api]', req.method, url.pathname, e);
      if (!res.writableEnded && !res.headersSent) json(res, status, { error: String(e?.message || e) });
      else res.destroy();
    }
  });
  server.keepAliveTimeout = 65_000;
  await new Promise((resolve) => server.listen(PORT, '0.0.0.0', resolve));

  // A shutdown handle, so a caller that started the server (a test, a launcher)
  // can stop the worker pool and the watcher as well as the socket. Terminating
  // only the listener leaves the workers holding the event loop open, which shows
  // up as a test run that passes and then never exits.
  server.shutdown = async () => {
    try {
      watcher.stopAll();
    } catch {
      /* already stopped */
    }
    await Promise.allSettled([scanPool.close(), searchPool.close()]);
    try {
      indexWorker?.terminate();
    } catch {
      /* never started */
    }
    await new Promise((resolve) => server.close(resolve));
  };
  return server;
}

// --------------------------------------------------------------- static files
const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.webp': 'image/webp',
  '.woff2': 'font/woff2',
  '.json': 'application/json; charset=utf-8',
  '.ico': 'image/x-icon',
  // Not application/octet-stream: browsers fetch the manifest with a same-origin
  // request and some of them ignore it when the type is wrong.
  '.webmanifest': 'application/manifest+json; charset=utf-8',
};

async function serveStatic(req, res, url) {
  let p = decodeURIComponent(url.pathname);
  if (p === '/' || p === '') p = '/index.html';

  // The app icons live in `assets/` at the repository root, not under the served
  // `public/` tree, because the Rust shell and the installer need the same files
  // without being inside the web root. They are served from there rather than
  // copied, so there is exactly one set to keep in step.
  //
  // Each mapped route resolves against its own base and is checked against that
  // base. An earlier version climbed out of PUBLIC with `../` and the containment
  // check quietly rejected it, so every icon request fell through to the SPA
  // fallback and returned index.html with a 200 — a broken icon that looks fine
  // in a log.
  let base = PUBLIC;
  let rel = path.normalize(p).replace(/^(\.\.[/\\])+/, '');
  if (p === '/favicon.ico') {
    base = ASSETS;
    rel = 'sift.ico';
  } else if (p.startsWith('/img/')) {
    base = ASSETS;
    rel = path.normalize(p.slice('/img/'.length));
  }
  const abs = path.join(base, rel);
  if (!isInside(base, abs)) {
    res.writeHead(403).end('forbidden');
    return;
  }
  try {
    const st = await fsp.stat(abs);
    if (st.isDirectory()) {
      return serveStatic(req, res, new URL(url.pathname + '/index.html', 'http://x'));
    }
    const etag = `W/"${st.size}-${Math.round(st.mtimeMs)}"`;
    if (req.headers['if-none-match'] === etag) {
      res.writeHead(304).end();
      return;
    }
    res.writeHead(200, {
      'content-type': MIME[path.extname(abs)] || 'application/octet-stream',
      'content-length': st.size,
      etag,
      'cache-control': 'no-cache',
    });
    if (req.method === 'HEAD') return res.end();
    fs.createReadStream(abs).pipe(res);
  } catch {
    // SPA fallback
    try {
      const index = await fsp.readFile(path.join(PUBLIC, 'index.html'));
      res.writeHead(200, { 'content-type': MIME['.html'], 'cache-control': 'no-cache' }).end(index);
    } catch {
      res.writeHead(404).end('not found');
    }
  }
}

if (process.argv[1] && process.argv[1].endsWith('index.mjs')) {
  startServer()
    .then((s) => {
      console.log(`Sift ${pkg.version} listening on http://0.0.0.0:${PORT}`);
      console.log(`  root:  ${ROOT}`);
      console.log(`  data:  ${DATA}`);
      console.log(`  db:    ${DB_FILE}`);
      console.log(`  watch: ${JSON.stringify(watcher.status())}`);
      const shutdown = async () => {
        console.log('\nshutting down…');
        s.close();
        watcher.stopAll();
        await Promise.allSettled([scanPool.close(), searchPool.close(), indexWorker?.terminate()]);
        try {
          db.close();
        } catch {}
        process.exit(0);
      };
      process.on('SIGINT', shutdown);
      process.on('SIGTERM', shutdown);
    })
    .catch((e) => {
      console.error('failed to start:', e);
      process.exit(1);
    });
}

export { ops, db, scanPool, searchPool };
