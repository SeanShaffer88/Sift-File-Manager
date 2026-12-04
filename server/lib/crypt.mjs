// A file encrypted with a password into a new file, and decrypted again.
// Group 4 of the plan to replace OneCommander offline.
//
// AES-256-GCM, with the key made from the password by scrypt, both in Node
// itself: nothing is fetched and nothing is installed. The original is never
// changed or removed; a person removes it when they are ready.
//
// A file Sift writes:
//   "SIFTENC1"  8 bytes, what it is
//   version     1 byte (1)
//   log2 N, r, p  3 bytes, the scrypt cost
//   salt        16 bytes
//   nonce       12 bytes
//   ciphertext  as long as the original
//   tag         16 bytes, GCM's check of all of it
// The header is GCM's additional data, so a changed header fails the check
// as a changed byte of the file does.
//
// Decrypting writes under a temporary name and keeps the result only when
// the tag checks: a wrong password, or a damaged file, leaves nothing.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { createCipheriv, createDecipheriv, randomBytes, scrypt as scryptCb, timingSafeEqual } from 'node:crypto';

const MAGIC = Buffer.from('SIFTENC1', 'latin1');
const VERSION = 1;
const HEADER = MAGIC.length + 1 + 3 + 16 + 12;
const TAG = 16;
// 2^15 × 8 × 128 bytes = 32 MiB of memory a guess: costly to guess at
// scale, quick enough for one person.
const COST = { logN: 15, r: 8, p: 1 };

/** The extension an encrypted file gets. */
export const ENC_EXT = '.enc';
/** The shortest password taken. */
export const MIN_PASSWORD = 8;

function scrypt(password, salt, { logN, r, p }) {
  return new Promise((resolve, reject) =>
    scryptCb(Buffer.from(String(password), 'utf8'), salt, 32, { N: 2 ** logN, r, p, maxmem: 256 * 2 ** logN * r }, (e, key) => (e ? reject(e) : resolve(key)))
  );
}

export function checkPassword(password) {
  const p = String(password ?? '');
  if (p.length < MIN_PASSWORD) return { ok: false, error: `a password of at least ${MIN_PASSWORD} characters is needed` };
  return { ok: true };
}

/** True when the first bytes are a file Sift encrypted. */
export function isSiftEncrypted(head) {
  return Buffer.isBuffer(head) && head.length >= MAGIC.length && timingSafeEqual(head.subarray(0, MAGIC.length), MAGIC);
}

async function exists(p) {
  try {
    await fsp.lstat(p);
    return true;
  } catch (e) {
    if (e.code === 'ENOENT') return false;
    throw e;
  }
}

/** Where a decrypted file goes by default: the name without ".enc". */
export function decryptedName(name) {
  return name.toLowerCase().endsWith(ENC_EXT) && name.length > ENC_EXT.length ? name.slice(0, -ENC_EXT.length) : `${name}.decrypted`;
}

/**
 * Encrypt `src` into the new file `target`. `target` must not exist.
 * @returns {Promise<{ target, size }>}
 */
export async function encryptFile(src, target, password, { onBytes = null, cancelled = null } = {}) {
  const ok = checkPassword(password);
  if (!ok.ok) throw Object.assign(new Error(ok.error), { status: 400 });
  const st = await fsp.stat(src);
  if (!st.isFile()) throw Object.assign(new Error('only a file can be encrypted'), { status: 400 });
  if (await exists(target)) throw Object.assign(new Error(`${path.basename(target)} is already there: nothing was written`), { status: 409 });
  const salt = randomBytes(16);
  const iv = randomBytes(12);
  const header = Buffer.concat([MAGIC, Buffer.from([VERSION, COST.logN, COST.r, COST.p]), salt, iv]);
  const key = await scrypt(password, salt, COST);
  const cipher = createCipheriv('aes-256-gcm', key, iv);
  cipher.setAAD(header);
  const out = await fsp.open(target, 'wx');
  let read = 0;
  try {
    await out.write(header);
    for await (const chunk of fs.createReadStream(src, { highWaterMark: 1 << 20 })) {
      if (cancelled?.()) throw Object.assign(new Error('cancelled'), { cancelled: true });
      await out.write(cipher.update(chunk));
      read += chunk.length;
      onBytes?.(read);
    }
    await out.write(cipher.final());
    await out.write(cipher.getAuthTag());
  } catch (e) {
    await out.close().catch(() => {});
    await fsp.rm(target, { force: true }).catch(() => {});
    throw e;
  } finally {
    key.fill(0);
  }
  await out.close();
  return { target, size: HEADER + read + TAG };
}

