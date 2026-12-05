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
import { reconcile, adoptOne, deleteTag, colorsOf, under, noteCleared } from './lib/tagsync.mjs';
import { SUPPORTED_FORMATS, canExtract } from './lib/extract.mjs';
import { isInside, resolveInside, humanBytes } from './lib/util.mjs';
import { SearchEngine } from './lib/search.mjs';
import { Watcher } from './lib/watch.mjs';
import { previewInfo } from './lib/preview.mjs';
import { readTextChunk, readHexPage, compareFiles, highlightCode, checkEditable, saveTextFile, saveImageCopy } from './lib/previewops.mjs';
import { planAddress, launchProgram } from './lib/launch.mjs';
import { recordPick, suggestByFrecency } from './lib/frecency.mjs';
import { saveSession, getSession, listSessions, deleteSession, gitStatusForFolder, folderSize, diskUsage } from './lib/browse.mjs';
import { searchNames, updateNameIndex, rowsUnder } from './lib/nameindex.mjs';
import { recordVisit, recentVisits, visitFor, listPins, setPin, compileNameFilter, resolveScope, namesInScope, REGEX_SNIPPETS } from './lib/nav.mjs';
import { planBulkRename, executeBulkRename } from './lib/bulkrename.mjs';
import { ensureRulesTables, createRule, getRule, listRules, deleteRule, setRuleEnabled, dryRunRule, applyRule } from './lib/rules.mjs';
import { makeGuard, parseAllowedHosts, isExposed } from './lib/guard.mjs';
import { freeCopyName, checkNewName } from './lib/names.mjs';
import { archiveKindOf } from './lib/archive.mjs';
import { parseConditions, meets, CONDITION_SNIPPETS } from './lib/conditions.mjs';
import { regexMatches, REGEX_DEADLINE_MS } from './lib/regexrun.mjs';
import { hashFile, readExpectedSum, partCount, MAX_PARTS, findParts, SEPARATORS } from './lib/pieces.mjs';
import { compareFolders, planSync } from './lib/foldercompare.mjs';
import { checkPassword, decryptedName, ENC_EXT } from './lib/crypt.mjs';
import { machine, drives, findCleanup } from './lib/system.mjs';
import { loadToken, hasToken, sameToken, tokenCookie, signInPage, takeLock } from './lib/auth.mjs';
import { ScriptRunner, PLACEHOLDERS, expandTemplate, checkSchedule, nextDue } from './lib/scripts.mjs';
import { randomUUID } from 'node:crypto';
import { detectType, SNIFF_BYTES } from './lib/filetype.mjs';
import { textlabCatalog, runTextlabPipeline } from './lib/textlab.mjs';
import { Terminal } from './lib/terminal.mjs';
import { THEME_VARS, BUILTIN_THEMES, parseThemeCss, varsToCss, parseThemeFile, themeFileText, themeFileName } from './lib/themes.mjs';
import { maskEnv } from './lib/env.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '..');
const DATA = process.env.SIFT_DATA ? path.resolve(process.env.SIFT_DATA) : path.join(REPO, '.siftdata');
const ROOT = process.env.SIFT_ROOT ? path.resolve(process.env.SIFT_ROOT) : path.join(REPO, 'workspace');
const PUBLIC = path.join(REPO, 'public');
// Shared with the native shell and the installer; see serveStatic below.
const ASSETS = path.join(REPO, 'assets');
const PORT = Number(process.env.PORT || 5173);
// Where it listens, and whom it answers: see server/lib/guard.mjs. The loopback
// address unless HOST says otherwise, because this API has no password and can
// delete files and start a program. HOST=0.0.0.0 puts it on the network, and
// then SIFT_ALLOWED_HOSTS has to name what it will be called by.
const HOST = process.env.HOST || '127.0.0.1';
const guard = makeGuard({ bind: HOST, extraHosts: parseAllowedHosts(process.env.SIFT_ALLOWED_HOSTS) });

fs.mkdirSync(DATA, { recursive: true });
const DB_FILE = path.join(DATA, 'sift.db');
// Whoever has this may use the API (server/lib/auth.mjs).
const AUTH = loadToken(DATA);

const db = openDb(DB_FILE);
const ops = new OperationEngine({ db, root: ROOT, dataDir: DATA });
// The terminal panel's one session: a working folder that cannot leave the
// root, and one command at a time (lib/terminal.mjs).
const term = new Terminal({ root: ROOT });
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

// Tags are read back from the files: when Sift starts, every few minutes, and
// soon after the folder on screen changes. One pass at a time, off this thread
// (lib/tagsync.mjs). SIFT_TAG_SYNC_MS=0 leaves only the pass somebody asks for.
// Read when the server starts and not when this file is loaded, so that
// something that starts it (a test) can say first.
const tagSyncEvery = () => Math.max(0, Number(process.env.SIFT_TAG_SYNC_MS ?? 120000) || 0);
// `rev` goes up when a pass changes what the database says, so the page, which
// asks for /api/health every second or so, knows to draw the list again.
const tagSync = { last: null, running: null, timer: null, soon: null, every_ms: tagSyncEvery(), rev: 0, ended: 0 };

/**
 * How long to leave between one unasked pass and the next. A pass reads every
 * file under the root, so on a large root it is not short: never more often
 * than twenty times what the last one took, which keeps it to a twentieth of
 * one processor however large the root is.
 */
function tagSyncGap(base) {
  return Math.max(base, (tagSync.last?.ms || 0) * 20);
}

/** The recycle area, when it lies inside the root: not a place to read tags from. */
function tagSyncSkip() {
  return isInside(ROOT, ops.trashDir) ? [ops.trashDir] : [];
}

function runTagSync(reason, { forget = false } = {}) {
  if (tagSync.running) return tagSync.running;
  tagSync.running = (async () => {
    try {
      const r = await reconcile({ db, root: ROOT, skip: tagSyncSkip(), forget });
      // `reason` in a pass's own result is why the files could not be read,
      // where they could not. What set the pass off is `trigger`.
      tagSync.last = { ...r, trigger: reason };
      if (r.adopted || r.repaired || r.forgotten) {
        tagSync.rev++;
        pushLog(
          `tags (${reason}): ${r.adopted} file(s) read back, ${r.repaired} given their copy again` +
            (r.forgotten ? `, ${r.forgotten} record(s) of missing files forgotten` : '') +
            ` in ${r.ms} ms`
        );
      }
      return tagSync.last;
    } catch (e) {
      tagSync.last = { ok: false, trigger: reason, error: String(e?.message || e), at: Date.now() };
      pushLog(`tags could not be read back: ${e.message}`);
      return tagSync.last;
    } finally {
      tagSync.running = null;
      if (reason === 'folder changed') tagSync.ended = Date.now();
    }
  })();
  return tagSync.running;
}

/**
 * The folder on screen changed. A folder that something is writing to changes
 * many times a second, and each pass reads the whole root, so: once things
 * have been quiet for a moment, and not sooner after the last pass that a
 * change set off than the gap.
 */
function tagSyncSoon(ms = 1500) {
  if (!tagSync.every_ms || tagSync.stopped) return;
  if (tagSync.soon) clearTimeout(tagSync.soon);
  const wait = Math.max(ms, tagSync.ended + tagSyncGap(10000) - Date.now());
  tagSync.soon = setTimeout(() => {
    tagSync.soon = null;
    runTagSync('folder changed');
  }, wait);
  tagSync.soon.unref?.();
}

function startTagSync() {
  tagSync.every_ms = tagSyncEvery();
  tagSync.stopped = false;
  if (!tagSync.every_ms) return;
  const again = () => {
    if (tagSync.stopped) return;
    tagSync.timer = setTimeout(async () => {
      await runTagSync('timer');
      again();
    }, tagSyncGap(tagSync.every_ms));
    tagSync.timer.unref?.();
  };
  runTagSync('start').then(again);
}

function stopTagSync() {
  tagSync.stopped = true;
  if (tagSync.timer) clearTimeout(tagSync.timer);
  if (tagSync.soon) clearTimeout(tagSync.soon);
  tagSync.timer = null;
  tagSync.soon = null;
}

