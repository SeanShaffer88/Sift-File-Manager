// The machine, its drives, and what can be cleared from the folder Sift
// manages. Group 5 of the plan to replace OneCommander offline.
//
// Everything here is read from Node itself (os, fs.statfs): nothing is run,
// nothing is fetched. Disk cleanup only finds; what a person chooses goes to
// the recycle area through the ordinary delete, so it can be undone. It looks
// inside Sift's root and nowhere else: the rest of the disk is not Sift's.
// Defragmenting is the operating system's own job, and is not done here.
import os from 'node:os';
import fsp from 'node:fs/promises';
import path from 'node:path';

// ------------------------------------------------------------------ machine

let lastCpu = null;

function cpuTimes() {
  let idle = 0;
  let total = 0;
  for (const c of os.cpus()) {
    for (const v of Object.values(c.times)) total += v;
    idle += c.times.idle;
  }
  return { idle, total, at: Date.now() };
}

/**
 * Processor use since the last call (0–1), or null the first time: one
 * sample says nothing about use, two a moment apart do.
 */
export function cpuUse() {
  const now = cpuTimes();
  const before = lastCpu;
  lastCpu = now;
  if (!before || now.total <= before.total) return null;
  return Math.max(0, Math.min(1, 1 - (now.idle - before.idle) / (now.total - before.total)));
}

/** What the machine is, and how much of it is in use. */
export function machine() {
  const cpus = os.cpus();
  return {
    platform: process.platform,
    os: `${os.type()} ${os.release()}`,
    arch: os.arch(),
    cpu: { model: cpus[0]?.model?.trim() || 'unknown', count: cpus.length, use: cpuUse() },
    memory: { total: os.totalmem(), free: os.freemem() },
    uptime_s: Math.round(os.uptime()),
    node: process.version,
    sift: { rss: process.memoryUsage().rss, heap: process.memoryUsage().heapUsed, uptime_s: Math.round(process.uptime()) },
  };
}

// ------------------------------------------------------------------- drives

/** Total and free space of the volume `p` is on. */
export async function space(p) {
  const s = await fsp.statfs(p);
  return { total: s.blocks * s.bsize, free: s.bavail * s.bsize };
}

/**
 * The drives there are: on Windows each letter that answers, elsewhere the
 * root and the volume Sift's root is on.
 */
export async function drives({ root = null, platform = process.platform } = {}) {
  const out = [];
  if (platform === 'win32') {
    const letters = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('');
    const found = await Promise.all(letters.map((l) => space(`${l}:/`).then((s) => ({ name: `${l}:`, path: `${l}:\\`, ...s })).catch(() => null)));
    for (const d of found) if (d && d.total > 0) out.push(d);
  } else {
    const seen = new Set();
    for (const p of ['/', root].filter(Boolean)) {
      try {
        const s = await space(p);
        const key = `${s.total}:${s.free}`;
        if (seen.has(key)) continue;
        seen.add(key);
        out.push({ name: p, path: p, ...s });
      } catch {
        /* not there */
      }
    }
  }
  if (root) {
    const r = path.resolve(root).toLowerCase();
    for (const d of out) d.holds_root = platform === 'win32' ? r.startsWith(d.path.toLowerCase()) : d.path === '/' && out.length === 1;
  }
  return out;
}

// ------------------------------------------------------------------ cleanup

// Files that programs leave behind and nobody misses. desktop.ini is not on
// the list: it holds a folder's icon and name.
const LEFTOVERS = [
  { test: (n) => /\.(tmp|temp)$/i.test(n), why: 'a temporary file' },
  { test: (n) => /^~\$/.test(n), why: 'an Office lock file left behind' },
  { test: (n) => /\.~lock\..*#$/.test(n), why: 'a LibreOffice lock file left behind' },
  { test: (n) => n === '.DS_Store', why: "macOS's folder settings" },
  { test: (n) => /^thumbs\.db$/i.test(n), why: "Windows' picture thumbnails, made again when needed" },
  { test: (n) => /^\._/.test(n), why: "macOS's extra data for another file" },
  { test: (n) => /\.(crdownload|part|partial)$/i.test(n), why: 'a download that never finished' },
];

const SKIP = new Set(['.git', 'node_modules', '.sift-trash', '.siftdata']);

/**
 * What could go, under `root`: leftovers, empty folders, and large files not
 * changed for a long time. Nothing is removed here.
 * @returns {Promise<{ items: Array<{ path, kind, size, mtime, why }>, scanned, truncated }>}
 */
export async function findCleanup(root, { largeBytes = 100 * 1024 * 1024, olderThanMs = 365 * 86400e3, now = Date.now(), skip = [], limit = 2000, maxEntries = 200_000 } = {}) {
  const skipAbs = new Set(skip.map((p) => path.resolve(p).toLowerCase()));
  const items = [];
  let scanned = 0;
  let truncated = false;
  // Returns whether the folder ends up empty (after what is under it).
  const walk = async (dir, isRoot) => {
    let entries;
    try {
      entries = await fsp.readdir(dir, { withFileTypes: true });
    } catch {
      return false;
    }
    let kept = 0;
    for (const e of entries) {
      if (scanned++ >= maxEntries || items.length >= limit) {
        truncated = true;
        return false;
      }
      const abs = path.join(dir, e.name);
      if (SKIP.has(e.name) || skipAbs.has(abs.toLowerCase())) {
        kept++;
        continue;
      }
      if (e.isDirectory()) {
        const empty = await walk(abs, false);
        if (empty) items.push({ path: abs, kind: 'empty-folder', size: 0, mtime: null, why: 'an empty folder' });
        else kept++;
        continue;
      }
      if (!e.isFile()) {
        kept++;
        continue;
      }
      const left = LEFTOVERS.find((l) => l.test(e.name));
      let st = null;
      try {
        st = await fsp.stat(abs);
      } catch {
        kept++;
        continue;
      }
      if (left) items.push({ path: abs, kind: 'leftover', size: st.size, mtime: Math.round(st.mtimeMs), why: left.why });
      else if (st.size >= largeBytes && now - st.mtimeMs >= olderThanMs) {
        items.push({ path: abs, kind: 'large-old', size: st.size, mtime: Math.round(st.mtimeMs), why: `large, and not changed for ${Math.floor((now - st.mtimeMs) / 86400e3)} days` });
      }
      kept++; // a file found is still there until a person chooses
    }
    return !isRoot && kept === 0;
  };
  await walk(root, true);
  // A folder holding only empty folders is reported once, at its top.
  const empties = items.filter((i) => i.kind === 'empty-folder').map((i) => i.path);
  const covered = (p) => empties.some((e) => e !== p && p.toLowerCase().startsWith(`${e.toLowerCase()}${path.sep}`));
  return { items: items.filter((i) => i.kind !== 'empty-folder' || !covered(i.path)), scanned, truncated };
}
