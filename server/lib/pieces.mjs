// Checksums, splitting a file into parts and joining them, and merging text
// files into one. Group 2 of the plan to replace OneCommander offline.
//
// Every one of these makes new files and changes none: a part, a joined file
// or a merged file is never written over anything that is there, and a join
// that does not match the sum the split wrote is not kept. The operations
// queue (ops.mjs) runs them, so each can be undone by removing what it made.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { createHash, getHashes } from 'node:crypto';

// ------------------------------------------------------------------ hashes

/** The hashes offered, in the order a person reads them. All are in Node. */
export const ALGORITHMS = ['sha256', 'sha1', 'md5', 'sha512'].filter((a) => getHashes().includes(a));

/** The algorithm a hex sum of this length would be, or null. */
export function algorithmForLength(hex) {
  const n = String(hex).length;
  return { 32: 'md5', 40: 'sha1', 64: 'sha256', 128: 'sha512' }[n] || null;
}

/** Hash a file, streamed; `onBytes` hears how far it has read. */
export function hashFile(p, algo = 'sha256', { onBytes = null, cancelled = null } = {}) {
  if (!ALGORITHMS.includes(algo)) return Promise.reject(Object.assign(new Error(`unknown hash ${algo}`), { status: 400 }));
  return new Promise((resolve, reject) => {
    const h = createHash(algo);
    const rs = fs.createReadStream(p, { highWaterMark: 1 << 20 });
    let read = 0;
    rs.on('data', (c) => {
      if (cancelled?.()) {
        rs.destroy();
        reject(Object.assign(new Error('cancelled'), { cancelled: true }));
        return;
      }
      h.update(c);
      read += c.length;
      onBytes?.(read);
    });
    rs.on('error', reject);
    rs.on('end', () => resolve(h.digest('hex')));
  });
}

/**
 * What a person pasted, read as a sum for `name`: a bare hex sum, or the
 * line for this file out of a SHA256SUMS-style list ("<hex>  name" or
 * "<hex> *name"), or BSD style ("SHA256 (name) = <hex>").
 * @returns {{ hex: string, algo: string|null } | { error: string }}
 */
export function readExpectedSum(text, name) {
  const t = String(text ?? '').trim();
  if (!t) return { error: 'nothing pasted' };
  const bare = /^[0-9a-f]+$/i.exec(t.replace(/\s+/g, ''));
  if (bare && !/\s\S/.test(t)) {
    const hex = bare[0].toLowerCase();
    return algorithmForLength(hex) ? { hex, algo: algorithmForLength(hex) } : { error: `${hex.length} hex digits is not the length of any sum offered` };
  }
  const lower = String(name).toLowerCase();
  for (const line of t.split(/\r?\n/)) {
    const gnu = /^([0-9a-f]{32,128})\s+\*?(.+?)\s*$/i.exec(line);
    if (gnu && path.basename(gnu[2]).toLowerCase() === lower) return { hex: gnu[1].toLowerCase(), algo: algorithmForLength(gnu[1]) };
    const bsd = /^(\w+)\s*\((.+)\)\s*=\s*([0-9a-f]+)\s*$/i.exec(line);
    if (bsd && path.basename(bsd[2]).toLowerCase() === lower) return { hex: bsd[3].toLowerCase(), algo: algorithmForLength(bsd[3]) };
  }
  return { error: `no line for ${name} in what was pasted` };
}

// ------------------------------------------------------------- free names

async function exists(p) {
  try {
    await fsp.lstat(p);
    return true;
  } catch (e) {
    if (e.code === 'ENOENT') return false;
    throw e;
  }
}

async function refuseTaken(paths) {
  for (const p of paths) {
    if (await exists(p)) throw Object.assign(new Error(`${path.basename(p)} is already there: nothing was written`), { status: 409 });
  }
}

// ------------------------------------------------------------------- split

/** Most parts a split may make. */
export const MAX_PARTS = 9999;

/** "name.ext.001": the convention 7-Zip, HJSplit and Total Commander read. */
export function partName(name, i, count) {
  return `${name}.${String(i).padStart(Math.max(3, String(count).length), '0')}`;
}