watcher.on('mode', (m) => {
  watchState.mode = m.mode;
  watchState.detail = m.detail;
  pushLog(`file watching: ${m.detail}`);
});
watcher.on('poll', () => runSync('poll'));
watcher.on('dirchange', ({ file, dir }) => {
  const full = path.join(dir, file);
  // Something arrived in, or left, the folder on screen. If it carries tags
  // the database does not know, they should be on screen soon.
  tagSyncSoon();
  (async () => {
    try {
      await fsp.access(full);
      await indexCall('indexFile', { path: full, force: true });
    } catch {
      await indexCall('removeFile', { path: full });
    }
    // The name index follows the same change, incrementally.
    try {
      updateNameIndex(db, [full]);
    } catch { /* a failed name update is rebuilt later, never fatal */ }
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

/**
 * Sent with a file's own bytes. The file is the user's, and may be anything:
 * an SVG with a script in it, opened as a page of its own, would otherwise run
 * as this server's page and could call the API. `sandbox` gives such a page no
 * origin and no script; `nosniff` keeps the browser to the type that was sent.
 * Neither changes how an <img>, <video> or <audio> shows the same bytes.
 */
const INERT = { 'content-security-policy': 'sandbox', 'x-content-type-options': 'nosniff' };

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
function lexical(p) {
  const s = String(p ?? '');
  const hostAbs = path.isAbsolute(s) && isInside(ROOT, path.normalize(s));
  const abs = hostAbs ? path.normalize(s) : resolveInside(ROOT, s.replace(/^\/+/, ''));
  if (!isInside(ROOT, abs)) throw Object.assign(new Error('path outside workspace'), { status: 403 });
  return abs;
}

// Where a path leads, and not only how it is written. Until 1.7.0 the check
// was on the spelling alone, so a link inside the root that pointed outside it
// was a door: `/link/anything` is spelt inside the root and is not in it.
//
// The real root is asked for once it exists and remembered while it stays put.
let rootReal = null;
function realRoot() {
  if (rootReal) return rootReal;
  try {
    rootReal = fs.realpathSync.native(ROOT);
  } catch {
    return ROOT; // not made yet: nothing can be reached through it either
  }
  return rootReal;
}

const outside = () =>
  Object.assign(new Error('that path leads outside the folder Sift manages, through a link'), { status: 403 });

/**
 * The real place of the nearest part of `abs` that exists, with what does not
 * exist yet put back on the end. A link that leads nowhere is refused: writing
 * to it would make a file wherever it points.
 */
function realOf(abs) {
  const tail = [];
  let cur = abs;
  for (;;) {
    try {
      const real = fs.realpathSync.native(cur);
      return tail.length ? path.join(real, ...tail.reverse()) : real;
    } catch (e) {
      if (e.code !== 'ENOENT' && e.code !== 'ENOTDIR') throw outside();
      let dangling = false;
      try {
        dangling = fs.lstatSync(cur).isSymbolicLink();
      } catch {
        /* it is simply not there */
      }
      if (dangling) throw outside();
      const parent = path.dirname(cur);
      if (parent === cur) return abs;
      tail.push(path.basename(cur));
      cur = parent;
    }
  }
}

/**
 * A path that will be read, listed or written through: all of it must lead
 * inside the root.
 */
function safe(p) {
  const abs = lexical(p);
  if (!isInside(realRoot(), realOf(abs))) throw outside();
  return abs;
}

/**
 * A path that names an entry to act on: rename it, move it, delete it, copy
 * it. The folder it is in must be inside the root. The entry itself may be a
 * link to anywhere, because those act on the link and not on what it points at.
 */
function safeEntry(p, seen = null) {
  const abs = lexical(p);
  if (normKey(abs) === normKey(ROOT)) return abs;
  const dir = path.dirname(abs);
  if (seen?.has(dir)) return abs;
  if (!isInside(realRoot(), realOf(dir))) throw outside();
  seen?.add(dir);
  return abs;
}

/**
 * A list of entries, which are usually all in one folder: the folder is
 * resolved once for the list. Not remembered between requests, so a link put
 * in place later is seen.
 */
function safeEntries(list) {
  const seen = new Set();
  return (list || []).map((p) => safeEntry(p, seen));
}

/** A new name for something, which is a name and not a path. */
function safeName(value) {
  const name = String(value ?? '').trim();
  if (!name || name === '.' || name === '..' || /[\\/\0]/.test(name)) {
    throw Object.assign(new Error('a name cannot be empty, or hold a slash'), { status: 400 });
  }
  return name;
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
      copy_verify: getSetting(db, 'copy_verify', false),
      copy_speed_cap_mb: getSetting(db, 'copy_speed_cap_mb', 0),
      address_commands: getSetting(db, 'address_commands', true),
      custom_theme_css: getSetting(db, 'custom_theme_css', ''),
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
  tags_rev: tagSync.rev,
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
  // Names that begin with a dot are left out unless the setting says to show
  // them. `hidden=1` asks for them this once, whatever the setting.
  const showHidden = q.hidden === '1' || getSetting(db, 'show_hidden', false) === true;
  const out = await scanPool.call('list', {
    dir,
    metaFile: DB_FILE,
    withMeta: q.meta !== '0',
    eager: q.eager !== '0',
    showHidden,
  });
  if (!out.ok) throw Object.assign(new Error(`cannot open folder (${out.error})`), { status: 400 });
  // Watch the folder the user is actually looking at, so the listing stays live.
  out.watch = watcher.watchDir(dir);
  out.rel = rel(dir);
  out.show_hidden = showHidden;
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
  // Each is looked at, not through: a link that points outside the root is
  // still a row in the list.
  const paths = safeEntries((body.paths || []).slice(0, 400));
  return scanPool.call('statMany', { paths });
});

route('GET', '/api/tree', async (q) => {
  const dir = safe(q.path || '/');
  const out = await scanPool.call('tree', { dir, showHidden: getSetting(db, 'show_hidden', false) === true });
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
    // A file being looked at is read on the spot: if it carries tags the
    // database has no record of, the record is made before the answer is.
    tags: ((await adoptOne(db, p)), tagsForPath(db, p)).map((t) => ({ ...t, path: tagPathOf(db, t.id) })),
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
  res.writeHead(200, { 'content-type': type, 'content-length': st.size, 'cache-control': 'max-age=30', ...INERT });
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
  // The files that carried it are written again without it. Otherwise the next
  // time tags are read back from files, the tag would be back.
  const r = await deleteTag(db, Number(q.id));
  return { ok: true, files: r.files || 0, tags: allTags(db) };
});

// Tags read back from the files, now. `forget` also deletes the records of
// files that are not there, which nothing does unasked.
route('POST', '/api/tags/reconcile', async (q, req) => {
  const body = await readBody(req);
  if (tagSync.running) await tagSync.running;
  const r = await runTagSync(body.forget ? 'asked, forgetting' : 'asked', { forget: !!body.forget });
  return { ...r, tags: allTags(db) };
});
route('GET', '/api/tags/sync', async () => ({ last: tagSync.last, running: !!tagSync.running, every_ms: tagSync.every_ms, rev: tagSync.rev }));

route('POST', '/api/tags/color', async (q, req) => {
  const body = await readBody(req);
  db.prepare('UPDATE tag SET color=? WHERE id=?').run(body.color, Number(body.id));
  return { ok: true, tags: allTags(db) };
});

route('GET', '/api/tags/assignments', async () => {
  // Under this root only. The database keeps absolute paths, so it can hold
  // another root's files; and a deleted file's tags are with it in the
  // recycle area, which is not a place a list of tagged files should show.
  const [lo, hi] = under(normKey(ROOT));
  const trash = tagSyncSkip().map((t) => under(normKey(t)));
  const rows = db
    .prepare(
      `SELECT a.path_key, a.portable, t.id, t.name, t.color, t.parent_id
         FROM tag_assign a JOIN tag t ON t.id=a.tag_id
        WHERE a.path_key >= ? AND a.path_key < ?
        ORDER BY a.assigned_at DESC LIMIT 2000`
    )
    .all(lo, hi)
    .filter((r) => !trash.some(([a, b]) => r.path_key >= a && r.path_key < b))
    .slice(0, 500);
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
  const w = await writeTags(target, current, colorsOf(db, current));
  portable = w.ok;
  portableVia = w.via;
  portableNote = w.reason;
  if (w.ok) {
    db.prepare('UPDATE tag_assign SET portable=1 WHERE path_key=?').run(normKey(target));
  } else {
    // The file's copy is now out of date. Where tags remain, their rows say
    // so. Where the last one was taken off there is no row to say it, and
    // without a note the file's stale copy would be read back as news.
    db.prepare('UPDATE tag_assign SET portable=0 WHERE path_key=?').run(normKey(target));
    if (remove && current.length === 0) noteCleared(db, target);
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
  // One scope, resolved in one place (nav.mjs), shared with the name filter:
  // folder = the open folder only, subfolders = it and everything under it
  // (the historic Ctrl+F behaviour), root = the whole managed root.
  const resolved = resolveScope(body.scope, { folder: body.folder ? safe(body.folder) : null, root: ROOT });
  const out = await searchPool.call('search', {
    q: body.q,
    opts: {
      rootFolder: resolved.rootFolder,
      directOnly: resolved.directOnly,
      semantic: body.semantic !== false,
      keyword: body.keyword !== false,
      limit: body.limit || 40,
    },
  });
  out.wall_ms = round(performance.now() - t0);
  out.scope = resolved.scope;
  return out;
});

// --- navigation history, pins, and the name filter ---------------------------
route('POST', '/api/history', async (q, req) => {
  const body = await readBody(req);
  const v = recordVisit(db, safe(body.path || '/'));
  return v ? { ...v, rel: rel(v.path) } : { ok: false };
});
route('GET', '/api/history', async (q) => ({
  pins: listPins(db).map((p) => ({ path: p, rel: rel(p), pinned: true })),
  recent: recentVisits(db, { limit: Number(q.limit || 10), exclude: q.exclude ? safe(q.exclude) : null }).map((v) => ({
    ...v,
    rel: rel(v.path),
    pinned: listPins(db).includes(v.path),
  })),
}));
route('POST', '/api/pins', async (q, req) => {
  const body = await readBody(req);
  const pins = setPin(db, safe(body.path || '/'), body.pinned !== false);
  return { pins: pins.map((p) => ({ path: p, rel: rel(p), pinned: true })) };
});
route('GET', '/api/pins', async () => ({
  pins: listPins(db).map((p) => ({ path: p, rel: rel(p), pinned: true })),
}));
route('GET', '/api/visit', async (q) => {
  const v = q.path ? visitFor(db, safe(q.path)) : null;
  return v ? { ...v, rel: rel(v.path) } : { visits: 0, last_ts: null };
});
route('POST', '/api/filter', async (q, req, res) => {
  const body = await readBody(req);
  // The page asks again as a person types: a match still running for the
  // last keystroke is stopped when its request goes away.
  const stop = new AbortController();
  res.once('close', () => {
    if (!res.writableEnded) stop.abort();
  });
  const resolved = resolveScope(body.scope, { folder: body.folder ? safe(body.folder) : null, root: ROOT });
  // Size and date words ("larger:10mb newer:7d") come out first; what is left
  // is the name pattern.
  const parsed = parseConditions(body.q || '');
  const compiled = compileNameFilter(parsed.name, {
    mode: body.mode === 'regex' ? 'regex' : 'plain',
    caseSensitive: body.caseSensitive === true,
  });
  const { rows, capped } = rowsUnder(db, resolved.scope === 'root' ? null : resolved.under, {});
  const inScope = namesInScope(rows, resolved.scope === 'root' ? { ...resolved, under: null } : resolved);
  // A regular expression is tested in a worker with a deadline: one that
  // backtracks without end used to stop this server for everyone. Plain
  // text is matched here; it cannot run away. compiled.ok is false for a
  // pattern that does not parse, and then nothing is tested at all.
  const regexError = [];
  let named;
  if (compiled.ok && compiled.mode === 'regex' && parsed.name) {
    const r = await regexMatches(inScope.map((x) => x.name), parsed.name, { caseSensitive: body.caseSensitive === true, signal: stop.signal });
    if (r.aborted) throw Object.assign(new Error('the filter was asked again'), { status: 499 });
    if (r.timedOut) regexError.push(`this pattern took longer than ${REGEX_DEADLINE_MS / 1000} s on ${inScope.length.toLocaleString()} names and was stopped — try a simpler one`);
    if (r.error) regexError.push(r.error);
    named = r.matches ? inScope.filter((_, i) => r.matches.has(i)) : [];
  } else {
    named = inScope.filter((r) => compiled.test(r.name));
  }
  // Conditions need each candidate's size or date: read from the disk, a
  // batch at a time, and at most CONDITION_LIMIT of them.
  const CONDITION_LIMIT = 3000;
  const unchecked = parsed.conds.length && named.length > CONDITION_LIMIT;
  if (parsed.conds.length) {
    const candidates = named.slice(0, CONDITION_LIMIT);
    const kept = [];
    for (let i = 0; i < candidates.length && kept.length < 200; i += 64) {
      const batch = candidates.slice(i, i + 64);
      const stats = await Promise.all(batch.map((r) => fsp.stat(r.path).catch(() => null)));
      batch.forEach((r, j) => {
        const st = stats[j];
        if (st && meets(parsed.conds, { size: st.isDirectory() ? null : st.size, mtime: st.mtimeMs })) kept.push({ ...r, size: st.isDirectory() ? null : st.size, mtime: Math.round(st.mtimeMs) });
      });
    }
    named = kept;
  }
  const hits = named.slice(0, 200);
  const errors = [...parsed.errors, ...(compiled.ok ? [] : [compiled.error]), ...regexError];
  return {
    ok: errors.length === 0,
    error: errors.join('; ') || null,
    scope: resolved.scope,
    capped: capped || Boolean(unchecked),
    total: inScope.length,
    conditions: parsed.conds.map((c) => c.text),
    hits: hits.map((h) => ({ ...h, rel: rel(h.path) })),
    snippets: [...REGEX_SNIPPETS, ...CONDITION_SNIPPETS],
  };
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
  // What this person picked before, for these letters, outranks a fresh guess.
  out.frecency = suggestByFrecency(db, text);
  // Fast file-name matches from the name index ride along with content search.
  try {
    out.names = searchNames(db, text, { limit: 6 }).map((h) => ({ ...h, rel: rel(h.path) }));
  } catch {
    out.names = [];
  }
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
// What an operation is given. Its sources are entries: a link is renamed,
// moved, deleted or copied as a link. Its destination is a folder that will be
// written into, and all of that must be inside the root. A rename's
// destination is neither: it is the new name.
//
// Until 1.7.0 the new name went through the same check as a path, came out as
// a path in the root, and the engine, handed a whole path, moved the file
// there. Renaming a file in any folder but the top one took it to the top
// folder. The page then showed the folder it had been in, without it, and
// said "Renamed".
function opArgs(body) {
  const sources = safeEntries(body.sources);
  if (body.kind === 'rename') return { sources, dest: safeName(body.dest) };
  return { sources, dest: body.dest ? safe(body.dest) : null };
}

route('POST', '/api/ops/preview', async (q, req) => {
  const body = await readBody(req);
  const { sources, dest } = opArgs(body);
  return ops.preview({ kind: body.kind, sources, dest });
});

route('POST', '/api/ops', async (q, req) => {
  const body = await readBody(req);
  const { sources, dest } = opArgs(body);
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
  const p = ops.submit({ kind: body.kind, sources, dest, total_bytes: body.total_bytes || 0, total_items: body.total_items || 0, options: body.options || {} });
  return { accepted: true, op: await p };
});

route('GET', '/api/ops/live', async () => ops.liveOps());
route('GET', '/api/ops/history', async (q) => ({
  history: db.prepare('SELECT * FROM op ORDER BY ts DESC LIMIT ?').all(Number(q.limit || 40)),
}));
route('POST', '/api/ops/:id/cancel', async (q) => ops.cancel(Number(q.id)));
route('POST', '/api/ops/pause', async () => ops.pause());
route('POST', '/api/ops/resume', async () => ops.resume());

// --- the recycle area ------------------------------------------------------
// What is in it, and emptying it. Nothing empties it unasked.
route('GET', '/api/trash', async () => ops.trashInfo());
route('POST', '/api/trash/empty', async (q, req) => {
  const body = await readBody(req);
  const days = Number(body.older_than_days);
  const r = await ops.emptyTrash({ olderThanMs: Number.isFinite(days) && days > 0 ? days * 86400000 : 0 });
  pushLog(`recycle area emptied: ${r.removed} deletion(s), ${humanBytes(r.bytes)}` + (r.kept ? `, ${r.kept} kept` : ''));
  return r;
});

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

// --- DirectLook preview ------------------------------------------------------
// Classification and one stat only; the bytes themselves travel over the
// routes the overlay already uses (/api/file, /api/archive, /api/media).
route('GET', '/api/preview', async (q) => {
  const p = safe(q.path);
  const info = await previewInfo(p);
  return { ...info, path: rel(p) };
});

// --- the previewer's operations (lib/previewops.mjs) ------------------------
// Chunked text: the pane asks for the piece it is showing, so a large log
// opens at once and grows on request instead of crossing the wire whole.
route('GET', '/api/file/chunk', async (q) => {
  const p = safe(q.path);
  const r = await readTextChunk(p, { offset: Number(q.offset || 0), length: Number(q.length || 0) || undefined });
  return { ...r, path: rel(p), name: path.basename(p) };
});

// A page of hex: offset, bytes, ASCII. Paged for the same reason.
route('GET', '/api/hex', async (q) => {
  const p = safe(q.path);
  const r = await readHexPage(p, { offset: Number(q.offset || 0), rows: Number(q.rows || 0) || undefined });
  return { ...r, path: rel(p), name: path.basename(p) };
});

// Colour for code, from the hand-rolled tokenizer. Reads the file's first
// HIGHLIGHT_MAX characters on the server; the answer says when it cut.
route('GET', '/api/file/highlight', async (q) => {
  const p = safe(q.path);
  const chunk = await readTextChunk(p, { offset: 0, length: 256 * 1024 });
  if (chunk.binary) return { binary: true, size: chunk.size, note: 'no highlighting for a binary file' };
  const h = highlightCode(chunk.text, p);
  return { ...h, size: chunk.size, path: rel(p), name: path.basename(p) };
});

// Whether the editor may open this file, and why not when it may not.
route('GET', '/api/file/editable', async (q) => {
  const p = safe(q.path);
  const why = await checkEditable(p);
  return { editable: why === null, reason: why, path: rel(p) };
});

// Save edited text. The guards live in the operation: binary, too large,
// read-only, and changed-on-disk are all refused before anything is written.
route('POST', '/api/file/save', async (q, req) => {
  const body = await readBody(req);
  const p = safe(body.path);
  const r = await saveTextFile(p, body.text ?? '', { expectedMtime: body.mtime ?? null });
  pushLog(`edited ${rel(p)} (${r.size} bytes)`);
  return { ok: true, ...r, path: rel(p) };
});

// Compare two files: a line diff for text, an honest byte answer otherwise.
route('POST', '/api/compare', async (q, req) => {
  const body = await readBody(req);
  const a = safe(body.a);
  const b = safe(body.b);
  const r = await compareFiles(a, b);
  return { ...r, a: { ...r.a, path: rel(a) }, b: { ...r.b, path: rel(b) } };
});

// An edited image arrives as base64 from the page's canvas and is saved as
// a NEW file beside the original — saveImageCopy refuses a taken name.
route('POST', '/api/image/save', async (q, req) => {
  const body = await readBody(req);
  const src = safe(body.path);
  const buf = Buffer.from(String(body.data || ''), 'base64');
  const r = await saveImageCopy(path.dirname(src), body.name, buf);
  pushLog(`image edit saved as ${r.name} beside ${rel(src)}`);
  return { ok: true, ...r, path: rel(path.join(path.dirname(src), r.name)) };
});

// Raw media bytes for the DirectLook player, with Range support so a video
// can seek. Limited to the media types preview.mjs classifies as playable.
route('GET', '/api/media', async (q, req, res) => {
  const p = safe(q.path);
  const info = await previewInfo(p);
  if (!info.media_type) throw Object.assign(new Error('not a playable media file'), { status: 415 });
  const range = req.headers.range;
  if (range) {
    const m = /^bytes=(\d*)-(\d*)$/.exec(range);
    if (m) {
      const start = m[1] ? Number(m[1]) : 0;
      const end = m[2] ? Math.min(Number(m[2]), info.size - 1) : info.size - 1;
      res.writeHead(206, {
        'content-type': info.media_type,
        'content-length': end - start + 1,
        'content-range': `bytes ${start}-${end}/${info.size}`,
        'accept-ranges': 'bytes',
        ...INERT,
      });
      fs.createReadStream(p, { start, end }).pipe(res);
      return STREAMED;
    }
  }
  res.writeHead(200, { 'content-type': info.media_type, 'content-length': info.size, 'accept-ranges': 'bytes', ...INERT });
  fs.createReadStream(p).pipe(res);
  return STREAMED;
});

// --- archives as folders -------------------------------------------------------
route('GET', '/api/archive', async (q) => {
  const p = safe(q.path);
  const w = new Worker(new URL('./workers/archive-worker.mjs', import.meta.url), {
    workerData: { job: 'list', path: p },
  });
  const out = await new Promise((resolve, reject) => {
    w.once('message', resolve);
    w.once('error', reject);
  });
  await w.terminate();
  if (!out.ok) throw Object.assign(new Error(out.error || 'cannot read archive'), { status: 400 });
  return { ...out, path: rel(p) };
});

// Extract (one entry, or all) and create go through the operation queue, so
// they are cancellable and undoable like every other mutation.
route('POST', '/api/archive/extract', async (q, req) => {
  const body = await readBody(req);
  const archive = safe(body.path);
  const dest = safe(body.dest || '/');
  const op = await ops.submit({ kind: 'extract', sources: [archive], dest, options: { entry: body.entry || null } });
  return { accepted: true, op };
});
route('POST', '/api/archive/create', async (q, req) => {
  const body = await readBody(req);
  const sources = (body.sources || []).map(safe);
  if (!sources.length) throw Object.assign(new Error('nothing to put in the archive'), { status: 400 });
  // Either a folder and a name, or a full destination (the older form).
  let dest;
  if (body.name != null) {
    const n = checkNewName(body.name);
    if (!n.ok) throw Object.assign(new Error(n.error), { status: 400 });
    // .zip, .tar, .tar.gz or .tgz, as the name says; .zip when it says none.
    const name = archiveKindOf(n.name) ? n.name : `${n.name}.zip`;
    dest = safe(path.join(safe(body.folder || path.dirname(sources[0])), name));
  } else dest = safe(body.dest);
  // A new archive never takes the place of a file that is there: until now
  // making a second one wrote over the first.
  if (fs.existsSync(dest)) throw Object.assign(new Error(`${path.basename(dest)} already exists: choose another name`), { status: 409 });
  const op = await ops.submit({ kind: 'archive-create', sources, dest });
  return { accepted: true, op, path: rel(dest) };
});

// --- checksums, split, join, merge ------------------------------------------
// Group 2 of the plan to replace OneCommander offline (server/lib/pieces.mjs).
// Split, join and merge make new files only, through the queue, with undo.

/** The files an operation made, as the page names them. */
function madeBy(op) {
  try {
    return (JSON.parse(op?.detail || '{}').made || []).map(rel);
  } catch {
    return [];
  }
}

route('GET', '/api/hash', async (q) => {
  const p = safe(q.path);
  const st = await fsp.stat(p);
  if (!st.isFile()) throw Object.assign(new Error('only a file has a checksum'), { status: 400 });
  const algo = String(q.algo || 'sha256').toLowerCase();
  const t0 = performance.now();
  const hex = await hashFile(p, algo);
  return { path: rel(p), algo, hex, size: st.size, ms: round(performance.now() - t0) };
});

route('POST', '/api/hash/check', async (q, req) => {
  const body = await readBody(req);
  const p = safe(body.path);
  const want = readExpectedSum(body.expected, path.basename(p));
  if (want.error) throw Object.assign(new Error(want.error), { status: 400 });
  if (!want.algo) throw Object.assign(new Error('that sum is not the length of MD5, SHA-1, SHA-256 or SHA-512'), { status: 400 });
  const hex = await hashFile(p, want.algo);
  return { path: rel(p), algo: want.algo, hex, expected: want.hex, match: hex === want.hex };
});

route('POST', '/api/split', async (q, req) => {
  const body = await readBody(req);
  const src = safe(body.path);
  const partSize = Math.floor(Number(body.part_size));
  if (!(partSize >= 1024)) throw Object.assign(new Error('a part is at least 1 KB'), { status: 400 });
  const st = await fsp.stat(src);
  const count = partCount(st.size, partSize);
  if (count > MAX_PARTS) throw Object.assign(new Error(`that would make ${count.toLocaleString()} parts; the most is ${MAX_PARTS}`), { status: 400 });
  const dest = body.folder ? safe(body.folder) : null;
  const op = await ops.submit({ kind: 'split', sources: [src], dest, options: { partSize } });
  return { accepted: true, op, made: madeBy(op), parts: count };
});

route('POST', '/api/join', async (q, req) => {
  const body = await readBody(req);
  const part = safe(body.path);
  const found = await findParts(part);
  const op = await ops.submit({ kind: 'join', sources: [part], dest: null, options: {} });
  return { accepted: true, op, made: madeBy(op), parts: found.parts.map(rel) };
});

route('POST', '/api/merge', async (q, req) => {
  const body = await readBody(req);
  const sources = (body.paths || []).map(safe);
  if (sources.length < 2) throw Object.assign(new Error('merging needs two files or more'), { status: 400 });
  const n = checkNewName(body.name);
  if (!n.ok) throw Object.assign(new Error(n.error), { status: 400 });
  const target = safe(path.join(body.folder ? safe(body.folder) : path.dirname(sources[0]), n.name));
  if (fs.existsSync(target)) throw Object.assign(new Error(`${n.name} already exists: choose another name`), { status: 409 });
  const separator = Object.hasOwn(SEPARATORS, body.separator) ? body.separator : 'newline';
  const op = await ops.submit({ kind: 'merge', sources, dest: null, options: { target, separator } });
  return { accepted: true, op, made: madeBy(op) };
});

// --- folder compare and sync -------------------------------------------------
// Group 3 of the plan to replace OneCommander offline (foldercompare.mjs).
// The plan is always made here, from the folders as they are now: the page
// says which folders, which way, and which rows were ticked, never the steps.
async function syncPair(body) {
  const left = safe(body.left);
  const right = safe(body.right);
  for (const [p, side] of [[left, 'left'], [right, 'right']]) {
    const st = await fsp.stat(p).catch(() => null);
    if (!st?.isDirectory()) throw Object.assign(new Error(`the ${side} side is not a folder`), { status: 400 });
  }
  if (isInside(left, right) || isInside(right, left)) {
    throw Object.assign(new Error('one folder is inside the other: they cannot be compared or synced with each other'), { status: 400 });
  }
  return { left, right, content: body.content === 'hash' ? 'hash' : 'quick' };
}

const COMPARE_ROWS_SENT = 10_000;

route('POST', '/api/compare-folders', async (q, req) => {
  const body = await readBody(req);
  const { left, right, content } = await syncPair(body);
  const t0 = performance.now();
  const cmp = await compareFolders(left, right, { content, skip: tagSyncSkip() });
  const slim = (e) => (e ? { size: e.size, mtime: e.mtime, dir: e.dir } : null);
  return {
    left: rel(left),
    right: rel(right),
    content,
    counts: cmp.counts,
    truncated: cmp.truncated,
    rows_cut: cmp.rows.length > COMPARE_ROWS_SENT,
    rows: cmp.rows.slice(0, COMPARE_ROWS_SENT).map((r) => ({ rel: r.rel, status: r.status, newer: r.newer, left: slim(r.left), right: slim(r.right) })),
    took_ms: round(performance.now() - t0),
  };
});

async function syncPlan(body) {
  const pair = await syncPair(body);
  const cmp = await compareFolders(pair.left, pair.right, { content: pair.content, skip: tagSyncSkip() });
  const direction = ['to-right', 'to-left', 'both'].includes(body.direction) ? body.direction : 'to-right';
  const plan = planSync(cmp, { direction, removeExtra: body.remove_extra === true && direction !== 'both', only: Array.isArray(body.only) ? body.only : null });
  return { ...pair, direction, plan, truncated: cmp.truncated };
}

route('POST', '/api/sync/plan', async (q, req) => {
  const body = await readBody(req);
  const { direction, plan, truncated } = await syncPlan(body);
  return { direction, steps: plan.steps, skipped: plan.skipped, truncated };
});

route('POST', '/api/sync', async (q, req) => {
  const body = await readBody(req);
  const { left, right, direction, plan, truncated } = await syncPlan(body);
  if (truncated) throw Object.assign(new Error('one side has more entries than a compare reads: sync a smaller folder'), { status: 400 });
  if (!plan.steps.length) return { accepted: false, note: 'nothing to do: the folders already agree, as far as what was chosen goes', skipped: plan.skipped };
  const op = await ops.submit({ kind: 'sync', sources: [left, right], dest: null, options: { left, right, direction, steps: plan.steps } });
  return { accepted: true, op, steps: plan.steps.length, skipped: plan.skipped };
});

// --- encryption ---------------------------------------------------------------
// Group 4 of the plan to replace OneCommander offline (crypt.mjs). The
// password is in the request's body only: never in an address, never stored,
// never written to the log or to the operation's record.
route('POST', '/api/encrypt', async (q, req) => {
  const body = await readBody(req);
  const src = safe(body.path);
  const ok = checkPassword(body.password);
  if (!ok.ok) throw Object.assign(new Error(ok.error), { status: 400 });
  const name = body.name != null ? checkNewName(body.name) : { ok: true, name: `${path.basename(src)}${ENC_EXT}` };
  if (!name.ok) throw Object.assign(new Error(name.error), { status: 400 });
  const target = safe(path.join(path.dirname(src), name.name));
  if (fs.existsSync(target)) throw Object.assign(new Error(`${name.name} already exists: choose another name`), { status: 409 });
  const op = await ops.submit({ kind: 'encrypt', sources: [src], dest: null, options: { target }, secret: String(body.password) });
  return { accepted: true, op, made: op.status === 'done' ? [rel(target)] : [] };
});

route('POST', '/api/decrypt', async (q, req) => {
  const body = await readBody(req);
  const src = safe(body.path);
  const name = body.name != null ? checkNewName(body.name) : { ok: true, name: decryptedName(path.basename(src)) };
  if (!name.ok) throw Object.assign(new Error(name.error), { status: 400 });
  const target = safe(path.join(path.dirname(src), name.name));
  if (fs.existsSync(target)) throw Object.assign(new Error(`${name.name} already exists: choose another name, or move it away first`), { status: 409 });
  const op = await ops.submit({ kind: 'decrypt', sources: [src], dest: null, options: { target }, secret: String(body.password ?? '') });
  return { accepted: true, op, made: op.status === 'done' ? [rel(target)] : [] };
});

// --- system, drives, cleanup ----------------------------------------------------
// Group 5 of the plan to replace OneCommander offline (system.mjs).
route('GET', '/api/system', async () => {
  const [drv, trash] = await Promise.all([drives({ root: ROOT }), ops.trashInfo().catch(() => null)]);
  return { machine: machine(), drives: drv, root: { path: ROOT, label: path.basename(ROOT) }, recycle: trash };
});

// Defragmenting and trimming are Windows' own job: Sift opens its tool for
// it and does nothing to a drive itself.
route('POST', '/api/system/optimize-drives', async () => {
  if (process.platform !== 'win32') throw Object.assign(new Error('Optimize Drives is a Windows tool; this system looks after its drives itself'), { status: 400 });
  const r = await launchProgram({ kind: 'program', program: 'dfrgui.exe', args: [], cwd: null });
  return { launched: true, ...r };
});

// What could go, inside Sift's root only. Nothing is removed here: the page
// sends what a person ticks to the ordinary delete, into the recycle area.
route('GET', '/api/cleanup', async (q) => {
  const largeMb = Math.max(1, Number(q.large_mb) || 100);
  const days = Math.max(1, Number(q.older_days) || 365);
  const t0 = performance.now();
  const r = await findCleanup(ROOT, { largeBytes: largeMb * 1024 * 1024, olderThanMs: days * 86400e3, skip: tagSyncSkip() });
  return {
    items: r.items.map((i) => ({ ...i, path: undefined, rel: rel(i.path) })),
    scanned: r.scanned,
    truncated: r.truncated,
    took_ms: round(performance.now() - t0),
  };
});

// --- scripts, batches, schedules -------------------------------------------------
// Group 7 of the plan to replace OneCommander offline (scripts.mjs). Behind
// the token, like every route: until the API answered only its owner, this
// would have let any program on the machine run anything.
const scriptRunner = new ScriptRunner({ root: ROOT });

const savedScripts = () => (Array.isArray(getSetting(db, 'scripts', [])) ? getSetting(db, 'scripts', []) : []);
const savedSchedules = () => (Array.isArray(getSetting(db, 'schedules', [])) ? getSetting(db, 'schedules', []) : []);

function publicRun(r) {
  return r && {
    id: r.id,
    label: r.label,
    source: r.source,
    started: r.started,
    ended: r.ended,
    status: r.status,
    total: r.total,
    done: r.results.length,
    results: r.results.map((x) => ({ rel: x.rel, code: x.code, out: x.out, err: x.err, ms: x.ms, timed_out: x.timedOut, cut: x.cut })),
  };
}

route('GET', '/api/scripts', async () => ({
  scripts: savedScripts(),
  schedules: savedSchedules(),
  runs: scriptRunner.runs.map((r) => ({ ...publicRun(r), results: undefined })),
  placeholders: Object.fromEntries(Object.entries(PLACEHOLDERS).map(([k, v]) => [k, v.says])),
  busy: scriptRunner.busy,
}));

route('POST', '/api/scripts', async (q, req) => {
  const body = await readBody(req);
  const name = String(body.name || '').trim();
  if (!name) throw Object.assign(new Error('a script needs a name'), { status: 400 });
  expandTemplate(body.command); // refuses an empty command or an unknown {placeholder}
  const list = savedScripts();
  const id = body.id && list.some((s) => s.id === body.id) ? body.id : randomUUID();
  const next = [...list.filter((s) => s.id !== id), { id, name, command: String(body.command) }].sort((a, b) => a.name.localeCompare(b.name));
  setSetting(db, 'scripts', next);
  return { scripts: next, id };
});

route('DELETE', '/api/scripts/:id', async (q) => {
  const next = savedScripts().filter((s) => s.id !== q.id);
  setSetting(db, 'scripts', next);
  // A schedule of a script that is gone has nothing to run.
  setSetting(db, 'schedules', savedSchedules().filter((s) => s.script_id !== q.id));
  return { scripts: next };
});

route('POST', '/api/scripts/run', async (q, req) => {
  const body = await readBody(req);
  const script = body.script_id ? savedScripts().find((s) => s.id === body.script_id) : null;
  if (body.script_id && !script) throw Object.assign(new Error('no such script'), { status: 404 });
  const template = script ? script.command : String(body.command || '');
  const paths = Array.isArray(body.paths) ? body.paths.map(safe) : [];
  for (const p of paths) {
    if (!(await fsp.stat(p).catch(() => null))) throw Object.assign(new Error(`${rel(p)} is not there`), { status: 400 });
  }
  const cwd = body.folder ? safe(body.folder) : null;
  const run = scriptRunner.start({ template, paths, cwd, label: script?.name || null, source: 'manual' });
  return publicRun(run);
});

route('GET', '/api/scripts/runs/:id', async (q) => {
  const r = scriptRunner.get(q.id);
  if (!r) throw Object.assign(new Error('no such run (only the last 20 are kept, while Sift runs)'), { status: 404 });
  return publicRun(r);
});

route('POST', '/api/scripts/stop', async () => ({ stopped: scriptRunner.stop() }));

route('POST', '/api/schedules', async (q, req) => {
  const body = await readBody(req);
  const script = savedScripts().find((s) => s.id === body.script_id);
  if (!script) throw Object.assign(new Error('choose a saved script to schedule'), { status: 400 });
  const when = checkSchedule(body);
  if (!when.ok) throw Object.assign(new Error(when.error), { status: 400 });
  // Run once in a folder: only {dir} means anything there.
  const { used } = expandTemplate(script.command);
  if (used.some((k) => k !== 'dir')) throw Object.assign(new Error(`a scheduled script runs once in its folder, so it can use {dir} only; "${script.name}" uses ${used.map((k) => `{${k}}`).join(' ')}`), { status: 400 });
  const folder = safe(body.folder || '/');
  const list = savedSchedules();
  const id = body.id && list.some((s) => s.id === body.id) ? body.id : randomUUID();
  const old = list.find((s) => s.id === id);
  const entry = { id, script_id: script.id, folder: rel(folder), every_minutes: when.every_minutes, daily_at: when.daily_at, enabled: body.enabled !== false, last_run: old?.last_run ?? null, last_status: old?.last_status ?? null };
  setSetting(db, 'schedules', [...list.filter((s) => s.id !== id), entry]);
  return { schedules: savedSchedules() };
});

route('DELETE', '/api/schedules/:id', async (q) => {
  setSetting(db, 'schedules', savedSchedules().filter((s) => s.id !== q.id));
  return { schedules: savedSchedules() };
});

// Twice a minute, while Sift runs: a schedule that is due runs, when no other
// batch is running; one that waited runs at the next look. Nothing runs while
// Sift is not running, and the page says so.
let scheduleTimer = null;
const scheduleRuns = new Map(); // schedule id -> run id
function scheduleTick(now = Date.now()) {
  const list = savedSchedules();
  let changed = false;
  for (const s of list) {
    const runId = scheduleRuns.get(s.id);
    const done = runId && scriptRunner.get(runId);
    if (done && done.status !== 'running') {
      s.last_status = done.status;
      scheduleRuns.delete(s.id);
      changed = true;
    }
    if (!s.enabled || scriptRunner.busy || scheduleRuns.has(s.id)) continue;
    if (now < nextDue(s, s.last_run, now)) continue;
    const script = savedScripts().find((x) => x.id === s.script_id);
    if (!script) continue;
    try {
      const run = scriptRunner.start({ template: script.command, cwd: safe(s.folder), label: `${script.name} (scheduled)`, source: 'schedule' });
      scheduleRuns.set(s.id, run.id);
      s.last_run = now;
      s.last_status = 'running';
    } catch (e) {
      s.last_run = now;
      s.last_status = `not run: ${e.message}`;
    }
    changed = true;
  }
  if (changed) setSetting(db, 'schedules', list);
}
function startScheduler() {
  if (scheduleTimer) return;
  scheduleTimer = setInterval(() => {
    try {
      scheduleTick();
    } catch (e) {
      pushLog(`schedules: ${e.message}`);
    }
  }, 30_000);
  scheduleTimer.unref?.();
}
function stopScheduler() {
  clearInterval(scheduleTimer);
  scheduleTimer = null;
  scriptRunner.stop();
}

// --- the recycle area's limit -----------------------------------------------------
// Off unless a person sets one (Settings): an age, a size, or both. Kept after
// every operation and every six hours while Sift runs, oldest deletions first,
// and written in the log when it removes anything.
function recycleLimits() {
  const days = Number(getSetting(db, 'recycle_max_days', 0)) || 0;
  const gb = Number(getSetting(db, 'recycle_max_gb', 0)) || 0;
  return { maxAgeMs: days > 0 ? days * 86400e3 : 0, maxBytes: gb > 0 ? Math.round(gb * 1024 ** 3) : 0, days, gb };
}

async function keepRecycleLimit(reason) {
  const lim = recycleLimits();
  if (!lim.maxAgeMs && !lim.maxBytes) return { ok: true, removed: 0, skipped: 'no limit' };
  const r = await ops.trimTrash(lim);
  if (r.removed) pushLog(`recycle area kept within ${[lim.days ? `${lim.days} days` : '', lim.gb ? `${lim.gb} GB` : ''].filter(Boolean).join(' and ')} (${reason}): ${r.removed} deletion(s), ${humanBytes(r.bytes)} removed for good`);
  return r;
}

let recycleTimer = null;
let recycleSoon = null;
function startRecycleLimit() {
  keepRecycleLimit('start').catch((e) => pushLog(`recycle limit: ${e.message}`));
  recycleTimer = setInterval(() => keepRecycleLimit('every six hours').catch((e) => pushLog(`recycle limit: ${e.message}`)), 6 * 3600e3);
  recycleTimer.unref?.();
  // After an operation, a moment later: a delete may just have added to it.
  ops.on('op-done', () => {
    clearTimeout(recycleSoon);
    recycleSoon = setTimeout(() => keepRecycleLimit('after an operation').catch((e) => pushLog(`recycle limit: ${e.message}`)), 1500);
    recycleSoon.unref?.();
  });
}
function stopRecycleLimit() {
  clearInterval(recycleTimer);
  clearTimeout(recycleSoon);
}

route('GET', '/api/trash/limit', async () => {
  const lim = recycleLimits();
  return { days: lim.days, gb: lim.gb };
});

route('POST', '/api/trash/limit', async (q, req) => {
  const body = await readBody(req);
  const days = Number(body.days) || 0;
  const gb = Number(body.gb) || 0;
  if (days < 0 || days > 3650 || gb < 0 || gb > 100_000) throw Object.assign(new Error('days 0 to 3650, and gigabytes 0 to 100000; 0 is no limit'), { status: 400 });
  setSetting(db, 'recycle_max_days', days);
  setSetting(db, 'recycle_max_gb', gb);
  const r = await keepRecycleLimit('the limit was set');
  return { days, gb, applied: r };
});

// --- duplicate in place ------------------------------------------------------
// A copy beside each original, named "name (2).ext", then (3) and on: the
// first name that is free. Undone like a copy; nothing is ever replaced.
route('POST', '/api/duplicate', async (q, req) => {
  const body = await readBody(req);
  const sources = safeEntries(body.paths);
  if (!sources.length) throw Object.assign(new Error('nothing to duplicate'), { status: 400 });
  const reserved = new Map();
  const targets = [];
  for (const src of sources) {
    const st = await fsp.lstat(src);
    const dir = path.dirname(src);
    if (!reserved.has(dir)) reserved.set(dir, new Set());
    targets.push(safe(path.join(dir, freeCopyName(dir, path.basename(src), { isDir: st.isDirectory(), reserved: reserved.get(dir) }))));
  }
  const op = await ops.submit({ kind: 'duplicate', sources, dest: null, options: { targets } });
  return { accepted: true, op, targets: targets.map(rel) };
});

// --- dates and the read-only flag ---------------------------------------------
// Modified and accessed dates can be set; created cannot (Node has no call
// for it), and is shown only. Each change is an operation with undo.
const MIN_DATE = Date.UTC(1980, 0, 1); // what FAT and ZIP can hold
const MAX_DATE = Date.UTC(2107, 11, 31);
route('GET', '/api/attrs', async (q) => {
  const p = safeEntry(q.path);
  const st = await fsp.stat(p);
  return {
    path: rel(p),
    is_dir: st.isDirectory(),
    size: st.size,
    mtime: Math.round(st.mtimeMs),
    atime: Math.round(st.atimeMs),
    birthtime: Math.round(st.birthtimeMs) || null,
    readonly: !st.isDirectory() && (st.mode & 0o222) === 0,
  };
});
route('POST', '/api/attrs', async (q, req) => {
  const body = await readBody(req);
  const sources = safeEntries(body.paths);
  if (!sources.length) throw Object.assign(new Error('nothing chosen'), { status: 400 });
  const options = {};
  for (const k of ['mtime', 'atime']) {
    if (body[k] == null || body[k] === '') continue;
    const v = Number(body[k]);
    if (!Number.isFinite(v) || v < MIN_DATE || v > MAX_DATE) {
      throw Object.assign(new Error(`the ${k === 'mtime' ? 'modified' : 'accessed'} date must be between 1980 and 2107`), { status: 400 });
    }
    options[k] = Math.round(v);
  }
  if (typeof body.readonly === 'boolean') options.readonly = body.readonly;
  if (!Object.keys(options).length) throw Object.assign(new Error('nothing to change'), { status: 400 });
  const op = await ops.submit({ kind: 'attrs', sources, dest: null, options });
  return { accepted: true, op };
});

// --- what a file is, from its first bytes ------------------------------------
route('GET', '/api/filetype', async (q) => {
  const p = safe(q.path);
  const st = await fsp.stat(p);
  if (st.isDirectory()) return { id: 'folder', label: 'Folder', agrees: null };
  const buf = Buffer.alloc(Math.min(SNIFF_BYTES, st.size));
  if (buf.length) {
    const fh = await fsp.open(p, 'r');
    try {
      await fh.read(buf, 0, buf.length, 0);
    } finally {
      await fh.close();
    }
  }
  return detectType(buf, path.basename(p));
});

// --- bulk rename + redo ---------------------------------------------------------
route('POST', '/api/bulk-rename/preview', async (q, req) => {
  const body = await readBody(req);
  const paths = safeEntries(body.paths);
  const plan = planBulkRename(paths, body);
  return { plan: plan.map((p) => ({ from: rel(p.from), to: rel(p.to) })) };
});
route('POST', '/api/bulk-rename', async (q, req) => {
  const body = await readBody(req);
  const paths = safeEntries(body.paths);
  const out = await executeBulkRename(ops, paths, body);
  return { results: out.ops, plan: out.plan.map((p) => ({ from: rel(p.from), to: rel(p.to) })) };
});
route('POST', '/api/redo', async (q, req) => {
  const body = await readBody(req);
  const op = await ops.redo(Number(body.op_id));
  return { ok: true, op };
});

// --- organizing rules -------------------------------------------------------------
route('GET', '/api/rules', async () => {
  ensureRulesTables(db);
  return { rules: listRules(db) };
});
route('POST', '/api/rules', async (q, req) => {
  const body = await readBody(req);
  ensureRulesTables(db);
  const rule = createRule(db, { name: body.name, conditions: body.conditions || {}, action: body.action || {}, enabled: false });
  return { rule };
});
route('DELETE', '/api/rules/:id', async (q) => {
  ensureRulesTables(db);
  return deleteRule(db, Number(q.id));
});
route('POST', '/api/rules/:id/enabled', async (q, req) => {
  const body = await readBody(req);
  ensureRulesTables(db);
  return setRuleEnabled(db, Number(q.id), !!body.enabled);
});
route('POST', '/api/rules/dry-run', async (q, req) => {
  const body = await readBody(req);
  ensureRulesTables(db);
  const rule = getRule(db, Number(body.id));
  if (!rule) throw Object.assign(new Error('no such rule'), { status: 404 });
  // A rule's destDir is written the way the user writes paths — root-relative
  // — so it is resolved against the workspace root before the walk.
  if (rule.action?.destDir) rule.action = { ...rule.action, destDir: safe(rule.action.destDir) };
  const steps = await dryRunRule(db, rule, safe(body.folder || '/'));
  return { steps: steps.map((s) => ({ ...s, from: rel(s.from), to: s.to ? rel(s.to) : null })) };
});
route('POST', '/api/rules/apply', async (q, req) => {
  const body = await readBody(req);
  ensureRulesTables(db);
  const rule = getRule(db, Number(body.id));
  if (!rule) throw Object.assign(new Error('no such rule'), { status: 404 });
  if (rule.action?.destDir) rule.action = { ...rule.action, destDir: safe(rule.action.destDir) };
  const out = await applyRule(ops, rule, safe(body.folder || '/'));
  return { steps: (out.steps || []).map((s) => ({ ...s, from: rel(s.from), to: s.to ? rel(s.to) : null })), ops: out.ops };
});

// --- sessions, git status, folder sizes, disk usage -------------------------
route('GET', '/api/sessions', async () => ({ sessions: listSessions(db) }));
route('POST', '/api/sessions', async (q, req) => {
  const body = await readBody(req);
  return saveSession(db, body.name, body.state || {});
});
route('GET', '/api/sessions/:name', async (q) => {
  const s = getSession(db, q.name);
  if (!s) throw Object.assign(new Error('no such session'), { status: 404 });
  return s;
});
route('DELETE', '/api/sessions/:name', async (q) => deleteSession(db, q.name));

route('GET', '/api/git-status', async (q) => gitStatusForFolder(safe(q.path || '/')));
route('GET', '/api/folder-size', async (q) => folderSize(db, safe(q.path), { force: q.force === '1' }));
route('GET', '/api/disk-usage', async (q) => {
  const out = await diskUsage(safe(q.path || '/'));
  return { ...out, path: rel(out.path), children: out.children.map((c) => ({ ...c, path: rel(c.path) })) };
});

// --- address-bar commands + frecency -----------------------------------------
route('POST', '/api/address', async (q, req) => {
  const body = await readBody(req);
  const plan = await planAddress(String(body.text || ''), {
    root: ROOT,
    cwd: body.cwd ? safe(body.cwd) : ROOT,
    home: os.homedir(),
  });
  if (plan.kind === 'place') return { ...plan, path: rel(plan.path) };
  if (plan.kind === 'program') {
    if (getSetting(db, 'address_commands', true) === false) {
      return { ...plan, launched: false, note: 'address-bar commands are turned off in settings' };
    }
    const r = await launchProgram(plan);
    return { ...plan, launched: true, ...r };
  }
  return plan;
});

route('POST', '/api/frecency', async (q, req) => {
  const body = await readBody(req);
  recordPick(db, { item: body.item, query: body.query });
  return { ok: true };
});
route('GET', '/api/frecency', async (q) => ({ suggestions: suggestByFrecency(db, q.q || '') }));

// --- name index ---------------------------------------------------------------
route('GET', '/api/names', async (q) => ({
  hits: searchNames(db, q.q || '', { limit: Number(q.limit || 30) }).map((h) => ({ ...h, rel: rel(h.path) })),
}));
route('POST', '/api/names/rebuild', async (q, req) => {
  const body = await readBody(req);
  const roots = (body.roots || ['/']).map(safe);
  const w = new Worker(new URL('./workers/nameindex-worker.mjs', import.meta.url), {
    workerData: { dbFile: DB_FILE, roots },
  });
  const out = await new Promise((resolve, reject) => {
    w.once('message', resolve);
    w.once('error', reject);
  });
  await w.terminate();
  if (!out.ok) throw new Error(out.error || 'name index rebuild failed');
  return out;
});

// --- the Text Lab, the terminal, themes, the environment -------------------
// Slice 3. The engines are lib/textlab.mjs (pure transforms over a registry),
// lib/terminal.mjs (one command at a time, in a folder that cannot leave the
// root), lib/themes.mjs (a theme is a set of variables, read before it is
// trusted) and lib/env.mjs (the environment with secrets masked). These
// routes are all behind the same guard as every other: the terminal is the
// one that widens what the API can do, and docs/OPERATING.md says so.
route('GET', '/api/textlab', async () => ({ ops: textlabCatalog() }));

route('POST', '/api/textlab/run', async (q, req) => {
  const body = await readBody(req);
  const text = String(body.text ?? '');
  if (text.length > 1_000_000) throw Object.assign(new Error('the Text Lab works on at most 1 MB of text at a time'), { status: 413 });
  const r = runTextlabPipeline(text, Array.isArray(body.steps) ? body.steps.slice(0, 50) : []);
  if (!r.ok) throw Object.assign(new Error(`step ${r.step + 1}: ${r.error}`), { status: 400 });
  return { text: r.text, steps: r.steps };
});

route('POST', '/api/textlab/save', async (q, req) => {
  const body = await readBody(req);
  const parent = safe(body.dir || '/');
  const name = safeName(body.name);
  const target = path.join(parent, name);
  try {
    // 'wx': a name that is taken is refused, never written over. The Lab's
    // output is a new file, the way an image edit is in the previewer.
    await fsp.writeFile(target, String(body.text ?? ''), { flag: 'wx' });
  } catch (e) {
    if (e.code === 'EEXIST') throw Object.assign(new Error(`there is already a file called ${name} there`), { status: 409 });
    throw e;
  }
  return { ok: true, path: rel(target) };
});

route('GET', '/api/themes', async () => ({ vars: THEME_VARS, builtin: BUILTIN_THEMES, saved: savedThemes() }));

// --- saved themes, and theme files ---------------------------------------------
// Group 6 of the plan to replace OneCommander offline (themes.mjs).
const savedThemes = () => (Array.isArray(getSetting(db, 'saved_themes', [])) ? getSetting(db, 'saved_themes', []) : []);

route('GET', '/api/themes/saved', async () => ({ themes: savedThemes() }));

// A theme to keep: the text of a theme file (imported), or one made here.
route('POST', '/api/themes/saved', async (q, req) => {
  const body = await readBody(req);
  const text = body.text != null ? String(body.text) : themeFileText({ ...body.theme, vars: body.theme?.vars || {} });
  const r = parseThemeFile(text);
  if (!r.ok) throw Object.assign(new Error(r.error), { status: 400 });
  const next = [...savedThemes().filter((t) => t.name.toLowerCase() !== r.theme.name.toLowerCase()), r.theme].sort((a, b) => a.name.localeCompare(b.name));
  setSetting(db, 'saved_themes', next);
  return { theme: r.theme, themes: next };
});

route('DELETE', '/api/themes/saved/:name', async (q) => {
  const next = savedThemes().filter((t) => t.name !== q.name);
  setSetting(db, 'saved_themes', next);
  return { themes: next };
});

// Shared as a file: written into a folder under the root, as a new file.
route('POST', '/api/themes/export', async (q, req) => {
  const body = await readBody(req);
  const theme = savedThemes().find((t) => t.name === body.name);
  if (!theme) throw Object.assign(new Error('no saved theme by that name'), { status: 404 });
  const target = safe(path.join(safe(body.folder || '/'), themeFileName(theme.name)));
  if (fs.existsSync(target)) throw Object.assign(new Error(`${path.basename(target)} already exists in that folder`), { status: 409 });
  await fsp.writeFile(target, themeFileText(theme), { flag: 'wx' });
  return { path: rel(target) };
});



route('POST', '/api/themes/validate', async (q, req) => {
  const body = await readBody(req);
  const r = parseThemeCss(body.css ?? '');
  return { ok: r.ok, error: r.error, vars: r.vars, css: r.ok ? varsToCss(r.vars) : null };
});

route('GET', '/api/env', async () => ({ vars: maskEnv() }));

route('GET', '/api/term', async () => ({ cwd: rel(term.cwd), running: term.running }));

route('POST', '/api/term/run', async (q, req, res) => {
  const body = await readBody(req);
  // Streamed as lines of JSON — one per lump of output, then one that says
  // how the command ended — because a command's output is not a document
  // that can be waited for and sent whole.
  res.writeHead(200, { 'content-type': 'application/x-ndjson; charset=utf-8', 'cache-control': 'no-store' });
  const send = (obj) => res.write(JSON.stringify(obj) + '\n');
  try {
    const r = await term.exec(String(body.command ?? ''), (kind, text) => send({ t: kind, d: text }));
    send({ t: 'exit', code: r.code, cwd: rel(r.cwd) });
  } catch (e) {
    send({ t: 'error', d: String(e?.message || e) });
  }
  res.end();
  return STREAMED;
});

route('POST', '/api/term/kill', async () => ({ killed: term.kill() }));

// --- settings / utilities --------------------------------------------------
route('POST', '/api/settings', async (q, req) => {
  const body = await readBody(req);
  for (const [k, v] of Object.entries(body || {})) setSetting(db, k, v);
  return { ok: true };
});

route('POST', '/api/mkdir', async (q, req) => {
  const body = await readBody(req);
  const parent = safe(body.parent);
  // A name is one name. Joined as it came, `../..` would have made the folder
  // outside the root, past the check its parent had just passed.
  const name = String(body.name || 'New folder');
  if (name === '.' || name === '..' || /[\\/]/.test(name)) {
    throw Object.assign(new Error('a folder name cannot contain a slash'), { status: 400 });
  }
  const target = safe(path.join(parent, name));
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
  // Only the demo workspace is ever seeded. The seeder writes into the
  // repository's own workspace/ wherever ROOT points, so with SIFT_ROOT set it
  // used to spend two minutes making 100,000 files nobody had asked for.
  if (process.env.SIFT_ROOT) return;
  const marker = path.join(ROOT, 'Projects');
  if (fs.existsSync(marker)) return;
  const bulk = Number(process.env.SIFT_SEED_BULK ?? 100_000);
  console.log(`seeding workspace at ${ROOT} (first run)…`);
  const { seed } = await import('../tools/mkfixture.mjs');
  await seed({ bulk, verbose: true });
  console.log('workspace ready');
}

export async function startServer() {
  let ready = false;
  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://localhost');
    const started = performance.now();
    try {
      const refused = guard(req, url.pathname);
      if (refused) return json(res, refused.status, { error: refused.error });
      if (!ready) return json(res, 503, { error: 'Sift is still starting' });
      // The token (auth.mjs). The link Sift prints carries it once; it is
      // swapped for a cookie and taken out of the address. Without it the
      // page says how to get in, and the API answers nothing.
      const isPage = url.pathname === '/' || url.pathname === '/index.html';
      if (isPage && url.searchParams.has('token')) {
        if (sameToken(url.searchParams.get('token'), AUTH.token)) {
          res.writeHead(302, { location: '/', 'set-cookie': tokenCookie(AUTH.token, boundPort), 'cache-control': 'no-store', 'referrer-policy': 'no-referrer' });
          return res.end();
        }
        res.writeHead(401, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store', 'referrer-policy': 'no-referrer' });
        return res.end(signInPage({ wrong: true, tokenFile: AUTH.from }));
      }
      if (!hasToken(req, AUTH.token, boundPort)) {
        if (url.pathname.startsWith('/api/')) {
          return json(res, 401, { error: 'Sift answers only whoever started it: open the link it printed, or send its token in the X-Sift-Token header' });
        }
        if (isPage) {
          res.writeHead(401, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' });
          return res.end(signInPage({ tokenFile: AUTH.from }));
        }
      }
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
        try {
          matched.r.keys.forEach((k, i) => (q[k] = decodeURIComponent(matched.m[i + 1])));
        } catch {
          return json(res, 400, { error: 'malformed address' });
        }
        const out = await matched.r.handler(q, req, res);
        // Handlers that stream a body themselves (raw bytes) signal it by
        // returning the STREAMED sentinel — never write a JSON envelope on top.
        if (!res.writableEnded && !res.headersSent && out !== STREAMED) {
          json(res, 200, out ?? { ok: true });
        }
        return;
      }
      // Awaited, so that anything it throws lands in the catch below. Returned
      // un-awaited, a malformed address ("/%E0") rejected outside this try and
      // ended the process: any web page could stop Sift with one <img>.
      return await serveStatic(req, res, url);
    } catch (e) {
      const status = e.status || 500;
      if (status >= 500) console.error('[api]', req.method, url.pathname, e);
      if (!res.writableEnded && !res.headersSent) json(res, status, { error: String(e?.message || e) });
      else res.destroy();
    }
  });
  server.keepAliveTimeout = 65_000;
  // One Sift to a data folder: a second is refused before it touches anything.
  const releaseLock = takeLock(DATA, { port: PORT });
  process.once('exit', releaseLock);
  let boundPort = PORT;
  // The port is taken before anything is touched. A second Sift pointed at the
  // same data used to get as far as marking the first one's running operations
  // "interrupted by restart" before it found the port in use and died.
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(PORT, HOST, () => {
      server.off('error', reject);
      boundPort = server.address().port;
      // The lock says the port it is on, now that it is known.
      takeLock(DATA, { port: boundPort });
      resolve();
    });
  }).catch((e) => {
    releaseLock();
    throw e;
  });
  try {
    await ensureWorkspace();
    await ops.init();
    watcher.start();
    startTagSync();
    startScheduler();
    startRecycleLimit();
  } catch (e) {
    server.close();
    throw e;
  }
  ready = true;

  // A shutdown handle, so a caller that started the server (a test, a launcher)
  // can stop the worker pool and the watcher as well as the socket. Terminating
  // only the listener leaves the workers holding the event loop open, which shows
  // up as a test run that passes and then never exits.
  server.shutdown = async () => {
    term.kill();
    stopScheduler();
    stopRecycleLimit();
    try {
      watcher.stopAll();
    } catch {
      /* already stopped */
    }
    stopTagSync();
    await tagSync.running?.catch(() => {});
    await Promise.allSettled([scanPool.close(), searchPool.close()]);
    try {
      indexWorker?.terminate();
    } catch {
      /* never started */
    }
    await new Promise((resolve) => server.close(resolve));
    releaseLock();
  };
  server.token = AUTH.token;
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
  let p;
  try {
    p = decodeURIComponent(url.pathname);
  } catch {
    res.writeHead(400).end('malformed address');
    return;
  }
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
      const shown = HOST === '127.0.0.1' ? 'localhost' : HOST.includes(':') ? `[${HOST}]` : HOST;
      console.log(`Sift ${pkg.version} listening on http://${shown}:${s.address().port}`);
      console.log(`  open:  http://${shown}:${s.address().port}/?token=${AUTH.token}`);
      console.log(`         (the token is also in ${AUTH.from}; only someone who has it can use Sift)`);
      if (isExposed(HOST)) {
        console.log(`  HOST=${HOST}: other machines can reach this port. Only someone with the token can use the API.`);
        console.log('  It answers only to the names in SIFT_ALLOWED_HOSTS. See docs/OPERATING.md.');
      }
      console.log(`  root:  ${ROOT}`);
      console.log(`  data:  ${DATA}`);
      console.log(`  db:    ${DB_FILE}`);
      console.log(`  watch: ${JSON.stringify(watcher.status())}`);
      const shutdown = async () => {
        console.log('\nshutting down…');
        s.close();
        watcher.stopAll();
        stopTagSync();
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
      if (e?.code === 'EADDRINUSE') {
        console.error(`Port ${PORT} is in use on ${HOST}. Is Sift already running? Nothing was started or changed.`);
        console.error('Set PORT to use another port. Two Sifts on one data folder are not supported: docs/OPERATING.md.');
      } else if (e?.code === 'SIFT_LOCKED') {
        console.error(`${e.message[0].toUpperCase()}${e.message.slice(1)} Nothing was started or changed.`);
      } else {
        console.error('failed to start:', e);
      }
      process.exit(1);
    });
}

export { ops, db, scanPool, searchPool, scheduleTick, scriptRunner };
