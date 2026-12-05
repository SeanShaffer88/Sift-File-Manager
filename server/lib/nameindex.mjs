// Name index: a fast, rebuildable filename lookup.
//
// Design notes:
//  * Each distinct file/dir name is stored ONCE in name_dict; name_entry rows
//    reference it, so a name repeated across many folders costs one string.
//  * path_key is the normalised absolute path (see normKey in db.mjs), so
//    lookups survive case differences on case-insensitive file systems.
//  * This is a cache over the file system: it can always be rebuilt by
//    walking the roots, and updateNameIndex keeps it fresh incrementally.
import fs from 'node:fs';
import path from 'node:path';
import { normKey } from './db.mjs';

const SCHEMA = `
CREATE TABLE IF NOT EXISTS name_dict (
  id         INTEGER PRIMARY KEY,
  name       TEXT NOT NULL UNIQUE,
  name_lower TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS name_dict_lower ON name_dict(name_lower);

CREATE TABLE IF NOT EXISTS name_entry (
  path_key TEXT PRIMARY KEY,
  name_id  INTEGER NOT NULL REFERENCES name_dict(id) ON DELETE CASCADE,
  path     TEXT NOT NULL,
  parent   TEXT NOT NULL,
  is_dir   INTEGER NOT NULL DEFAULT 0,
  mtime    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS name_entry_name ON name_entry(name_id);
CREATE INDEX IF NOT EXISTS name_entry_parent ON name_entry(parent);

-- Names and paths in a trigram full-text index: any three letters of a name
-- or a folder find it, in any case, ranked by BM25. Kept in step with
-- name_entry by these triggers, whatever writes it.
CREATE VIRTUAL TABLE IF NOT EXISTS name_fts USING fts5(name, path, tokenize='trigram');
CREATE TRIGGER IF NOT EXISTS name_fts_ai AFTER INSERT ON name_entry BEGIN
  INSERT INTO name_fts(rowid, name, path) VALUES (new.rowid, (SELECT name FROM name_dict WHERE id = new.name_id), new.path);
END;
CREATE TRIGGER IF NOT EXISTS name_fts_ad AFTER DELETE ON name_entry BEGIN
  DELETE FROM name_fts WHERE rowid = old.rowid;
END;
CREATE TRIGGER IF NOT EXISTS name_fts_au AFTER UPDATE ON name_entry BEGIN
  DELETE FROM name_fts WHERE rowid = old.rowid;
  INSERT INTO name_fts(rowid, name, path) VALUES (new.rowid, (SELECT name FROM name_dict WHERE id = new.name_id), new.path);
END;
`;

export function ensureNameIndexTables(db) {
  db.exec(SCHEMA);
  // An index made before the trigram table existed is filled once from it.
  const fts = db.prepare('SELECT COUNT(*) n FROM name_fts').get().n;
  if (!fts) {
    const rows = db.prepare('SELECT COUNT(*) n FROM name_entry').get().n;
    if (rows) db.exec('INSERT INTO name_fts(rowid, name, path) SELECT e.rowid, d.name, e.path FROM name_entry e JOIN name_dict d ON d.id = e.name_id');
  }
  return db;
}

/** Text for an FTS5 MATCH: each term a quoted phrase, so nothing in it is syntax. */
export function ftsPhrase(text) {
  return `"${String(text).replace(/"/g, '""')}"`;
}

/**
 * Files and folders whose name or path holds any of `terms` (three
 * characters or more each, as trigrams need), best first: a match in the
 * name counts five times one in the path. [{ path, path_key, name, is_dir, score }]
 */
export function matchNamesAndPaths(db, terms, { limit = 200 } = {}) {
  ensureNameIndexTables(db);
  const usable = [...new Set(terms.map((t) => String(t).trim()).filter((t) => t.length >= 3))];
  if (!usable.length) return [];
  return db
    .prepare(
      `SELECT e.path AS path, e.path_key AS path_key, f.name AS name, e.is_dir AS is_dir, bm25(name_fts, 5.0, 1.0) AS score
         FROM name_fts f JOIN name_entry e ON e.rowid = f.rowid
        WHERE name_fts MATCH ?
        ORDER BY score
        LIMIT ?`
    )
    .all(usable.map(ftsPhrase).join(' OR '), Math.max(1, Math.min(2000, limit | 0)))
    .map((r) => ({ path: r.path, path_key: r.path_key, name: r.name, is_dir: Boolean(r.is_dir), score: r.score }));
}

