// Metadata store: SQLite in WAL mode.
//
// Design notes (see docs/ARCHITECTURE.md):
//  * The *durable* metadata is tag assignments written to NTFS ADS (see ads.mjs);
//    this database is the fast, queryable projection of it.
//  * The keyword (FTS5) and vector tables are rebuildable caches. Nothing that
//    the user authored (tags, colors) is only in here.
//  * WAL mode + busy_timeout lets the indexer worker write while the UI thread
//    reads. Writers are serialised by SQLite, readers never block.
import { DatabaseSync } from 'node:sqlite';
import fs from 'node:fs';
import path from 'node:path';
import { encoderId } from './embed.mjs';
import { vecAvailable, loadVec } from './vecstore.mjs';

// The schema has a number, kept in the database itself (meta.schema_version),
// and openDb acts on it:
//
//   no number     a new database: the tables are made and it is given this one
//   the same      opened as it is
//   lower         each step in MIGRATIONS is run in order, every one inside a
//                 transaction with its new number, so a database is never left
//                 between two versions
//   higher        refused, untouched: it was written by a newer Sift, and this
//                 one does not know what its tables mean
//
// It has been 3 since 1.0.0 and no table here has changed shape, so there is
// no step yet: a database from any release opens under any other. The tables
// that 1.5.0 added (folder sizes, frecency, the name index, organizing rules)
// are made where they are first used and are not counted here.
//
// A change to a table above means: raise this number, and add the step that
// turns the old shape into the new one. docs/OPERATING.md says what a person
// upgrading or going back has to know.
export const SCHEMA_VERSION = 3;
export const EMBED_DIM = 384;

/**
 * MIGRATIONS[n] turns a database of version n-1 into version n.
 * @type {Record<number, (db: import('node:sqlite').DatabaseSync) => void>}
 */
export const MIGRATIONS = {};

/** A database this build will not open, and why. `code` says which. */
export class SchemaError extends Error {
  constructor(code, message, detail = {}) {
    super(message);
    this.name = 'SchemaError';
    this.code = code;
    Object.assign(this, detail);
  }
}

