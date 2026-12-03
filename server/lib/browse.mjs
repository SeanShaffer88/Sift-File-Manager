// Browsing extras: named sessions, Git status, folder sizes, disk usage.
//
// Each of these is an operation the UI calls, not logic in a click handler:
// sessions are rows in the settings table, folder sizes are measured by a
// walk and cached with the folder's mtime so a changed folder is re-measured,
// and Git status is one `git status --porcelain` run per repository, cached
// briefly because the list asks for it on every render.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { normKey, setSetting, getSetting } from './db.mjs';

// ----------------------------------------------------------------- sessions
const SESSION_PREFIX = 'session:';

export function saveSession(db, name, state) {
  const clean = String(name || '').trim();
  if (!clean) throw new Error('a session needs a name');
  setSetting(db, SESSION_PREFIX + clean, { ...state, name: clean, saved_at: Date.now() });
  return { name: clean, saved_at: Date.now() };
}

export function getSession(db, name) {
  return getSetting(db, SESSION_PREFIX + String(name || '').trim(), null);
}

export function listSessions(db) {
  const rows = db.prepare("SELECT key,value FROM setting WHERE key LIKE 'session:%'").all();
  return rows
    .map((r) => {
      try {
        const v = JSON.parse(r.value);
        return { name: v.name, saved_at: v.saved_at, tabs: Array.isArray(v.tabs) ? v.tabs.length : 0 };
      } catch {
        return null;
      }
    })
    .filter(Boolean)
    .sort((a, b) => b.saved_at - a.saved_at);
}

export function deleteSession(db, name) {
  db.prepare('DELETE FROM setting WHERE key=?').run(SESSION_PREFIX + String(name || '').trim());
  return { ok: true };
}

// --------------------------------------------------------------- git status
const gitCache = new Map(); // repoRoot -> { at, statuses: Map(relPath, code) }
const GIT_TTL_MS = 5000;

function runGit(args, cwd) {
  return new Promise((resolve, reject) => {
    execFile('git', args, { cwd, timeout: 15000, maxBuffer: 8 * 1024 * 1024 }, (err, stdout) => {
      if (err) reject(err);
      else resolve(stdout);
    });
  });
}

/** Parse `git status --porcelain` output into a Map of path -> two-letter code. */
export function parsePorcelain(text) {
  const out = new Map();
  for (const line of String(text).split('\n')) {
    if (line.length < 4) continue;
    const code = line.slice(0, 2);
    let p = line.slice(3);
    if (p.includes(' -> ')) p = p.split(' -> ')[1];
    out.set(p.replace(/^"|"$/g, ''), code);
  }
  return out;
}

/**
 * Git status for the entries of a folder: {} when the folder is not inside a
 * repository (the common case, and not an error). A folder counts as dirty
 * when any changed path sits under it. Cached per repository for a few
 * seconds; `git` runs as a child process, never on the request thread's
 * critical path beyond awaiting it.
 */
export async function gitStatusForFolder(absDir, { ttlMs = GIT_TTL_MS, now = Date.now(), git = runGit } = {}) {
  // Git says where the folder sits in the repository (--show-prefix), rather
  // than Sift working it out from two spellings of one path. Those differ on
  // Windows when the folder is reached by a short name (SEANSH~1), a junction
  // or a subst drive, and then nothing in the folder ever matched a status.
  let repoRoot;
  let prefix;
  try {
    const lines = (await git(['rev-parse', '--show-toplevel', '--show-prefix'], absDir)).split(/\r?\n/);
    repoRoot = lines[0].trim();
    prefix = (lines[1] || '').trim();
  } catch {
    return { repo: null, entries: {} };
  }
  if (!repoRoot) return { repo: null, entries: {} };
  let hit = gitCache.get(repoRoot);
  if (!hit || now - hit.at > ttlMs) {
    const text = await git(['status', '--porcelain', '--untracked-files=normal'], repoRoot);
    hit = { at: now, statuses: parsePorcelain(text) };
    gitCache.set(repoRoot, hit);
  }
  const entries = {};
  let names = [];
  try {
    names = await fsp.readdir(absDir);
  } catch { /* an unreadable folder simply has no statuses */ }
  for (const name of names) {
    const relToRepo = prefix + name;
    if (hit.statuses.has(relToRepo)) entries[name] = hit.statuses.get(relToRepo);
    else {
      const prefix = relToRepo + '/';
      for (const key of hit.statuses.keys()) {
        if (key.startsWith(prefix)) {
          entries[name] = ' M'; // something inside changed; the folder is dirty
          break;
        }
      }
    }
  }
  return { repo: repoRoot, entries };
}

// -------------------------------------------------------------- folder size
export function ensureFolderSizeTables(db) {
  db.exec(`
    CREATE TABLE IF NOT EXISTS folder_size (
      path_key TEXT PRIMARY KEY,
      size     INTEGER NOT NULL,
      files    INTEGER NOT NULL,
      mtime    INTEGER NOT NULL,
      measured_at INTEGER NOT NULL
    );
  `);
}

async function measure(absDir) {
  let size = 0;
  let files = 0;
  const stack = [absDir];
  while (stack.length) {
    const dir = stack.pop();
    let entries = [];
    try {
      entries = await fsp.readdir(dir, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const e of entries) {
      const full = path.join(dir, e.name);
      if (e.isDirectory()) stack.push(full);
      else if (e.isFile()) {
        try {
          const st = await fsp.stat(full);
          size += st.size;
          files++;
        } catch { /* vanished mid-walk */ }
      }
    }
  }
  return { size, files };
}

/**
 * Size of a folder, on demand. The cached value is trusted only while the
 * folder's own mtime is unchanged; anything else triggers a fresh walk.
 */
export async function folderSize(db, absDir, { force = false } = {}) {
  ensureFolderSizeTables(db);
  const st = await fsp.stat(absDir);
  const key = normKey(absDir);
  if (!force) {
    const row = db.prepare('SELECT * FROM folder_size WHERE path_key=?').get(key);
    if (row && row.mtime === Math.round(st.mtimeMs)) return { size: row.size, files: row.files, cached: true };
  }
  const r = await measure(absDir);
  db.prepare(
    `INSERT INTO folder_size(path_key,size,files,mtime,measured_at) VALUES(?,?,?,?,?)
     ON CONFLICT(path_key) DO UPDATE SET size=excluded.size, files=excluded.files, mtime=excluded.mtime, measured_at=excluded.measured_at`
  ).run(key, r.size, r.files, Math.round(st.mtimeMs), Date.now());
  return { ...r, cached: false };
}

/**
 * Disk usage for a folder: the size of each immediate child (folders walked),
 * biggest first — the data behind the treemap. Bounded: children are measured
 * one level of listing plus their own walks, and the caller asked for this
 * folder explicitly.
 */
export async function diskUsage(absDir) {
  const entries = await fsp.readdir(absDir, { withFileTypes: true });
  const children = [];
  let total = 0;
  for (const e of entries) {
    const full = path.join(absDir, e.name);
    if (e.isDirectory()) {
      const r = await measure(full);
      children.push({ name: e.name, path: full, dir: true, size: r.size, files: r.files });
      total += r.size;
    } else if (e.isFile()) {
      let size = 0;
      try {
        size = (await fsp.stat(full)).size;
      } catch { /* vanished */ }
      children.push({ name: e.name, path: full, dir: false, size, files: 1 });
      total += size;
    }
  }
  children.sort((a, b) => b.size - a.size);
  return { path: absDir, total, children };
}
