// Tag portability layer.
//
// The durable copy of a tag assignment lives *with the file*, not only in our
// database, so it survives a rename or a move (including a move another app
// performs). Three storage strategies, tried in order of fidelity:
//
//   win32  -> NTFS Alternate Data Stream "sift.tags" (what ships on Windows)
//   POSIX  -> extended attribute "user.sift.tags" (same idea, local volumes)
//   fallback -> database only, reported honestly to the UI so it can warn that
//              portability is limited on this volume
//
// Everything is async and failure of the portable copy never fails the tag
// assignment: the user's intent is recorded either way, and the UI is told which
// layer actually holds it.
//
// Until 1.6.1 this copy was written and never read: tagsync.mjs is what reads
// it back, one file at a time (readTags) or a whole tree at once (readStreams).
import fs from 'node:fs';
import os from 'node:os';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

const exec = promisify(execFile);

export const ADS_NAME = 'sift.tags';
export const XATTR_NAME = 'user.sift.tags';

// What is written into the file. `tags` is the list of tag paths, which is all
// version 1 had. Version 2 adds each tag's colour as it was when this was
// written, so that tags rebuilt from files after a lost database are not all
// one colour. A reader takes either.
const ENVELOPE = (tags, colors) => {
  const body = { v: 2, app: 'sift', at: Date.now(), tags };
  if (colors && Object.keys(colors).length) body.colors = colors;
  return JSON.stringify(body);
};

/**
 * What a stream says, or null where it says nothing Sift can use. Tolerant on
 * purpose: this is read from files that any program may have written to.
 */
