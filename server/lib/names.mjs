// Names for new files that must not take an existing one's place.
//
// Duplicate in place and a new archive both make a file beside others, and a
// file in Sift is never replaced by a new one: the name is chosen free, or
// the operation is refused.
import fs from 'node:fs';
import path from 'node:path';

/**
 * Split a name into the part a number goes after and the part it goes
 * before: "report.md" -> ["report", ".md"], "archive.tar.gz" -> ["archive",
 * ".tar.gz"], ".env" -> [".env", ""], "Folder" -> ["Folder", ""].
 */
export function splitName(name, { isDir = false } = {}) {
  if (isDir) return [name, ''];
  const lower = name.toLowerCase();
  for (const double of ['.tar.gz', '.tar.bz2', '.tar.xz', '.tar.zst']) {
    if (lower.endsWith(double) && name.length > double.length) return [name.slice(0, -double.length), name.slice(-double.length)];
  }
  const dot = name.lastIndexOf('.');
  if (dot <= 0) return [name, ''];
  return [name.slice(0, dot), name.slice(dot)];
}

/**
 * The first free name for a copy of `name` in `dir`: "report (2).md", then
 * (3) and on. A name that already ends in " (n)" counts on from n. `exists`
 * is asked of each candidate's full path; `reserved` holds names already
 * promised to other items of the same operation.
 */
export function freeCopyName(dir, name, { isDir = false, exists = fs.existsSync, reserved = new Set(), limit = 10000 } = {}) {
  const [stem, ext] = splitName(name, { isDir });
  const m = /^(.*) \((\d+)\)$/.exec(stem);
  const base = m ? m[1] : stem;
  let n = m ? Number(m[2]) + 1 : 2;
  for (let tries = 0; tries < limit; tries++, n++) {
    const candidate = `${base} (${n})${ext}`;
    const key = candidate.toLowerCase();
    if (!reserved.has(key) && !exists(path.join(dir, candidate))) {
      reserved.add(key);
      return candidate;
    }
  }
  throw new Error(`no free name for a copy of ${name} after ${limit} tries`);
}

/** A name a person typed for a new file: one name, not a path, and not empty. */
export function checkNewName(name) {
  const n = String(name ?? '').trim();
  if (!n) return { ok: false, error: 'a name is needed' };
  if (n === '.' || n === '..' || /[\\/]/.test(n)) return { ok: false, error: 'a name, not a path: no slashes' };
  if (/[<>:"|?*\u0000-\u001f]/.test(n)) return { ok: false, error: 'Windows does not allow < > : " | ? * in a name' };
  if (/[. ]$/.test(n)) return { ok: false, error: 'a name cannot end with a dot or a space on Windows' };
  return { ok: true, name: n };
}
