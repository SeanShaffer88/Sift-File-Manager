// Tags follow their file.
//
// A tag is recorded twice: in the database, under the file's path, and in the
// file itself (ads.mjs). Until 1.7.0 nothing kept the two in step. The path in
// the database was never changed when a file moved, even when Sift moved it,
// and the copy in the file was never read. So a tagged file that was renamed
// showed no tags, and a lost database took every tag with it.
//
// Three things, here:
//
//  1. When Sift moves a path, what the database says about that path moves
//     with it (`rekeyPaths`): the file's tags, a folder's colour, a folder's
//     exclusion from the index, and the same for everything under a folder.
//     ops.mjs calls it wherever it renames. This needs nothing from the volume.
//
//  2. When a file turns up carrying tags that the database has no record of,
//     the database takes them from the file (`reconcile`, `adoptOne`). That is
//     a file another program moved, or every file after the database is lost.
//
//  3. Where the database has tags for a file whose own copy is gone or out of
//     date, the copy is written again. An editor that saves by writing a new
//     file and renaming it over the old one drops the copy without anyone
//     being told.
//
// What this does not do is forget. A record whose file is missing is left
// alone, because from here a file another program deleted looks the same as a
// branch that is not checked out or a share that is not mounted. `reconcile`
// counts those records, and deletes them only when asked to (`forget`).
//
// And it does not settle an argument. Where the database and the file both
// say something about a path, and differ, both are left as they are and the
// path is counted. Either could be the stale one, and guessing wrong would
// take tags off a file or put a deleted tag back.
//
// A deleted tag stays deleted: `deleteTag` writes the files again without it,
// and remembers the deletion, so that a file it did not reach, carrying a
// copy older than the deletion, does not bring the tag back.
import fs from 'node:fs';
import path from 'node:path';
import { normKey, ensureTag, tagPathOf, getSetting, setSetting } from './db.mjs';
import { readStreams, readTags, writeTagsMany, parseEnvelope } from './ads.mjs';

/** Tables that say something about a path, and should say it wherever the path goes. */
const KEYED = ['tag_assign', 'folder_color', 'excluded'];

/**
 * The keys that lie under `key`, as a half-open range for `>=` and `<`.
 * A range and not LIKE: a path may hold `%` and `_`, and a range uses the index.
 */
export function under(key) {
  const sep = path.sep;
  const base = key.endsWith(sep) ? key.slice(0, -1) : key;
  return [base + sep, base + String.fromCharCode(sep.charCodeAt(0) + 1)];
}

/**
 * Run `fn` as one change to the database: all of it, or none of it.
 *
 * It asks to write before it reads (`BEGIN IMMEDIATE`). Until 1.8.0 it began
 * with a SAVEPOINT, and a savepoint that begins a transaction begins a
 * deferred one: it reads first and asks to write when it gets to a write. If
 * another connection has committed in between, SQLite refuses at once with
 * "database is locked", however long `busy_timeout` is, because what was read
 * is no longer what is there. The indexer's worker commits all the time, so a
 * pass that read what was recorded and then took in a file's tags failed now
 * and then, and said so. Asked first, it waits its turn.
 *
 * Inside a transaction that something else began, a savepoint is what nests.
 */
export function atomically(db, name, fn) {
  let own = true;
  try {
    db.exec('BEGIN IMMEDIATE');
  } catch (e) {
    if (!/within a transaction/i.test(String(e?.message))) throw e;
    own = false;
    db.exec(`SAVEPOINT ${name}`);
  }
  try {
    const out = fn();
    db.exec(own ? 'COMMIT' : `RELEASE ${name}`);
    return out;
  } catch (e) {
    try {
      if (own) {
        db.exec('ROLLBACK');
      } else {
        db.exec(`ROLLBACK TO ${name}`);
        db.exec(`RELEASE ${name}`);
      }
    } catch {
      /* the first error is the one worth reporting */
    }
    throw e;
  }
}

/**
 * Sift has moved `from` to `to`. Everything recorded for `from`, and for what
 * is under it, is now recorded for `to`. What was recorded for `to` before is
 * about something that is no longer there, and goes.
 */