/** The parts a split of `size` bytes into `partSize` makes: how many. */
export function partCount(size, partSize) {
  if (!(partSize > 0)) throw Object.assign(new Error('the part size must be more than 0'), { status: 400 });
  return Math.max(1, Math.ceil(size / partSize));
}

/**
 * Split `src` into parts of `partSize` bytes in `destDir`, with a
 * "<name>.sha256" beside them holding the whole file's sum, so a join can
 * prove it. Returns the paths made, in order, the sum file last.
 */
export async function splitFile(src, partSize, { destDir = path.dirname(src), onBytes = null, cancelled = null } = {}) {
  const st = await fsp.stat(src);
  if (!st.isFile()) throw Object.assign(new Error('only a file can be split'), { status: 400 });
  const count = partCount(st.size, partSize);
  if (count > MAX_PARTS) throw Object.assign(new Error(`that would make ${count.toLocaleString()} parts; the most is ${MAX_PARTS}`), { status: 400 });
  const name = path.basename(src);
  const parts = Array.from({ length: count }, (_, i) => path.join(destDir, partName(name, i + 1, count)));
  const sumFile = path.join(destDir, `${name}.sha256`);
  await refuseTaken([...parts, sumFile]);
  const made = [];
  const h = createHash('sha256');
  const fd = await fsp.open(src, 'r');
  try {
    const buf = Buffer.alloc(Math.min(partSize, 1 << 20));
    let pos = 0;
    for (let i = 0; i < count; i++) {
      // 'wx': fails if the file appeared since the check, rather than replace it.
      const out = await fsp.open(parts[i], 'wx');
      made.push(parts[i]);
      try {
        let left = Math.min(partSize, st.size - pos);
        while (left > 0) {
          if (cancelled?.()) throw Object.assign(new Error('cancelled'), { cancelled: true });
          const { bytesRead } = await fd.read(buf, 0, Math.min(buf.length, left), pos);
          if (!bytesRead) throw new Error(`${name} ended early: it changed while it was split`);
          const chunk = buf.subarray(0, bytesRead);
          h.update(chunk);
          await out.write(chunk);
          pos += bytesRead;
          left -= bytesRead;
          onBytes?.(pos);
        }
      } finally {
        await out.close();
      }
    }
    await fsp.writeFile(sumFile, `${h.digest('hex')}  ${name}\n`, { flag: 'wx' });
    made.push(sumFile);
    return { made, parts, sumFile, count, size: st.size };
  } catch (e) {
    // What was made before it stopped is removed: no half a split is left.
    for (const p of made) await fsp.rm(p, { force: true }).catch(() => {});
    throw e;
  } finally {
    await fd.close();
  }
}

// -------------------------------------------------------------------- join

/**
 * The parts of a split, from any one of them: "x.zip.002" finds x.zip.001,
 * .002 … while they go on. Returns the original's name and the part paths.
 */
export async function findParts(anyPart) {
  const m = /^(.*)\.(\d{3,})$/.exec(path.basename(anyPart));
  if (!m) throw Object.assign(new Error('a part is named like name.ext.001'), { status: 400 });
  const dir = path.dirname(anyPart);
  const width = m[2].length;
  const parts = [];
  for (let i = 1; i <= MAX_PARTS; i++) {
    const p = path.join(dir, `${m[1]}.${String(i).padStart(width, '0')}`);
    if (!(await exists(p))) break;
    parts.push(p);
  }
  if (!parts.length) throw Object.assign(new Error(`${m[1]}.${'1'.padStart(width, '0')} is missing: a join starts from the first part`), { status: 400 });
  return { name: m[1], dir, parts };
}

/**
 * Join the parts of a split into its original name, in the parts' folder (or
 * `destDir`). Written under a temporary name and given its own only when it
 * is whole; when a "<name>.sha256" is beside the parts, only when it matches.
 */