const SCHEMA = `
CREATE TABLE IF NOT EXISTS meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- Hierarchical tags: a tag is "Project/Client A/Urgent" as one first-class row,
-- materialised by parent_id so renames/moves are a single UPDATE.
CREATE TABLE IF NOT EXISTS tag (
  id        INTEGER PRIMARY KEY,
  name      TEXT NOT NULL,
  parent_id INTEGER REFERENCES tag(id) ON DELETE CASCADE,
  color     TEXT NOT NULL DEFAULT '#8b93ff',
  note      TEXT,
  created_at INTEGER NOT NULL,
  UNIQUE(parent_id, name)
);
CREATE INDEX IF NOT EXISTS tag_parent ON tag(parent_id);

-- path_key is the normalised (case-folded on win32) absolute path, so lookups
-- survive case differences and are cheap to index.
CREATE TABLE IF NOT EXISTS tag_assign (
  path_key  TEXT NOT NULL,
  tag_id    INTEGER NOT NULL REFERENCES tag(id) ON DELETE CASCADE,
  assigned_at INTEGER NOT NULL,
  portable  INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (path_key, tag_id)
);
CREATE INDEX IF NOT EXISTS tag_assign_tag ON tag_assign(tag_id);

-- Folder-path colours: a colour bound to a path prefix, inherited by every
-- descendant. depth lets the resolver pick the most specific match.
CREATE TABLE IF NOT EXISTS folder_color (
  id        INTEGER PRIMARY KEY,
  path_key  TEXT NOT NULL UNIQUE,
  color     TEXT NOT NULL,
  tint      INTEGER NOT NULL DEFAULT 12, -- row-background tint strength 0..40
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS file_index (
  id           INTEGER PRIMARY KEY,
  path_key     TEXT NOT NULL UNIQUE,
  path         TEXT NOT NULL,
  name         TEXT NOT NULL,
  ext          TEXT NOT NULL,
  size         INTEGER NOT NULL,
  mtime        INTEGER NOT NULL,
  chunks       INTEGER NOT NULL DEFAULT 0,
  chars        INTEGER NOT NULL DEFAULT 0,
  extractor    TEXT,
  status       TEXT NOT NULL DEFAULT 'ok',
  indexed_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS file_index_mtime ON file_index(mtime DESC);

-- External-content FTS5 table: the text lives in 'chunk', FTS holds the index.
-- rowid == chunk.id, which keeps delete/update a matter of one statement.
CREATE TABLE IF NOT EXISTS chunk (
  id       INTEGER PRIMARY KEY,
  file_id  INTEGER NOT NULL REFERENCES file_index(id) ON DELETE CASCADE,
  ord      INTEGER NOT NULL,
  heading  TEXT NOT NULL DEFAULT '',
  text     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS chunk_file ON chunk(file_id);

CREATE VIRTUAL TABLE IF NOT EXISTS chunk_fts USING fts5(
  heading, text,
  content='chunk', content_rowid='id',
  tokenize='porter unicode61 remove_diacritics 2'
);

-- Dense vectors: unit-normalised Float32, so cosine == dot product.
CREATE TABLE IF NOT EXISTS vec (
  chunk_id INTEGER PRIMARY KEY REFERENCES chunk(id) ON DELETE CASCADE,
  file_id  INTEGER NOT NULL,
  dim      INTEGER NOT NULL,
  data     BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS vec_file ON vec(file_id);

CREATE TABLE IF NOT EXISTS excluded (
  path_key  TEXT PRIMARY KEY,
  added_at  INTEGER NOT NULL
);

-- Every mutation of the file system goes through one of these rows.
CREATE TABLE IF NOT EXISTS op (
  id        INTEGER PRIMARY KEY,
  ts        INTEGER NOT NULL,
  kind      TEXT NOT NULL,        -- copy | move | rename | delete | mkdir | restore
  status    TEXT NOT NULL,        -- queued | running | done | failed | cancelled | undone
  source    TEXT,
  dest      TEXT,
  bytes     INTEGER NOT NULL DEFAULT 0,
  items     INTEGER NOT NULL DEFAULT 0,
  error     TEXT,
  detail    TEXT,
  undoable  INTEGER NOT NULL DEFAULT 1
);

-- Transactional undo: a stack of reversible steps, each with the fingerprints
-- needed to detect "the world changed since this happened".
CREATE TABLE IF NOT EXISTS undo_step (
  id        INTEGER PRIMARY KEY,
  op_id     INTEGER REFERENCES op(id) ON DELETE SET NULL,
  seq       INTEGER NOT NULL,
  kind      TEXT NOT NULL,
  payload   TEXT NOT NULL,       -- JSON
  guard     TEXT,                -- JSON: expected state before reversing
  status    TEXT NOT NULL DEFAULT 'pending', -- pending | applied | blocked | skipped
  blocked_reason TEXT,
  created_at INTEGER NOT NULL,
  applied_at INTEGER
);
CREATE INDEX IF NOT EXISTS undo_op ON undo_step(op_id, seq);

CREATE TABLE IF NOT EXISTS setting (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- Indexer bookkeeping, so a restart resumes instead of re-embedding everything.
CREATE TABLE IF NOT EXISTS index_queue (
  path_key TEXT PRIMARY KEY,
  added_at INTEGER NOT NULL,
  state    TEXT NOT NULL DEFAULT 'pending'
);
`;

/** Case-fold paths on case-insensitive file systems; keep them exact on POSIX. */
export function normKey(p) {
  const n = path.normalize(p);
  return process.platform === 'win32' ? n.toLowerCase() : n;
}

/** The version a database says it is, or null where it does not say. */
export function schemaVersionOf(db) {
  const has = db.prepare("SELECT 1 AS yes FROM sqlite_master WHERE type='table' AND name='meta'").get();
  if (!has) return null;
  const row = db.prepare("SELECT value FROM meta WHERE key='schema_version'").get();
  if (!row) return null;
  const n = Number(row.value);
  if (!Number.isInteger(n) || n < 1) {
    throw new SchemaError('SIFT_SCHEMA_UNREADABLE', `the database's schema version is ${JSON.stringify(row.value)}, which is not a version`, {
      found: row.value,
    });
  }
  return n;
}

/**
 * Bring a database up to `to`, one version at a time. Returns the versions it
 * passed through. Throws, changing nothing further, where a step is missing.
 */