export function rekeyPaths(db, from, to) {
  const a = normKey(from);
  const b = normKey(to);
  if (a === b) return { moved: 0 };
  const [alo, ahi] = under(a);
  const [blo, bhi] = under(b);
  // One inside the other cannot be the result of a rename that succeeded.
  if ((b >= alo && b < ahi) || (a >= blo && a < bhi)) return { moved: 0 };
  return atomically(db, 'sift_rekey', () => {
    let moved = 0;
    for (const t of KEYED) {
      db.prepare(`DELETE FROM ${t} WHERE path_key = ? OR (path_key >= ? AND path_key < ?)`).run(b, blo, bhi);
      moved += Number(db.prepare(`UPDATE ${t} SET path_key = ? WHERE path_key = ?`).run(b, a).changes);
      moved += Number(
        db
          .prepare(`UPDATE ${t} SET path_key = ? || substr(path_key, ?) WHERE path_key >= ? AND path_key < ?`)
          .run(b, a.length + 1, alo, ahi).changes
      );
    }
    return { moved };
  });
}

/**
 * Sift has copied `from` to `to`. A tag is part of the file, so the copy has
 * the tags the original has; a copied folder has the original's colour, and is
 * left out of the index if the original is. The original keeps all of it.
 */
export function copyPaths(db, from, to) {
  const a = normKey(from);
  const b = normKey(to);
  if (a === b) return { copied: 0 };
  const [alo, ahi] = under(a);
  const [blo, bhi] = under(b);
  // A folder copied into itself: the walk that made the copy saw only what was
  // there before, and so must this. Not worth the care; such a copy has none.
  if ((b >= alo && b < ahi) || (a >= blo && a < bhi)) return { copied: 0 };
  const now = Date.now();
  const cols = {
    tag_assign: ['tag_id, assigned_at, portable', `tag_id, ${now}, 0`],
    folder_color: ['color, tint, created_at', `color, tint, ${now}`],
    excluded: ['added_at', `${now}`],
  };
  return atomically(db, 'sift_copy', () => {
    let copied = 0;
    for (const t of KEYED) {
      const [into, from_] = cols[t];
      db.prepare(`DELETE FROM ${t} WHERE path_key = ? OR (path_key >= ? AND path_key < ?)`).run(b, blo, bhi);
      copied += Number(
        db
          .prepare(
            `INSERT INTO ${t}(path_key, ${into})
             SELECT ? || substr(path_key, ?), ${from_} FROM ${t}
              WHERE path_key = ? OR (path_key >= ? AND path_key < ?)`
          )
          .run(b, a.length + 1, a, alo, ahi).changes
      );
    }
    return { copied };
  });
}

/** Sift has removed `p` for good. What was recorded for it goes too. */
export function dropPaths(db, p) {
  const k = normKey(p);
  const [lo, hi] = under(k);
  return atomically(db, 'sift_drop', () => {
    let dropped = 0;
    for (const t of KEYED) {
      dropped += Number(db.prepare(`DELETE FROM ${t} WHERE path_key = ? OR (path_key >= ? AND path_key < ?)`).run(k, lo, hi).changes);
    }
    return { dropped };
  });
}

/** Tag paths recorded for one key, and whether the file is meant to carry them. */
function recorded(db, key) {
  const rows = db.prepare('SELECT tag_id, portable FROM tag_assign WHERE path_key = ?').all(key);
  return { tags: rows.map((r) => tagPathOf(db, r.tag_id)).filter(Boolean), portable: rows.some((r) => r.portable), rows: rows.length };
}

/** The colours of these tag paths, for the copy in the file. */
export function colorsOf(db, tagPaths) {
  const out = {};
  const all = new Map(db.prepare('SELECT id, name, parent_id, color FROM tag').all().map((r) => [r.id, r]));
  const byPath = new Map();
  for (const r of all.values()) {
    const parts = [];
    let cur = r;
    let guard = 0;
    while (cur && guard++ < 64) {
      parts.unshift(cur.name);
      cur = cur.parent_id == null ? null : all.get(cur.parent_id);
    }
    byPath.set(parts.join('/'), r.color);
  }
  for (const t of tagPaths) if (byPath.has(t)) out[t] = byPath.get(t);
  return out;
}

