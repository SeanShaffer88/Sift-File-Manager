// Navigation history, pinned paths, the name filter, and search scope.
//
// Slice 1 of the staged feature batch (navigation + filter + scope). Each
// piece here is an operation the page calls, not logic in a click handler:
//
//  * Visits are one table, recorded when a folder is opened. The address-bar
//    dropdown ranks them the way the palette ranks picks — a count discounted
//    by age (frecency.mjs) — and keeps the last-visit time, because the
//    dropdown shows *when* as well as *how often*.
//  * Pins are one setting, an ordered list of paths, so they ride the same
//    store as every other setting and survive with the database.
//  * The name filter compiles a query once into a test function. A regular
//    expression that does not parse is a result, not an exception: the
//    caller shows the error and the list stays exactly as it was.
//  * Scope is one decision shared by the name filter and content search, so
//    the two can never disagree about what "this folder" means.
import path from 'node:path';
import { normKey, getSetting, setSetting } from './db.mjs';
import { frecencyScore } from './frecency.mjs';

// ------------------------------------------------------------------- visits
export function ensureVisitTables(db) {
  db.exec(`
    CREATE TABLE IF NOT EXISTS visit_history (
      path_key TEXT PRIMARY KEY,
      path     TEXT NOT NULL,
      visits   INTEGER NOT NULL DEFAULT 0,
      last_ts  INTEGER NOT NULL
    );
  `);
}

/** Record that a folder was opened. Re-opening the same folder counts again. */
export function recordVisit(db, absPath, { ts = Date.now() } = {}) {
  ensureVisitTables(db);
  const p = String(absPath || '');
  if (!p) return null;
  db.prepare(
    `INSERT INTO visit_history(path_key,path,visits,last_ts) VALUES(?,?,1,?)
     ON CONFLICT(path_key) DO UPDATE SET visits=visits+1, last_ts=excluded.last_ts, path=excluded.path`
  ).run(normKey(p), p, ts);
  return visitFor(db, p);
}

export function visitFor(db, absPath) {
  ensureVisitTables(db);
  const row = db
    .prepare('SELECT path,visits,last_ts FROM visit_history WHERE path_key=?')
    .get(normKey(String(absPath || '')));
  return row ? { path: row.path, visits: row.visits, last_ts: row.last_ts } : null;
}

/**
 * Recently visited folders, best first by frecency (visits discounted by
 * age), with the last-visit time kept for display. `exclude` drops one path
 * (usually the folder already open).
 */
export function recentVisits(db, { limit = 10, now = Date.now(), exclude = null } = {}) {
  ensureVisitTables(db);
  const ex = exclude ? normKey(exclude) : null;
  return db
    .prepare('SELECT path,visits,last_ts FROM visit_history')
    .all()
    .filter((r) => normKey(r.path) !== ex)
    .map((r) => ({ path: r.path, visits: r.visits, last_ts: r.last_ts, score: frecencyScore(r.visits, r.last_ts, now) }))
    .sort((a, b) => b.score - a.score || b.last_ts - a.last_ts)
    .slice(0, Math.max(0, limit));
}

// --------------------------------------------------------------------- pins
const PINS_KEY = 'pinned_paths';

/** Pinned paths, in the order they were pinned. Bad rows are dropped, not fatal. */
export function listPins(db) {
  const raw = getSetting(db, PINS_KEY, []);
  if (!Array.isArray(raw)) return [];
  const seen = new Set();
  const out = [];
  for (const p of raw) {
    if (typeof p !== 'string' || !p) continue;
    const k = normKey(p);
    if (seen.has(k)) continue;
    seen.add(k);
    out.push(p);
  }
  return out;
}

export function isPinned(db, absPath) {
  const k = normKey(String(absPath || ''));
  return listPins(db).some((p) => normKey(p) === k);
}

/** Pin or unpin a path. Returns the full pin list after the change. */
export function setPin(db, absPath, pinned) {
  const p = String(absPath || '');
  if (!p) throw new Error('a pin needs a path');
  const pins = listPins(db);
  const k = normKey(p);
  const has = pins.some((x) => normKey(x) === k);
  let next = pins;
  if (pinned && !has) next = [...pins, p];
  if (!pinned && has) next = pins.filter((x) => normKey(x) !== k);
  if (next !== pins) setSetting(db, PINS_KEY, next);
  return next;
}