function dictId(db, cache, name) {
  let id = cache.get(name);
  if (id != null) return id;
  db.prepare('INSERT OR IGNORE INTO name_dict(name, name_lower) VALUES(?,?)')
    .run(name, name.toLowerCase());
  const row = db.prepare('SELECT id FROM name_dict WHERE name = ?').get(name);
  id = Number(row.id);
  cache.set(name, id);
  return id;
}

function upsertEntry(db, cache, absPath, stat) {
  const name = path.basename(absPath);
  if (!name) return false;
  const nameId = dictId(db, cache, name);
  db.prepare(
    `INSERT INTO name_entry(path_key, name_id, path, parent, is_dir, mtime)
     VALUES(?,?,?,?,?,?)
     ON CONFLICT(path_key) DO UPDATE SET
       name_id=excluded.name_id, path=excluded.path,
       parent=excluded.parent, is_dir=excluded.is_dir, mtime=excluded.mtime`
  ).run(
    normKey(absPath),
    nameId,
    absPath,
    path.dirname(absPath),
    stat.isDirectory() ? 1 : 0,
    Math.trunc(stat.mtimeMs || 0)
  );
  return true;
}

function walk(root, visit) {
  let stat;
  try {
    stat = fs.statSync(root);
  } catch {
    return; // unreadable / vanished: skip
  }
  visit(root, stat);
  if (!stat.isDirectory()) return;
  let entries;
  try {
    entries = fs.readdirSync(root, { withFileTypes: true });
  } catch {
    return; // unreadable directory: skip its children
  }
  for (const ent of entries) {
    const full = path.join(root, ent.name);
    if (ent.isSymbolicLink()) {
      // Record the link itself, but never follow it (cycle safety).
      try {
        visit(full, fs.lstatSync(full));
      } catch {
        /* vanished */
      }
      continue;
    }
    if (ent.isDirectory()) {
      walk(full, visit);
    } else {
      try {
        visit(full, fs.statSync(full));
      } catch {
        /* unreadable / vanished: skip */
      }
    }
  }
}

export function rebuildNameIndex(db, roots) {
  ensureNameIndexTables(db);
  const list = (Array.isArray(roots) ? roots : [roots]).filter(Boolean);
  let entries = 0;
  let dirs = 0;
  let files = 0;
  const cache = new Map();
  db.exec('BEGIN');
  try {
    db.exec('DELETE FROM name_entry');
    db.exec('DELETE FROM name_dict');
    for (const root of list) {
      walk(path.resolve(String(root)), (absPath, stat) => {
        if (upsertEntry(db, cache, absPath, stat)) {
          entries++;
          if (stat.isDirectory()) dirs++;
          else files++;
        }
      });
    }
    db.exec('COMMIT');
  } catch (err) {
    try { db.exec('ROLLBACK'); } catch { /* noop */ }
    throw err;
  }
  const distinct = db.prepare('SELECT COUNT(*) n FROM name_dict').get().n;
  return { entries, names: distinct, distinctNames: distinct, files, dirs };
}