/**
 * Write the file's own copy again for `target` and for every tagged path under
 * it. For after a move across volumes, which is a copy and a delete, and a
 * copy does not carry the stream. Where the new volume will not take the copy
 * the record says so.
 */
export async function restream(db, target, { limit = 100000 } = {}) {
  const k = normKey(target);
  const [lo, hi] = under(k);
  const keys = db
    .prepare('SELECT DISTINCT path_key FROM tag_assign WHERE path_key = ? OR (path_key >= ? AND path_key < ?) LIMIT ?')
    .all(k, lo, hi, limit)
    .map((r) => r.path_key);
  return rewrite(db, keys);
}

/** Write the file's own copy again for these keys, from what the database says. */
export async function rewrite(db, keys) {
  const items = keys.map((key) => {
    const rec = recorded(db, key);
    return { path: key, tags: rec.tags, colors: colorsOf(db, rec.tags), rows: rec.rows };
  });
  const ok = await writeTagsMany(items);
  let written = 0;
  let failed = 0;
  const done = new Set();
  const mark = db.prepare('UPDATE tag_assign SET portable = ? WHERE path_key = ?');
  items.forEach((it, i) => {
    if (it.rows) mark.run(ok[i] ? 1 : 0, it.path);
    if (ok[i]) {
      written++;
      done.add(it.path);
    } else failed++;
  });
  return { written, failed, done };
}

// ------------------------------------------------------------ deleted tags
const TOMBSTONES = 'tag_tombstones';

function tombstones(db) {
  const list = getSetting(db, TOMBSTONES, []);
  return Array.isArray(list) ? list.filter((x) => Array.isArray(x) && typeof x[0] === 'string') : [];
}

/** True where a copy written at `at` names a tag that was deleted after that. */
function buried(stones, tagPath, at) {
  for (const [p, t] of stones) {
    if ((tagPath === p || tagPath.startsWith(p + '/')) && at <= t) return true;
  }
  return false;
}

// A file whose last tag was taken off, where the file's own copy could not be
// written to say so: a file another program has open, on Windows, or one that
// has been made read-only. Its copy still names the tag. Without a note of
// that, the next pass would read the tag back and the removal would be undone.
const CLEARED = 'tag_paths_cleared';

function clearedPaths(db) {
  const list = getSetting(db, CLEARED, []);
  return Array.isArray(list) ? list.filter((x) => Array.isArray(x) && typeof x[0] === 'string') : [];
}

/** The copy in `absPath` is out of date as of now, and says more than the database does. */
export function noteCleared(db, absPath) {
  const key = normKey(absPath);
  const list = clearedPaths(db).filter(([k]) => k !== key);
  list.push([key, Date.now()]);
  setSetting(db, CLEARED, list.slice(-500));
}

function clearedAt(list, key) {
  for (const [k, t] of list) if (k === key) return t;
  return -1;
}

/**
 * Delete a tag, and the tags under it, for good. The files that carried any of
 * them are written again without, and the deletion is remembered.
 */
export async function deleteTag(db, id) {
  const tagPath = tagPathOf(db, id);
  if (!tagPath) return { ok: true, deleted: 0, rewritten: 0 };
  const keys = db
    .prepare(
      `WITH RECURSIVE sub(id) AS (SELECT ? UNION ALL SELECT t.id FROM tag t JOIN sub ON t.parent_id = sub.id)
       SELECT DISTINCT path_key FROM tag_assign WHERE tag_id IN (SELECT id FROM sub)`
    )
    .all(id)
    .map((r) => r.path_key);
  atomically(db, 'sift_tag_delete', () => {
    const stones = tombstones(db).filter(([p]) => p !== tagPath);
    stones.push([tagPath, Date.now()]);
    setSetting(db, TOMBSTONES, stones.slice(-500));
    db.prepare('DELETE FROM tag WHERE id = ?').run(id);
  });
  const w = await rewrite(db, keys);
  return { ok: true, deleted: 1, path: tagPath, files: keys.length, rewritten: w.written };
}