/**
 * Decrypt `src` into the new file `target`, kept only when the password is
 * right and the file whole.
 * @returns {Promise<{ target, size }>}
 */
export async function decryptFile(src, target, password, { onBytes = null, cancelled = null } = {}) {
  const st = await fsp.stat(src);
  if (!st.isFile()) throw Object.assign(new Error('only a file can be decrypted'), { status: 400 });
  if (st.size < HEADER + TAG) throw Object.assign(new Error(`${path.basename(src)} is too short to be a file Sift encrypted`), { status: 400 });
  const fd = await fsp.open(src, 'r');
  let header;
  let tag;
  try {
    header = Buffer.alloc(HEADER);
    await fd.read(header, 0, HEADER, 0);
    tag = Buffer.alloc(TAG);
    await fd.read(tag, 0, TAG, st.size - TAG);
  } finally {
    await fd.close();
  }
  if (!isSiftEncrypted(header)) throw Object.assign(new Error(`${path.basename(src)} is not a file Sift encrypted`), { status: 400 });
  const version = header[MAGIC.length];
  if (version !== VERSION) throw Object.assign(new Error(`made by a later Sift (format ${version}); this one reads format ${VERSION}`), { status: 400 });
  const cost = { logN: header[MAGIC.length + 1], r: header[MAGIC.length + 2], p: header[MAGIC.length + 3] };
  if (cost.logN > 20 || cost.r > 16 || cost.p > 4) throw Object.assign(new Error('the file asks for more work than Sift will do to open it'), { status: 400 });
  if (await exists(target)) throw Object.assign(new Error(`${path.basename(target)} is already there: nothing was written`), { status: 409 });
  const salt = header.subarray(MAGIC.length + 4, MAGIC.length + 20);
  const iv = header.subarray(MAGIC.length + 20, HEADER);
  const key = await scrypt(password, salt, cost);
  const decipher = createDecipheriv('aes-256-gcm', key, iv);
  decipher.setAAD(header);
  decipher.setAuthTag(tag);
  const tmp = path.join(path.dirname(target), `.${path.basename(target)}.decrypting-${process.pid}-${Date.now()}`);
  const out = await fsp.open(tmp, 'wx');
  let written = 0;
  try {
    for await (const chunk of fs.createReadStream(src, { start: HEADER, end: st.size - TAG - 1, highWaterMark: 1 << 20 })) {
      if (cancelled?.()) throw Object.assign(new Error('cancelled'), { cancelled: true });
      const plain = decipher.update(chunk);
      await out.write(plain);
      written += plain.length;
      onBytes?.(written);
    }
    try {
      await out.write(decipher.final());
    } catch {
      throw Object.assign(new Error('the password is wrong, or the file is damaged: nothing was kept'), { status: 400, badPassword: true });
    }
  } catch (e) {
    await out.close().catch(() => {});
    await fsp.rm(tmp, { force: true }).catch(() => {});
    throw e;
  } finally {
    key.fill(0);
  }
  await out.close();
  if (await exists(target)) {
    await fsp.rm(tmp, { force: true });
    throw Object.assign(new Error(`${path.basename(target)} appeared while it was decrypted: nothing was replaced`), { status: 409 });
  }
  await fsp.rename(tmp, target);
  return { target, size: written };
}