// -------------------------------------------------------------- name filter
/**
 * Patterns the filter's quick-insert menu offers. Each is a fragment meant to
 * be inserted at the cursor, not a whole query.
 */
export const REGEX_SNIPPETS = [
  { label: 'Digits', pattern: '\\d+', hint: 'one or more digits' },
  { label: 'File extension', pattern: '\\.ext$', hint: 'ends in .ext — replace ext' },
  { label: 'Starts with', pattern: '^', hint: 'anchor: the name starts here' },
  { label: 'Ends with', pattern: '$', hint: 'anchor: the name ends here' },
  { label: 'Any characters', pattern: '.*', hint: 'any run of characters' },
  { label: 'Word character run', pattern: '\\w+', hint: 'letters, digits, underscore' },
  { label: 'Year (20xx)', pattern: '20\\d\\d', hint: 'a four-digit year from 2000 on' },
  { label: 'Either / or', pattern: '(a|b)', hint: 'a or b — replace a and b' },
];

/**
 * Compile a name-filter query into a test function.
 *
 * Modes: 'plain' (substring; case-insensitive unless caseSensitive) and
 * 'regex'. A regex that does not parse returns { ok:false, error } and a
 * test that matches everything — the caller shows the error and the list on
 * screen is left alone, never cleared by a half-typed pattern.
 */
export function compileNameFilter(query, { mode = 'plain', caseSensitive = false } = {}) {
  const q = String(query ?? '');
  if (!q) return { ok: true, mode, error: null, test: () => true };
  if (mode === 'regex') {
    try {
      const re = new RegExp(q, caseSensitive ? '' : 'i');
      return { ok: true, mode, error: null, test: (name) => re.test(String(name)) };
    } catch (e) {
      return { ok: false, mode, error: e.message, test: () => true };
    }
  }
  const needle = caseSensitive ? q : q.toLowerCase();
  return {
    ok: true,
    mode: 'plain',
    error: null,
    test: caseSensitive
      ? (name) => String(name).includes(needle)
      : (name) => String(name).toLowerCase().includes(needle),
  };
}

/** Names from `names` that pass the compiled filter, in input order. */
export function filterNames(names, query, opts = {}) {
  const compiled = compileNameFilter(query, opts);
  return { ...compiled, matches: (names || []).filter((n) => compiled.test(n)) };
}

// -------------------------------------------------------------------- scope
/**
 * The three scopes, shared by the name filter and content search:
 *   folder     — the open folder only, not below it
 *   subfolders — the open folder and everything under it
 *   root       — the whole managed root ("system-wide" in the UI's words is
 *                this: every folder Sift manages and its index covers. It is
 *                NOT the whole disk; folders outside the root are not Sift's
 *                to search.)
 */
export const SCOPES = ['folder', 'subfolders', 'root'];

export function isScope(s) {
  return SCOPES.includes(s);
}

/**
 * Resolve a scope into what each engine needs:
 *   rootFolder — the subtree the content search restricts to (null = root)
 *   directOnly — content search keeps only files directly in rootFolder
 *   under      — absolute path a name-index entry must sit under (null = root)
 *   direct     — name-index entries must be direct children of `under`
 * Unknown scopes fall back to 'subfolders', the historic Ctrl+F behaviour.
 */
export function resolveScope(scope, { folder, root } = {}) {
  const s = isScope(scope) ? scope : 'subfolders';
  if (s === 'root' || !folder) {
    return { scope: 'root', rootFolder: null, directOnly: false, under: root || null, direct: false };
  }
  if (s === 'folder') {
    return { scope: s, rootFolder: folder, directOnly: true, under: folder, direct: true };
  }
  return { scope: s, rootFolder: folder, directOnly: false, under: folder, direct: false };
}

/**
 * Name-index rows inside a resolved scope. Rows are { path, name, is_dir }
 * as searchNames returns them; parentage is derived from the path, so this
 * works on any candidate set without another query.
 */
export function namesInScope(rows, resolved) {
  if (!resolved || !resolved.under) return [...(rows || [])];
  const under = normKey(resolved.under);
  const prefix = under.endsWith(path.sep) ? under : under + path.sep;
  return (rows || []).filter((r) => {
    const key = normKey(r.path);
    if (resolved.direct) return normKey(path.dirname(r.path)) === under;
    return key === under || key.startsWith(prefix);
  });
}