/**
 * Take into the database what one stream says about one path, if the database
 * has nothing for that path. Returns how many tags were taken.
 */
function adopt(db, absPath, env, stones, cleared = []) {
  const key = normKey(absPath);
  if (!env || !env.tags.length) return 0;
  if (db.prepare('SELECT 1 FROM tag_assign WHERE path_key = ? LIMIT 1').get(key)) return 0;
  // A copy older than the moment its tags were taken off is the stale one.
  if (env.at <= clearedAt(cleared, key)) return 0;
  const insert = db.prepare('INSERT OR IGNORE INTO tag_assign(path_key, tag_id, assigned_at, portable) VALUES(?,?,?,1)');
  let taken = 0;
  for (const tagPath of env.tags) {
    if (buried(stones, tagPath, env.at)) continue;
    const id = ensureTag(db, tagPath, {});
    taken += Number(insert.run(key, id, env.at || Date.now()).changes);
  }
  return taken;
}

const maxTagId = (db) => db.prepare('SELECT COALESCE(MAX(id), 0) n FROM tag').get().n;

/** The id of the tag at this path, without making it. */
function tagIdAt(db, tagPath) {
  const find = db.prepare('SELECT id FROM tag WHERE parent_id IS ? AND name = ?');
  let parent = null;
  for (const part of tagPath.split('/')) {
    const row = find.get(parent, part);
    if (!row) return null;
    parent = row.id;
  }
  return parent;
}

/**
 * Give the tags made in this pass, which are the ones numbered above `before`,
 * the colour the files remember for them. A tag that was already in the
 * database keeps the colour the database has. Returns how many were made.
 */
function colourCreated(db, before, colors) {
  const made = db.prepare('SELECT COUNT(*) n FROM tag WHERE id > ?').get(before).n;
  if (!made) return 0;
  const paint = db.prepare('UPDATE tag SET color = ? WHERE id = ?');
  for (const [tagPath, color] of colors) {
    const id = tagIdAt(db, tagPath);
    if (id != null && id > before) paint.run(color, id);
  }
  return made;
}

/** One file, read on its own: for a file somebody is looking at. Never throws. */
export async function adoptOne(db, absPath) {
  try {
    const key = normKey(absPath);
    if (db.prepare('SELECT 1 FROM tag_assign WHERE path_key = ? LIMIT 1').get(key)) return { adopted: 0 };
    const env = parseEnvelope(await readTags(absPath));
    if (!env || !env.tags.length) return { adopted: 0 };
    return atomically(db, 'sift_adopt_one', () => {
      const before = maxTagId(db);
      const adopted = adopt(db, absPath, env, tombstones(db), clearedPaths(db));
      const created = colourCreated(db, before, new Map(Object.entries(env.colors)));
      return { adopted, created };
    });
  } catch {
    return { adopted: 0 };
  }
}

/**
 * Bring the database and the files under `root` into step.
 *
 *   adopted   files whose tags the database took from the file
 *   repaired  files that had lost their own copy, and were given it again
 *   differing files where the database and the file's copy disagree: left alone
 *   missing   files the database has tags for, under this root, that are not there
 *   forgotten the records of those, deleted because `forget` was asked for
 *
 * `skip` is folders to stay out of: the recycle area, when it is inside the root.
 */