export function updateNameIndex(db, changedPaths) {
  ensureNameIndexTables(db);
  const list = (Array.isArray(changedPaths) ? changedPaths : [changedPaths]).filter(Boolean);
  let added = 0;
  let removed = 0;
  const cache = new Map();
  const del = db.prepare('DELETE FROM name_entry WHERE path_key = ?');
  const delChildren = db.prepare(
    "DELETE FROM name_entry WHERE substr(path_key, 1, length(?) + 1) = ? || ?"
  );
  db.exec('BEGIN');
  try {
    for (const p of list) {
      const absPath = path.resolve(String(p));
      const key = normKey(absPath);
      const before = db.prepare('SELECT COUNT(*) n FROM name_entry WHERE path_key = ?').get(key).n;
      del.run(key);
      // If a directory went away (or was replaced), its children are stale too.
      delChildren.run(key, key, path.sep);
      if (before) removed++;
      let stat = null;
      try {
        stat = fs.statSync(absPath);
      } catch {
        stat = null; // deleted / unreadable: the stale row removal is the update
      }
      if (stat && upsertEntry(db, cache, absPath, stat)) added++;
    }
    // Prune dictionary rows no entry references any more.
    db.exec('DELETE FROM name_dict WHERE id NOT IN (SELECT name_id FROM name_entry)');
    db.exec('COMMIT');
  } catch (err) {
    try { db.exec('ROLLBACK'); } catch { /* noop */ }
    throw err;
  }
  return { added, removed, updated: list.length };
}

function escapeLike(s) {
  return s.replace(/[\\%_]/g, (c) => `\\${c}`);
}

/**
 * Candidate rows at or under a folder, for the scoped name filter (nav.mjs
 * decides direct vs recursive and applies the pattern). `under` null means
 * the whole index. Bounded: a filter keystroke must never pull a million
 * rows out of the index; the caller says when the cap was hit.
 */
export function rowsUnder(db, under, { limit = 5000 } = {}) {
  ensureNameIndexTables(db);
  const lim = Math.max(1, Math.min(20000, Math.trunc(limit) || 5000));
  const sql = `SELECT e.path AS path, d.name AS name, e.is_dir AS is_dir
     FROM name_dict d JOIN name_entry e ON e.name_id = d.id`;
  const rows = under
    ? db
        .prepare(`${sql} WHERE e.path_key = ? OR e.path_key LIKE ? ESCAPE '\\' ORDER BY e.path LIMIT ?`)
        // The separator is escaped too: on Windows it is a backslash, the
        // LIKE escape character, and unescaped it swallowed the '%'.
        .all(normKey(under), `${escapeLike(normKey(under) + path.sep)}%`, lim)
    : db.prepare(`${sql} ORDER BY e.path LIMIT ?`).all(lim);
  return {
    rows: rows.map((r) => ({ path: r.path, name: r.name, is_dir: Boolean(r.is_dir) })),
    capped: rows.length >= lim,
  };
}

export function searchNames(db, query, { limit = 50 } = {}) {
  ensureNameIndexTables(db);
  const q = String(query ?? '').trim().toLowerCase();
  if (!q) return [];
  const lim = Math.max(1, Math.min(1000, Math.trunc(limit) || 50));
  // Three characters or more: the trigram index, in the name only, best
  // first, a name that starts with them before one that holds them.
  if (q.length >= 3) {
    const rows = db
      .prepare(
        `SELECT e.path AS path, f.name AS name, e.is_dir AS is_dir
           FROM name_fts f JOIN name_entry e ON e.rowid = f.rowid
          WHERE name_fts MATCH ?
          ORDER BY CASE WHEN lower(f.name) LIKE ? ESCAPE '\\' THEN 0 ELSE 1 END, bm25(name_fts), length(f.name), e.path
          LIMIT ?`
      )
      .all(`name : ${ftsPhrase(q)}`, `${escapeLike(q)}%`, lim);
    return rows.map((r) => ({ path: r.path, name: r.name, is_dir: Boolean(r.is_dir) }));
  }
  const rows = db
    .prepare(
      `SELECT e.path AS path, d.name AS name, e.is_dir AS is_dir
         FROM name_dict d
         JOIN name_entry e ON e.name_id = d.id
        WHERE d.name_lower LIKE ? ESCAPE '\\'
        ORDER BY
          CASE WHEN d.name_lower LIKE ? ESCAPE '\\' THEN 0 ELSE 1 END,
          length(d.name_lower),
          d.name_lower,
          e.path
        LIMIT ?`
    )
    .all(`%${escapeLike(q)}%`, `${escapeLike(q)}%`, lim);
  return rows.map((r) => ({ path: r.path, name: r.name, is_dir: Boolean(r.is_dir) }));
}
