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
import fs from 'node:fs';
import os from 'node:os';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

const exec = promisify(execFile);

export const ADS_NAME = 'sift.tags';
export const XATTR_NAME = 'user.sift.tags';
const ENVELOPE = (tags) => JSON.stringify({ v: 1, app: 'sift', at: Date.now(), tags });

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
export async function writeTags(target, tags) {
  const body = ENVELOPE(tags);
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

/** Report the mechanism this build can actually use, for the settings pane. */
export function portabilityInfo() {
  if (process.platform === 'win32') {
    return {
      portable: true,
      layer: 'NTFS Alternate Data Streams',
      detail:
        'Tags are written into the file itself (sift.tags stream), so they survive rename and move within the volume — including moves made by other applications.',
    };
  }
  if (process.platform === 'darwin') {
    return {
      portable: 'best-effort',
      layer: 'extended attributes (user.sift.tags)',
      detail:
        'On this Mac, tags are mirrored into the file\'s extended attributes so a move within the volume keeps them. Windows builds use NTFS ADS for the same guarantee.',
    };
  }
  return {
    portable: 'best-effort',
    layer: 'extended attributes (user.sift.tags)',
    detail:
      `Running on ${os.type()}: tags are mirrored into the file's extended attributes when the volume supports them (ext4/xfs/btrfs do). ` +
      'Where that is unavailable, assignments stay in the database only and the UI marks the tag as non-portable. Windows builds use NTFS ADS.',
  };
}