export function migrate(db, { from, to = SCHEMA_VERSION, steps = MIGRATIONS } = {}) {
  const applied = [];
  for (let next = from + 1; next <= to; next++) {
    const step = steps[next];
    if (typeof step !== 'function') {
      throw new SchemaError(
        'SIFT_SCHEMA_GAP',
        `the database is at schema ${next - 1} and this Sift needs ${to}, but it has no step from ${next - 1} to ${next}`,
        { found: next - 1, wanted: to }
      );
    }
    db.exec('BEGIN IMMEDIATE');
    try {
      // Asked again now that the write lock is held: the indexer opens the same
      // file at the same moment, and one of the two gets here second.
      if (schemaVersionOf(db) >= next) {
        db.exec('COMMIT');
        continue;
      }
      step(db);
      db.prepare("UPDATE meta SET value=? WHERE key='schema_version'").run(String(next));
      db.exec('COMMIT');
    } catch (e) {
      db.exec('ROLLBACK');
      throw e;
    }
    applied.push(next);
  }
  return applied;
}

/**
 * Open the database, making or migrating its tables. See SCHEMA_VERSION for
 * what happens to a database of each age. `version` and `steps` are for tests.
 */
export function openDb(file, { version = SCHEMA_VERSION, steps = MIGRATIONS } = {}) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  // Extensions are allowed only when sqlite-vec is installed, and only until it
  // is loaded: loadVec closes the door behind it.
  const withVec = vecAvailable();
  const db = new DatabaseSync(file, withVec ? { allowExtension: true } : {});
  try {
    if (withVec) loadVec(db);
    db.exec('PRAGMA busy_timeout = 8000');
    // Asked before anything is written: a database from a newer Sift is left
    // exactly as it was found. Releases up to 1.6.0 did not ask. They wrote
    // their own number over whatever was there.
    const found = schemaVersionOf(db);
    if (found != null && found > version) {
      throw new SchemaError(
        'SIFT_SCHEMA_NEWER',
        `${file} was written by a newer Sift (schema ${found}); this one knows schema ${version}. ` +
          'It has not been changed. Use the newer Sift, or point SIFT_DATA at another folder.',
        { found, wanted: version }
      );
    }
    db.exec('PRAGMA journal_mode = WAL');
    db.exec('PRAGMA synchronous = NORMAL');
    db.exec('PRAGMA foreign_keys = ON');
    db.exec('PRAGMA temp_store = MEMORY');
    db.exec('PRAGMA cache_size = -32000'); // 32 MB, keeps us inside the memory budget
    db.exec(SCHEMA);
    if (found == null) {
      db.prepare("INSERT OR REPLACE INTO meta(key,value) VALUES('schema_version',?)").run(String(version));
      db.prepare("INSERT OR IGNORE INTO meta(key,value) VALUES('created_at',?)").run(String(Date.now()));
    } else if (found < version) {
      migrate(db, { from: found, to: version, steps });
    }
    // The stored vectors belong to one encoder. An index opened under a
    // different one is emptied and rebuilt from source — vectors from two
    // encoders are not comparable, and mixing them would be quiet corruption.
    // The index is a cache, so the rebuild costs time, not data.
    const wantEncoder = encoderId();
    const ev = db.prepare("SELECT value FROM meta WHERE key='encoder_id'").get();
    if (!ev) {
      db.prepare("INSERT INTO meta(key,value) VALUES('encoder_id',?)").run(wantEncoder);
    } else if (ev.value !== wantEncoder) {
      db.exec('DELETE FROM chunk_fts');
      db.exec('DELETE FROM vec');
      db.exec('DELETE FROM chunk');
      db.exec('DELETE FROM file_index');
      db.prepare("UPDATE meta SET value=? WHERE key='encoder_id'").run(wantEncoder);
    }
    return db;
  } catch (e) {
    try {
      db.close();
    } catch {
      /* it was never usable */
    }
    throw e;
  }
}