export async function reconcile({ db, root, skip = [], forget = false, repairLimit = 500 } = {}) {
  const t0 = performance.now();
  const out = {
    ok: true,
    supported: true,
    reason: null,
    seen: 0,
    carrying: 0,
    adopted: 0,
    adopted_tags: 0,
    created_tags: 0,
    repaired: 0,
    repair_failed: 0,
    differing: 0,
    missing: 0,
    forgotten: 0,
    at: Date.now(),
    ms: 0,
  };
  const scan = await readStreams(root, skip);
  out.supported = scan.supported;
  out.reason = scan.reason;
  out.seen = scan.seen;
  out.carrying = scan.files.size;

  // 1. What the files say and the database does not.
  if (scan.files.size) {
    atomically(db, 'sift_adopt', () => {
      const before = maxTagId(db);
      const stones = tombstones(db);
      const cleared = clearedPaths(db);
      const colors = new Map();
      const newest = new Map();
      for (const [file, env] of scan.files) {
        const n = adopt(db, file, env, stones, cleared);
        if (n) {
          out.adopted++;
          out.adopted_tags += n;
        }
        for (const [tagPath, color] of Object.entries(env.colors)) {
          if ((newest.get(tagPath) ?? -1) <= env.at) {
            newest.set(tagPath, env.at);
            colors.set(tagPath, color);
          }
        }
      }
      out.created_tags = colourCreated(db, before, colors);
    });
  }

  // 2. What the database says, under this root, and the files do not.
  const rootKey = normKey(root);
  const [lo, hi] = under(rootKey);
  const skipRanges = skip.map((s) => under(normKey(s)));
  const keys = db
    .prepare('SELECT DISTINCT path_key FROM tag_assign WHERE path_key >= ? AND path_key < ?')
    .all(lo, hi)
    .map((r) => r.path_key)
    .filter((k) => !skipRanges.some(([a, b]) => k >= a && k < b));
  const streamByKey = new Map();
  for (const [file, env] of scan.files) streamByKey.set(normKey(file), env);
  const gone = [];
  const bare = [];
  const stale = [];
  for (const key of keys) {
    let there = true;
    try {
      await fs.promises.lstat(key);
    } catch (e) {
      // Only "it is not there" counts. A folder that cannot be read says nothing.
      there = !(e.code === 'ENOENT' || e.code === 'ENOTDIR');
    }
    if (!there) {
      gone.push(key);
      continue;
    }
    if (!scan.supported) continue;
    const rec = recorded(db, key);
    const env = streamByKey.get(key);
    if (!env) {
      // The file has lost its copy. Only where it is meant to carry one: a
      // volume that refused the copy once is not asked again on every pass.
      if (rec.portable && bare.length < repairLimit) bare.push(key);
      continue;
    }
    const same = env.tags.length === rec.tags.length && rec.tags.every((t) => env.tags.includes(t));
    if (same) {
      if (!rec.portable) db.prepare('UPDATE tag_assign SET portable = 1 WHERE path_key = ?').run(key);
    } else if (!rec.portable) {
      // The last write to this file failed, so it is known which side is out
      // of date: the file. It is tried again.
      if (stale.length < repairLimit) stale.push(key);
    } else {
      out.differing++;
    }
  }
  // The same for a file whose last tag was taken off and whose copy still
  // names it. Once the copy is put right the note is not needed.
  const cleared = clearedPaths(db);
  const settled = new Set();
  for (const [key, at] of cleared) {
    if (!(key >= lo && key < hi)) continue;
    const env = streamByKey.get(key);
    const has = db.prepare('SELECT 1 FROM tag_assign WHERE path_key = ? LIMIT 1').get(key);
    if (has || !env || !env.tags.length || env.at > at) {
      // Tagged again since, or the copy is gone, empty, or newer: nothing to do.
      // A file that is not there keeps its note, in case it comes back.
      if (has || env) settled.add(key);
      continue;
    }
    if (scan.supported && stale.length < repairLimit) stale.push(key);
  }
  if (bare.length || stale.length) {
    const w = await rewrite(db, [...bare, ...stale]);
    out.repaired = w.written;
    out.repair_failed = w.failed;
    // A note is kept until the file's copy has been put right.
    for (const [key] of cleared) if (w.done.has(key)) settled.add(key);
  }
  if (settled.size) setSetting(db, CLEARED, cleared.filter(([k]) => !settled.has(k)));
  out.missing = gone.length;
  if (forget && gone.length) {
    atomically(db, 'sift_forget', () => {
      const del = db.prepare('DELETE FROM tag_assign WHERE path_key = ?');
      for (const key of gone) out.forgotten += Number(del.run(key).changes);
    });
    out.missing = 0;
  }
  out.ms = Math.round(performance.now() - t0);
  return out;
}