export async function joinParts(anyPart, { destDir = null, onBytes = null, cancelled = null } = {}) {
  const { name, dir, parts } = await findParts(anyPart);
  const target = path.join(destDir || dir, name);
  await refuseTaken([target]);
  const tmp = path.join(destDir || dir, `.${name}.joining-${process.pid}-${Date.now()}`);
  const h = createHash('sha256');
  let total = 0;
  const out = await fsp.open(tmp, 'wx');
  try {
    for (const p of parts) {
      const rs = fs.createReadStream(p, { highWaterMark: 1 << 20 });
      for await (const chunk of rs) {
        if (cancelled?.()) throw Object.assign(new Error('cancelled'), { cancelled: true });
        h.update(chunk);
        await out.write(chunk);
        total += chunk.length;
        onBytes?.(total);
      }
    }
  } catch (e) {
    await out.close().catch(() => {});
    await fsp.rm(tmp, { force: true }).catch(() => {});
    throw e;
  }
  await out.close();
  const sum = h.digest('hex');
  let verified = null;
  const sumFile = path.join(dir, `${name}.sha256`);
  if (await exists(sumFile)) {
    const want = readExpectedSum(await fsp.readFile(sumFile, 'utf8'), name);
    if (want.hex) {
      verified = want.hex === sum;
      if (!verified) {
        await fsp.rm(tmp, { force: true });
        throw Object.assign(new Error(`the joined file does not match ${path.basename(sumFile)}: a part is missing, extra or damaged, and nothing was kept`), { status: 409 });
      }
    }
  }
  // The name may have been taken while the parts were read.
  if (await exists(target)) {
    await fsp.rm(tmp, { force: true });
    throw Object.assign(new Error(`${name} appeared while the parts were joined: nothing was replaced`), { status: 409 });
  }
  await fsp.rename(tmp, target);
  return { target, parts, size: total, sha256: sum, verified };
}

// ------------------------------------------------------------------- merge

export const SEPARATORS = {
  none: { label: 'Nothing between them', between: () => '' },
  newline: { label: 'A line break', between: () => '\n' },
  blank: { label: 'A blank line', between: () => '\n\n' },
  header: { label: 'A header with each file\'s name', between: (name) => `\n\n===== ${name} =====\n\n` },
};

/**
 * Merge `sources`, in the order given, into a new file `target`. Text files
 * only: binary files joined end to end are what Split's Join is for.
 */
export async function mergeFiles(sources, target, { separator = 'newline', onBytes = null, cancelled = null } = {}) {
  if (sources.length < 2) throw Object.assign(new Error('merging needs two files or more'), { status: 400 });
  const sep = SEPARATORS[separator] || SEPARATORS.newline;
  await refuseTaken([target]);
  const out = await fsp.open(target, 'wx');
  let total = 0;
  try {
    for (const [i, src] of sources.entries()) {
      if (cancelled?.()) throw Object.assign(new Error('cancelled'), { cancelled: true });
      const st = await fsp.stat(src);
      if (!st.isFile()) throw Object.assign(new Error(`${path.basename(src)} is not a file`), { status: 400 });
      const head = Buffer.alloc(Math.min(8000, st.size));
      if (head.length) {
        const fd = await fsp.open(src, 'r');
        try {
          await fd.read(head, 0, head.length, 0);
        } finally {
          await fd.close();
        }
      }
      if (head.includes(0)) throw Object.assign(new Error(`${path.basename(src)} is not text: use Split and Join for files of bytes`), { status: 400 });
      const lead = separator === 'header' ? sep.between(path.basename(src)).replace(/^\n\n/, i === 0 ? '' : '\n\n') : i === 0 ? '' : sep.between(path.basename(src));
      if (lead) {
        await out.write(lead);
        total += Buffer.byteLength(lead);
      }
      let text = await fsp.readFile(src);
      // Each file's own last line break is kept; a separator adds its own.
      if (separator !== 'none' && text.length && text[text.length - 1] === 0x0a) text = text.subarray(0, text[text.length - 2] === 0x0d ? -2 : -1);
      await out.write(text);
      total += text.length;
      onBytes?.(total);
    }
    // The separators take each file's last line break off; one ends the whole.
    if (separator !== 'none') {
      await out.write('\n');
      total += 1;
    }
  } catch (e) {
    await out.close().catch(() => {});
    await fsp.rm(target, { force: true }).catch(() => {});
    throw e;
  }
  await out.close();
  return { target, size: total };
}