/** Insert-or-get a tag by its slash-separated path, creating ancestors. */
export function ensureTag(db, tagPath, { color, note } = {}) {
  const parts = String(tagPath).split('/').map((s) => s.trim()).filter(Boolean);
  if (!parts.length) throw new Error('tag path is empty');
  let parent = null;
  let id = null;
  const now = Date.now();
  const find = db.prepare('SELECT id FROM tag WHERE parent_id IS ? AND name = ?');
  const insert = db.prepare('INSERT INTO tag(name,parent_id,color,note,created_at) VALUES(?,?,?,?,?)');
  for (const part of parts) {
    const row = find.get(parent, part);
    if (row) {
      id = row.id;
      parent = id;
      continue;
    }
    const res = insert.run(part, parent, color || '#8b93ff', note ?? null, now);
    id = Number(res.lastInsertRowid);
    parent = id;
  }
  return id;
}

export function tagPathOf(db, tagId) {
  const parts = [];
  const stmt = db.prepare('SELECT id, name, parent_id FROM tag WHERE id = ?');
  let row = stmt.get(tagId);
  let guard = 0;
  while (row && guard++ < 64) {
    parts.unshift(row.name);
    row = row.parent_id == null ? null : stmt.get(row.parent_id);
  }
  return parts.join('/');
}

const TAG_COLLATOR = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

export function allTags(db) {
  const rows = db.prepare('SELECT * FROM tag ORDER BY name').all();
  const byId = new Map(rows.map((r) => [r.id, { ...r, path: null, children: [] }]));
  for (const t of byId.values()) {
    if (t.parent_id != null && byId.has(t.parent_id)) byId.get(t.parent_id).children.push(t.id);
  }
  const withPath = (t, seen = new Set()) => {
    if (t.path != null) return t.path;
    if (seen.has(t.id)) return t.name; // defensive: never recurse on a cycle
    seen.add(t.id);
    const parent = t.parent_id != null ? byId.get(t.parent_id) : null;
    t.path = parent ? `${withPath(parent, seen)}/${t.name}` : t.name;
    return t.path;
  };
  const out = [];
  for (const t of byId.values()) {
    out.push({
      id: t.id,
      name: t.name,
      parent_id: t.parent_id,
      path: withPath(t),
      color: t.color,
      note: t.note,
      children: t.children,
    });
  }
  return out.sort((a, b) => TAG_COLLATOR.compare(a.path, b.path));
}

/**
 * Most-specific folder colour for a path: walks up the path looking for a
 * folder_color row. This is the "set a colour on a path, every subfolder
 * inherits it" behaviour the community asks for.
 */
export function folderColorFor(db, absPath) {
  let p = normKey(absPath);
  const stmt = db.prepare('SELECT * FROM folder_color WHERE path_key = ?');
  for (let depth = 0; depth < 64; depth++) {
    const row = stmt.get(p);
    if (row) return { ...row, matched_path: p };
    const parent = path.dirname(p);
    if (parent === p) break;
    p = parent;
  }
  return null;
}

export function tagsForPath(db, absPath) {
  const key = normKey(absPath);
  return db
    .prepare(
      `SELECT t.id, t.name, t.parent_id, t.color, a.portable, a.assigned_at
         FROM tag_assign a JOIN tag t ON t.id = a.tag_id
        WHERE a.path_key = ?`
    )
    .all(key);
}

export function setSetting(db, key, value) {
  db.prepare(
    'INSERT INTO setting(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value'
  ).run(key, JSON.stringify(value));
}

export function getSetting(db, key, fallback = null) {
  const row = db.prepare('SELECT value FROM setting WHERE key=?').get(key);
  if (!row) return fallback;
  try {
    return JSON.parse(row.value);
  } catch {
    return fallback;
  }
}

export function dbStats(db) {
  const one = (sql, ...args) => {
    try {
      return db.prepare(sql).get(...args);
    } catch {
      return null;
    }
  };
  return {
    files: one('SELECT COUNT(*) n FROM file_index')?.n ?? 0,
    chunks: one('SELECT COUNT(*) n FROM chunk')?.n ?? 0,
    vectors: one('SELECT COUNT(*) n FROM vec')?.n ?? 0,
    tags: one('SELECT COUNT(*) n FROM tag')?.n ?? 0,
    assignments: one('SELECT COUNT(*) n FROM tag_assign')?.n ?? 0,
    folder_colors: one('SELECT COUNT(*) n FROM folder_color')?.n ?? 0,
    ops: one('SELECT COUNT(*) n FROM op')?.n ?? 0,
    chars: one('SELECT COALESCE(SUM(chars),0) n FROM file_index')?.n ?? 0,
  };
}