export function parseEnvelope(raw) {
  let o = raw;
  if (typeof raw === 'string') {
    try {
      o = JSON.parse(raw);
    } catch {
      return null;
    }
  }
  if (!o || typeof o !== 'object' || !Array.isArray(o.tags)) return null;
  const tags = [];
  for (const t of o.tags) {
    if (typeof t !== 'string') continue;
    const clean = t.split('/').map((part) => part.trim()).filter(Boolean).join('/');
    if (clean && clean.length <= 512 && !tags.includes(clean)) tags.push(clean);
  }
  const colors = {};
  if (o.colors && typeof o.colors === 'object') {
    for (const [k, v] of Object.entries(o.colors)) {
      if (typeof v === 'string' && /^#[0-9a-fA-F]{3,8}$/.test(v)) colors[k] = v;
    }
  }
  return { tags: tags.slice(0, 64), colors, at: Number.isFinite(o.at) ? o.at : 0 };
}

function adsPath(target) {
  return `${target}:${ADS_NAME}`;
}

// ------------------------------------------------------------------- win32
async function adsWrite(target, body) {
  await fs.promises.writeFile(adsPath(target), body, 'utf8');
  return { via: 'ads' };
}
async function adsRead(target) {
  return JSON.parse(await fs.promises.readFile(adsPath(target), 'utf8'));
}
async function adsDelete(target) {
  await fs.promises.rm(adsPath(target), { force: true });
}

// ------------------------------------------------------------------- POSIX
// Node has no xattr API, so we use whichever tool exists; if none does we report
// unsupported rather than silently pretending the tag is portable.
let xattrTool = null;
async function detectXattrTool() {
  if (xattrTool !== null) return xattrTool;
  for (const [cmd, args] of [
    ['setfattr', ['--version']],
    ['attr', ['-l', '/']],
  ]) {
    try {
      await exec(cmd, args, { timeout: 2000 });
      xattrTool = cmd;
      return xattrTool;
    } catch {
      /* try the next one */
    }
  }
  xattrTool = false;
  return xattrTool;
}

// Prefer a tiny python helper: CPython ships everywhere and supports xattrs on
// macOS and Linux natively, which is more reliable than hoping `attr` is installed.
const PY_XATTR = `
import os, sys
op = sys.argv[1]; path = sys.argv[2]; name = sys.argv[3]
if op == 'set':
    os.setxattr(path, name, sys.stdin.read().encode())
elif op == 'get':
    sys.stdout.write(os.getxattr(path, name).decode())
elif op == 'del':
    try: os.removexattr(path, name)
    except OSError: pass
`;

async function pyXattr(op, target, payload) {
  const { spawn } = await import('node:child_process');
  return new Promise((resolve, reject) => {
    const p = spawn('python3', ['-c', PY_XATTR, op, target, XATTR_NAME]);
    let out = '';
    let err = '';
    p.stdout.on('data', (d) => (out += d));
    p.stderr.on('data', (d) => (err += d));
    p.on('error', reject);
    p.on('close', (code) => (code === 0 ? resolve(out) : reject(new Error(err.trim() || `exit ${code}`))));
    if (op === 'set') p.stdin.end(payload);
    else p.stdin.end();
  });
}

async function xattrWrite(target, body) {
  const tool = await detectXattrTool();
  if (tool === 'setfattr') {
    await exec('setfattr', ['-n', XATTR_NAME, '-v', body, target]);
    return { via: 'xattr' };
  }
  await pyXattr('set', target, body);
  return { via: 'xattr' };
}
async function xattrRead(target) {
  const tool = await detectXattrTool();
  if (tool === 'setfattr') {
    const { stdout } = await exec('getfattr', ['--only-values', '-n', XATTR_NAME, target], { maxBuffer: 1 << 20 });
    return JSON.parse(stdout);
  }
  return JSON.parse(await pyXattr('get', target));
}
async function xattrDelete(target) {
  const tool = await detectXattrTool();
  if (tool === 'setfattr') return exec('setfattr', ['-x', XATTR_NAME, target]).then(() => true);
  await pyXattr('del', target);
  return true;
}

// ------------------------------------------------------------------ public
/** Write the portable copy of a path's tag list. Never throws. */
export async function writeTags(target, tags, colors = null) {
  const body = ENVELOPE(tags, colors);
  try {
    if (process.platform === 'win32') return { ok: true, reason: null, ...(await adsWrite(target, body)) };
    return { ok: true, reason: null, ...(await xattrWrite(target, body)) };
  } catch (e) {
    return {
      ok: false,
      via: 'db',
      reason: `${process.platform === 'win32' ? 'ADS' : 'xattr'} write failed: ${e.code || e.message}`,
    };
  }
}

export async function readTags(target) {
  try {
    if (process.platform === 'win32') return await adsRead(target);
    return await xattrRead(target);
  } catch (e) {
    if (e.code === 'ENOENT' || e.code === 'ENODATA' || /no such attribute|ENODATA/.test(String(e.message))) return null;
    return null;
  }
}

export async function deleteTags(target) {
  try {
    if (process.platform === 'win32') {
      await adsDelete(target);
    } else {
      await xattrDelete(target);
    }
    return true;
  } catch {
    return false;
  }
}

// -------------------------------------------------------------- many files
// One process for a list of files, where the tool at hand is python: after a
// tag is deleted, or a folder is moved to another volume, there can be
// thousands to write.
const PY_SET_MANY = `
import os, sys, json
name = sys.argv[1]
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    i, path, body = json.loads(line)
    try:
        os.setxattr(path, name, body.encode())
        sys.stdout.write('%d 1\\n' % i)
    except Exception:
        sys.stdout.write('%d 0\\n' % i)
`;

async function xattrWriteMany(items) {
  const { spawn } = await import('node:child_process');
  return new Promise((resolve) => {
    const ok = new Array(items.length).fill(false);
    let out = '';
    let p;
    try {
      p = spawn('python3', ['-c', PY_SET_MANY, XATTR_NAME], { stdio: ['pipe', 'pipe', 'ignore'] });
    } catch {
      resolve(null);
      return;
    }
    p.stdout.on('data', (d) => (out += d));
    p.on('error', () => resolve(null));
    p.stdin.on('error', () => {});
    p.on('close', (code) => {
      if (code !== 0) return resolve(null);
      for (const line of out.split('\n')) {
        const [i, flag] = line.split(' ');
        if (flag === '1') ok[Number(i)] = true;
      }
      resolve(ok);
    });
    for (let i = 0; i < items.length; i++) {
      p.stdin.write(JSON.stringify([i, items[i].path, ENVELOPE(items[i].tags, items[i].colors)]) + '\n');
    }
    p.stdin.end();
  });
}

/**
 * Write the portable copy for a list of `{ path, tags, colors }`. Returns one
 * boolean for each, in order. Never throws.
 */
export async function writeTagsMany(items) {
  if (!items.length) return [];
  if (process.platform !== 'win32' && items.length > 1) {
    const ok = await xattrWriteMany(items);
    if (ok) return ok;
  }
  const out = [];
  for (const it of items) out.push((await writeTags(it.path, it.tags, it.colors)).ok);
  return out;
}

// ------------------------------------------------------------ a whole tree
// One pass over a tree for every file that carries the stream. On POSIX it is
// one python process doing the walk, because Node cannot read an extended
// attribute and a process for each file would be a hundred thousand of them.
// On Windows a stream is a file name, so Node reads it itself.
const PY_WALK = `
import os, sys, json
root, name = sys.argv[1], sys.argv[2]
skip = set(sys.argv[3:])
if not hasattr(os, 'getxattr'):
    sys.stderr.write('this python cannot read extended attributes')
    sys.exit(3)
out = sys.stdout
seen = 0
for d, dirs, files in os.walk(root):
    dirs[:] = [x for x in dirs if x != '.git' and os.path.join(d, x) not in skip]
    for f in files + dirs:
        p = os.path.join(d, f)
        seen += 1
        try:
            v = os.getxattr(p, name, follow_symlinks=False)
        except OSError:
            continue
        out.write(json.dumps([p, v.decode('utf-8', 'replace')]) + '\\n')
out.write(json.dumps({'seen': seen}) + '\\n')
`;

async function walkXattr(root, skip) {
  const { spawn } = await import('node:child_process');
  return new Promise((resolve) => {
    const files = new Map();
    let seen = 0;
    let err = '';
    let tail = '';
    let p;
    try {
      p = spawn('python3', ['-c', PY_WALK, root, XATTR_NAME, ...skip], { stdio: ['ignore', 'pipe', 'pipe'] });
    } catch (e) {
      resolve({ supported: false, reason: `python3 could not be started: ${e.code || e.message}`, files, seen });
      return;
    }
    const take = (line) => {
      if (!line) return;
      try {
        const row = JSON.parse(line);
        if (Array.isArray(row)) {
          const env = parseEnvelope(row[1]);
          if (env) files.set(row[0], env);
        } else if (row && typeof row.seen === 'number') {
          seen = row.seen;
        }
      } catch {
        /* a line that is not ours */
      }
    };
    p.stdout.setEncoding('utf8');
    p.stdout.on('data', (d) => {
      const parts = (tail + d).split('\n');
      tail = parts.pop();
      for (const line of parts) take(line);
    });
    p.stderr.on('data', (d) => (err += d));
    p.on('error', (e) =>
      resolve({ supported: false, reason: `python3 is needed to read tags back from files, and could not be started (${e.code || e.message})`, files, seen })
    );
    p.on('close', (code) => {
      take(tail);
      if (code === 0) resolve({ supported: true, reason: null, files, seen });
      else resolve({ supported: false, reason: err.trim().split('\n').pop() || `python3 exited ${code}`, files, seen });
    });
  });
}

async function walkAds(root, skip) {
  const files = new Map();
  const skipKeys = new Set(skip.map((x) => x.toLowerCase()));
  let seen = 0;
  const pending = [];
  const visit = async (dir, depth) => {
    if (depth > 64) return;
    let entries;
    try {
      entries = await fs.promises.readdir(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const e of entries) {
      const full = `${dir}${dir.endsWith('\\') ? '' : '\\'}${e.name}`;
      if (e.isDirectory() && (e.name === '.git' || skipKeys.has(full.toLowerCase()))) continue;
      seen++;
      pending.push(full);
      if (pending.length >= 16) await drain();
      if (e.isDirectory() && !e.isSymbolicLink()) await visit(full, depth + 1);
    }
  };
  const drain = async () => {
    const batch = pending.splice(0, pending.length);
    await Promise.all(
      batch.map(async (full) => {
        try {
          const env = parseEnvelope(await fs.promises.readFile(adsPath(full), 'utf8'));
          if (env) files.set(full, env);
        } catch {
          /* no stream on this one */
        }
      })
    );
  };
  await visit(root, 0);
  await drain();
  return { supported: true, reason: null, files, seen };
}

/**
 * Every file and folder under `root` that carries Sift's stream, and what each
 * says. `skip` is a list of folders to stay out of. Never throws: where the
 * tree cannot be read this way it says so in `supported` and `reason`.
 */
export async function readStreams(root, skip = []) {
  try {
    if (process.platform === 'win32') return await walkAds(root, skip);
    return await walkXattr(root, skip);
  } catch (e) {
    return { supported: false, reason: String(e?.message || e), files: new Map(), seen: 0 };
  }
}

/** Report the mechanism this build can actually use, for the settings pane. */
export function portabilityInfo() {
  if (process.platform === 'win32') {
    return {
      portable: true,
      layer: 'NTFS Alternate Data Streams',
      detail:
        'Tags are written into the file itself (sift.tags stream) and read back from it, so they survive rename and move within the volume, including moves made by other applications.',
    };
  }
  if (process.platform === 'darwin') {
    return {
      portable: 'best-effort',
      layer: 'extended attributes (user.sift.tags)',
      detail:
        'The copy of a tag inside the file is written with setfattr or with python, and macOS has neither in a form that can do it, so expect tags to be in the database only and to follow a file only when Sift is what moves it. Sift has not been run on a Mac.',
    };
  }
  return {
    portable: 'best-effort',
    layer: 'extended attributes (user.sift.tags)',
    detail:
      `Running on ${os.type()}: tags are mirrored into the file's extended attributes when the volume supports them (ext4/xfs/btrfs do), and read back from there when a file turns up that the database does not know. ` +
      'Where that is unavailable, assignments stay in the database only and follow a file only when Sift is what moves it. Windows builds use NTFS ADS.',
  };
}
